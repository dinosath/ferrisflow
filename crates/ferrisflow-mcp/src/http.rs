//! The Streamable HTTP transport: one endpoint, `/mcp`, that takes a JSON-RPC message per
//! POST and answers with JSON. The server never pushes, so there is no event stream and no
//! session to keep.
//!
//! Every request is authorized. Over one's own store, the owner's token is the key. In front of
//! a Ferrisflow server, each caller signs in with their own Ferrisflow credentials.

use crate::{Grant, PROTOCOLS, Server, failure};
use axum::{
    Router,
    body::Bytes,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode, Uri, header},
    response::{IntoResponse, Response},
    routing::post,
};
use ferrisflow_client::{Backend, HttpBackend, Principal};
use serde_json::Value;
use std::{rc::Rc, sync::Arc};
use tokio::{
    net::TcpListener,
    sync::{mpsc, oneshot},
    task::{JoinSet, LocalSet},
};

/// Large enough for a plugin package with its files.
const MAX_BODY: usize = 16 * 1024 * 1024;

/// The names the identity provider gives the three levels of access.
#[derive(Clone, Debug)]
pub struct Scopes {
    pub read: String,
    pub write: String,
    pub admin: String,
}

impl Default for Scopes {
    fn default() -> Self {
        Self { read: "ferrisflow:read".into(), write: "ferrisflow:write".into(), admin: "ferrisflow:admin".into() }
    }
}

impl Scopes {
    fn grant(&self, principal: &Principal) -> Grant {
        let has = |scope: &String| principal.scopes.contains(scope);
        Grant { read: has(&self.read), write: has(&self.write), admin: has(&self.admin) }
    }
}

/// Serves many users of one Ferrisflow server, each with their own access.
pub struct Gateway {
    url: String,
    server: HttpBackend,
    /// Follows no redirect, so credentials go only where the operator pointed.
    identity: reqwest::Client,
    scopes: Scopes,
    read_only: bool,
}

impl Gateway {
    pub fn new(url: &str, scopes: Scopes, read_only: bool) -> Self {
        let identity = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(10))
            .build()
            .expect("create the sign-in client");
        let url = url.trim_end_matches('/').to_owned();
        Self { server: HttpBackend::new(&url), url, identity, scopes, read_only }
    }

    /// Ask the server who sent `authorization`, and serve them with exactly that identity.
    async fn admit(&self, authorization: String) -> Result<Server, StatusCode> {
        let response = self
            .identity
            .get(format!("{}/api/auth/me", self.url))
            .header(reqwest::header::AUTHORIZATION, &authorization)
            .send()
            .await
            .map_err(|_| StatusCode::BAD_GATEWAY)?;
        let backend = self.server.with_authorization(authorization.clone());
        let principal: Principal = match response.status().as_u16() {
            200 => response.json().await.map_err(|_| StatusCode::BAD_GATEWAY)?,
            401 => return Err(StatusCode::UNAUTHORIZED),
            403 => return Err(StatusCode::FORBIDDEN),
            // Without a token validator the server answers a wrong password with 503.
            503 if authorization.starts_with("Basic ")
                && backend.auth_options().await.is_ok_and(|options| options.internal_auth_enabled) =>
            {
                return Err(StatusCode::UNAUTHORIZED);
            }
            _ => return Err(StatusCode::BAD_GATEWAY),
        };
        let grant = self.scopes.grant(&principal);
        if grant == (Grant { read: false, write: false, admin: false }) {
            return Err(StatusCode::FORBIDDEN);
        }
        Ok(Server { backend: Rc::new(backend), read_only: self.read_only, grant })
    }

    /// Serve `/mcp` on `listener`. Callers send `Authorization`, as they would to the API.
    pub async fn serve_http(self, listener: TcpListener) -> std::io::Result<()> {
        serve(listener, Callers::Users(self), None).await
    }
}

impl Server {
    /// Serve `/mcp` on `listener` to whoever sends `token` as a bearer token.
    pub async fn serve_http(self, listener: TcpListener, token: String) -> std::io::Result<()> {
        if token.is_empty() {
            return Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "the token is empty"));
        }
        serve(listener, Callers::Owner(self), Some(token.into())).await
    }
}

/// Who is served, kept on the thread that owns the backends.
enum Callers {
    Owner(Server),
    Users(Gateway),
}

impl Callers {
    async fn answer(&self, message: Value, authorization: String) -> Result<Option<Value>, StatusCode> {
        match self {
            // The token was checked before the message was passed on.
            Self::Owner(server) => Ok(server.handle(message).await),
            Self::Users(gateway) => Ok(gateway.admit(authorization).await?.handle(message).await),
        }
    }
}

struct Job {
    message: Value,
    authorization: String,
    reply: oneshot::Sender<Result<Option<Value>, StatusCode>>,
}

#[derive(Clone)]
struct Endpoint {
    jobs: mpsc::Sender<Job>,
    /// The owner's token. `None` when the Ferrisflow server decides.
    token: Option<Arc<str>>,
}

async fn serve(listener: TcpListener, callers: Callers, token: Option<Arc<str>>) -> std::io::Result<()> {
    // Backends stay on this thread; request handlers reach them through a channel.
    let (jobs, mut queue) = mpsc::channel::<Job>(64);
    let router = Router::new()
        .route("/mcp", post(receive))
        .layer(DefaultBodyLimit::max(MAX_BODY))
        .with_state(Endpoint { jobs, token });
    let callers = Rc::new(callers);
    LocalSet::new()
        .run_until(async move {
            let mut web = tokio::spawn(async move { axum::serve(listener, router).await });
            let mut calls = JoinSet::new();
            loop {
                tokio::select! {
                    Some(Job { message, authorization, reply }) = queue.recv() => {
                        let callers = callers.clone();
                        calls.spawn_local(async move {
                            let _ = reply.send(callers.answer(message, authorization).await);
                        });
                    }
                    Some(_) = calls.join_next() => {}
                    stopped = &mut web => return stopped.map_err(std::io::Error::other)?,
                }
            }
        })
        .await
}

/// A browser sends `Origin`. Only pages served by this machine may talk to the server, which
/// stops a web site from reaching it, by DNS rebinding or otherwise.
fn local_origin(origin: &str) -> bool {
    let Ok(uri) = origin.parse::<Uri>() else {
        return false;
    };
    matches!(uri.host(), Some("localhost" | "127.0.0.1" | "[::1]"))
}

/// Compares without stopping at the first different byte.
fn same(left: &[u8], right: &[u8]) -> bool {
    left.len() == right.len() && left.iter().zip(right).fold(0, |diff, (a, b)| diff | (a ^ b)) == 0
}

async fn receive(State(endpoint): State<Endpoint>, headers: HeaderMap, body: Bytes) -> Response {
    let text = |name: header::HeaderName| headers.get(name).map(|value| value.to_str().unwrap_or_default());
    if text(header::ORIGIN).is_some_and(|origin| !local_origin(origin)) {
        return (StatusCode::FORBIDDEN, "This origin may not use the server.").into_response();
    }
    let authorization = text(header::AUTHORIZATION).unwrap_or_default();
    let admitted = match &endpoint.token {
        Some(token) => {
            authorization.strip_prefix("Bearer ").is_some_and(|sent| same(sent.as_bytes(), token.as_bytes()))
        }
        // The server checks it; without one there is nothing to ask about.
        None => authorization.starts_with("Bearer ") || authorization.starts_with("Basic "),
    };
    if !admitted {
        return refused(&endpoint, StatusCode::UNAUTHORIZED);
    }
    let authorization = authorization.to_owned();
    // A form or a plain-text post needs no preflight from a browser, so those are not read.
    if !text(header::CONTENT_TYPE).is_some_and(|value| value.starts_with("application/json")) {
        return (StatusCode::UNSUPPORTED_MEDIA_TYPE, "Send application/json.").into_response();
    }
    if let Some(version) = headers.get("mcp-protocol-version")
        && !PROTOCOLS.iter().any(|known| version == known)
    {
        return (StatusCode::BAD_REQUEST, "Unsupported MCP protocol version.").into_response();
    }
    let message: Value = match serde_json::from_slice(&body) {
        Ok(message @ Value::Object(_)) => message,
        Ok(_) => return json(StatusCode::BAD_REQUEST, failure(Value::Null, -32600, "Send one message per request.")),
        Err(error) => {
            return json(StatusCode::BAD_REQUEST, failure(Value::Null, -32700, &format!("Parse error: {error}")));
        }
    };
    let (reply, answered) = oneshot::channel();
    if endpoint.jobs.send(Job { message, authorization, reply }).await.is_err() {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    match answered.await {
        Ok(Ok(Some(reply))) => json(StatusCode::OK, reply),
        // Notifications and replies are only acknowledged.
        Ok(Ok(None)) => StatusCode::ACCEPTED.into_response(),
        Ok(Err(status)) => refused(&endpoint, status),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

fn json(status: StatusCode, value: Value) -> Response {
    (status, [(header::CONTENT_TYPE, "application/json")], value.to_string()).into_response()
}

fn refused(endpoint: &Endpoint, status: StatusCode) -> Response {
    if status != StatusCode::UNAUTHORIZED {
        return status.into_response();
    }
    let challenge = match endpoint.token {
        Some(_) => "Bearer",
        None => "Basic realm=\"ferrisflow\", Bearer",
    };
    (status, [(header::WWW_AUTHENTICATE, challenge)]).into_response()
}
