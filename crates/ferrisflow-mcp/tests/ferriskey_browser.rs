//! Browser sign-in (OIDC, authorization code with PKCE) end to end with FerrisKey: the
//! redirects a browser would follow, the session cookie that comes out, and what it may do.
//!
//! Needs Docker or Podman, and `openssl` for the session signing key. Ignored by default; see
//! `ferriskey.rs` for how to run it.

mod common;

use common::*;
use ferrisflow_core::{Core, OpenOptions};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path, process::Command};

const SESSION: &str = "ferrisflow_oidc_session";

/// The cookies one browser holds for one site.
#[derive(Default)]
struct Cookies(BTreeMap<String, String>);

impl Cookies {
    fn keep(&mut self, response: &reqwest::Response) {
        for header in response.headers().get_all("set-cookie") {
            let pair = header.to_str().unwrap().split(';').next().unwrap();
            let (name, value) = pair.split_once('=').unwrap();
            if value.is_empty() {
                self.0.remove(name);
            } else {
                self.0.insert(name.to_owned(), value.to_owned());
            }
        }
    }

    fn header(&self) -> String {
        self.0.iter().map(|(name, value)| format!("{name}={value}")).collect::<Vec<_>>().join("; ")
    }
}

struct Browser {
    http: reqwest::Client,
    app: String,
    cookies: Cookies,
}

impl Browser {
    fn new(app: &str) -> Self {
        let http = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build().unwrap();
        Self { http, app: app.to_owned(), cookies: Cookies::default() }
    }

    /// Click "sign in", enter the password at FerrisKey and come back. Returns the status of
    /// the callback, or of FerrisKey when it turns the password down.
    async fn sign_in(&mut self, realm: &Realm, user: &str, password: &str) -> u16 {
        let start = self.http.get(format!("{}/auth/oidc/login", self.app)).send().await.unwrap();
        self.cookies.keep(&start);
        let authorize = start.headers()["location"].to_str().unwrap().to_owned();
        assert!(authorize.starts_with(&realm.url), "{authorize}");
        for needed in ["code_challenge=", "code_challenge_method=S256", "state=", "nonce="] {
            assert!(authorize.contains(needed), "{authorize}");
        }

        let mut provider = Cookies::default();
        provider.keep(&self.http.get(&authorize).send().await.unwrap());
        let answer = self
            .http
            .post(format!("{}/login-actions/authenticate?client_id=ferrisflow", realm.url))
            .header("cookie", provider.header())
            .json(&json!({ "username": user, "password": password }))
            .send()
            .await
            .unwrap();
        let status = answer.status().as_u16();
        let body: Value = answer.json().await.unwrap_or(Value::Null);
        let Some(callback) = body["url"].as_str() else {
            return status;
        };
        let back = self.http.get(callback).header("cookie", self.cookies.header()).send().await.unwrap();
        self.cookies.keep(&back);
        back.status().as_u16()
    }

    async fn request(&self, method: reqwest::Method, path: &str, body: Option<Value>) -> (u16, Value) {
        let mut request = self.http.request(method, format!("{}{path}", self.app));
        request = request.header("cookie", self.cookies.header());
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.unwrap();
        (response.status().as_u16(), response.json().await.unwrap_or(Value::Null))
    }

    async fn get(&self, path: &str) -> u16 {
        self.request(reqwest::Method::GET, path, None).await.0
    }
}

fn openssl(arguments: &[&str]) {
    let output = Command::new("openssl").args(arguments).output().expect("run openssl");
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
}

/// The ES384 key pair the server signs session cookies with.
fn session_keys(directory: &Path) -> (String, String) {
    let path = |name: &str| directory.join(name).to_str().unwrap().to_owned();
    let (raw, private, public) = (path("raw.pem"), path("private.pem"), path("public.pem"));
    openssl(&["ecparam", "-name", "secp384r1", "-genkey", "-noout", "-out", &raw]);
    openssl(&["pkcs8", "-topk8", "-nocrypt", "-in", &raw, "-out", &private]);
    openssl(&["pkey", "-in", &private, "-pubout", "-out", &public]);
    (private, public)
}

#[test]
#[ignore = "needs Docker or Podman"]
fn browser_sign_in_gives_the_access_the_roles_allow() {
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
    // Removing the containers needs a runtime, also when an assertion unwinds.
    let _in_runtime = runtime.enter();
    let ferriskey = runtime.block_on(start_ferriskey());
    let realm = runtime.block_on(Realm::create(&ferriskey.url));
    let directory = tempfile::tempdir().unwrap();
    let (private, public) = session_keys(directory.path());
    // The callback address has to be known before the server is built.
    let listener = runtime.block_on(tokio::net::TcpListener::bind("127.0.0.1:0")).unwrap();
    let app = format!("http://{}", listener.local_addr().unwrap());
    let callback = format!("{app}/auth/oidc/callback");
    let redirect = json!({ "value": callback, "enabled": true });
    runtime.block_on(realm.admin(reqwest::Method::POST, &format!("clients/{}/redirects", realm.client), redirect));

    // SAFETY: the server is built below, and nothing else reads the environment meanwhile.
    unsafe {
        configure_server(&realm);
        std::env::set_var("OIDC_ENABLED", "true");
        std::env::set_var("OIDC_ISSUER", &realm.url);
        std::env::set_var("OIDC_CLIENT_ID", "ferrisflow");
        std::env::set_var("OIDC_CLIENT_SECRET", &realm.secret);
        std::env::set_var("OIDC_REDIRECT_URI", &callback);
        std::env::set_var("OIDC_SESSION_JWT_PRIVATE_KEY_PATH", &private);
        std::env::set_var("OIDC_SESSION_JWT_PUBLIC_KEY_PATH", &public);
        for variable in [
            "OIDC_AUTH_URL", "OIDC_TOKEN_URL", "OIDC_JWKS_URL", "OIDC_SESSION_TTL_SECS",
            "OIDC_SESSION_JWT_PRIVATE_KEY_PEM", "OIDC_SESSION_JWT_PUBLIC_KEY_PEM",
        ] {
            std::env::remove_var(variable);
        }
    }
    runtime.block_on(async {
        let core = Core::open(OpenOptions::sqlite_file(directory.path().join("server.db"))).await.unwrap();
        let router = ferrisflow::build_router(core);
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        scenarios(&realm, &app).await;
    });
}

async fn scenarios(realm: &Realm, app: &str) {
    let [read, write, admin] = realm.scope_roles().await;
    realm.user("vera", &[&read]).await;
    realm.user("eddie", &[&read, &write]).await;
    realm.user("ada", &[&read, &write, &admin]).await;
    realm.user("nora", &[]).await;
    let signed_in = async |user: &str| {
        let mut browser = Browser::new(app);
        let status = browser.sign_in(realm, user, PASSWORD).await;
        assert!((300..400).contains(&status), "{user}: {status}");
        assert!(browser.cookies.0.contains_key(SESSION), "{user} has a session");
        browser
    };
    let (vera, mut eddie, ada) = (signed_in("vera").await, signed_in("eddie").await, signed_in("ada").await);

    // A user with no role, and a wrong password, end without a session.
    for (user, password) in [("nora", PASSWORD), ("vera", "Not-the-password-1")] {
        let mut browser = Browser::new(app);
        let status = browser.sign_in(realm, user, password).await;
        assert!(status >= 400, "{user}: {status}");
        assert!(!browser.cookies.0.contains_key(SESSION), "{user} got a session");
        assert_eq!(browser.get("/api/workflows").await, 401);
    }

    let workflow = json!({
        "name": "Greet", "active": false, "version": 1, "description": null,
        "definition_json": json!({
            "document": { "dsl": "1.0.0", "namespace": "default", "name": "greet", "version": "1.0.0" },
            "do": [{ "start": { "set": { "message": "hi" } } }],
        }).to_string(),
    });
    let post = reqwest::Method::POST;
    assert_eq!(vera.get("/api/workflows").await, 200);
    assert_eq!(vera.request(post.clone(), "/api/workflows", Some(workflow.clone())).await.0, 403);
    let (status, created) = eddie.request(post, "/api/workflows", Some(workflow)).await;
    assert!(status < 300, "{status} {created}");
    for (browser, status) in [(&vera, 403), (&eddie, 403), (&ada, 200)] {
        assert_eq!(browser.get("/api/variables").await, status);
        assert_eq!(browser.get("/api/database/tables/app_settings/records").await, status);
    }
    let (_, me) = vera.request(reqwest::Method::GET, "/api/auth/me", None).await;
    assert_eq!(me["scopes"], json!(["ferrisflow:read"]));

    // The identity provider is the only way in: no local passwords, no local users.
    assert_eq!(ada.get("/api/users").await, 404);
    let basic = reqwest::Client::new().get(format!("{app}/api/workflows")).basic_auth("admin", Some("anything"));
    assert_eq!(basic.send().await.unwrap().status(), 401);

    // A cookie someone changed is worth nothing, and signing out ends the session.
    let mut forged = Browser::new(app);
    let mut cookie = ada.cookies.0[SESSION].clone();
    cookie.truncate(cookie.len() - 8);
    cookie.push_str("AAAAAAAA");
    forged.cookies.0.insert(SESSION.to_owned(), cookie);
    assert_eq!(forged.get("/api/workflows").await, 401);
    let out = eddie.http.get(format!("{app}/auth/oidc/logout")).header("cookie", eddie.cookies.header());
    let out = out.send().await.unwrap();
    eddie.cookies.keep(&out);
    assert_eq!(eddie.get("/api/workflows").await, 401);
}
