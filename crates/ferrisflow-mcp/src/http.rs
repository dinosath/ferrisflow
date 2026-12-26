//! The Streamable HTTP transport: one endpoint, `/mcp`, that takes a JSON-RPC message per
//! POST and answers with JSON. The server never pushes, so there is no event stream and no
//! session to keep.

use crate::{PROTOCOLS, Server, failure};
use axum::{
    Router,
    body::Bytes,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode, Uri, header},
    response::{IntoResponse, Response},
    routing::post,
};
use serde_json::Value;
use std::{net::SocketAddr, sync::Arc};
use tokio::{
    net::TcpListener,
    sync::{mpsc, oneshot},
    task::{JoinSet, LocalSet},
};

/// Large enough for a plugin package with its files.
const MAX_BODY: usize = 16 * 1024 * 1024;

/// A message and where its reply goes.
type Job = (Value, oneshot::Sender<Option<Value>>);

#[derive(Clone)]
struct Endpoint {
    jobs: mpsc::Sender<Job>,
    token: Option<Arc<str>>,
}

impl Server {
    /// Serve `/mcp` on `listener`. With a `token`, every request must send it as a bearer
    /// token; without one, only a loopback listener is accepted.
    pub async fn serve_http(self, listener: TcpListener, token: Option<String>) -> std::io::Result<()> {
        check_exposure(listener.local_addr()?, token.as_deref())?;
        // The backend stays on this thread; request handlers reach it through a channel.
        let (jobs, mut queue) = mpsc::channel::<Job>(64);
        let endpoint = Endpoint { jobs, token: token.map(Into::into) };
        let router = Router::new()
            .route("/mcp", post(receive))
            .layer(DefaultBodyLimit::max(MAX_BODY))
            .with_state(endpoint);
        LocalSet::new()
            .run_until(async move {
                let mut web = tokio::spawn(async move { axum::serve(listener, router).await });
                let mut calls = JoinSet::new();
                loop {
                    tokio::select! {
                        Some((message, reply)) = queue.recv() => {
                            let server = self.clone();
                            calls.spawn_local(async move {
                                let _ = reply.send(server.handle(message).await);
                            });
                        }
                        Some(_) = calls.join_next() => {}
                        stopped = &mut web => return stopped.map_err(std::io::Error::other)?,
                    }
                }
            })
            .await
    }
}

/// Anyone who can reach the port can change the data, so a port others can reach needs a token.
pub fn check_exposure(address: SocketAddr, token: Option<&str>) -> std::io::Result<()> {
    if token.is_some_and(|token| !token.is_empty()) || (token.is_none() && address.ip().is_loopback()) {
        return Ok(());
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::PermissionDenied,
        format!("set FERRISFLOW_MCP_TOKEN to serve on {address}, which is not only this machine"),
    ))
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
    if let Some(token) = &endpoint.token {
        let sent = text(header::AUTHORIZATION).and_then(|value| value.strip_prefix("Bearer "));
        if !sent.is_some_and(|sent| same(sent.as_bytes(), token.as_bytes())) {
            return (StatusCode::UNAUTHORIZED, [(header::WWW_AUTHENTICATE, "Bearer")]).into_response();
        }
    }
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
    if endpoint.jobs.send((message, reply)).await.is_err() {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    match answered.await {
        Ok(Some(reply)) => json(StatusCode::OK, reply),
        // Notifications and replies are only acknowledged.
        Ok(None) => StatusCode::ACCEPTED.into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

fn json(status: StatusCode, value: Value) -> Response {
    (status, [(header::CONTENT_TYPE, "application/json")], value.to_string()).into_response()
}
