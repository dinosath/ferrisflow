//! End to end with FerrisKey as the identity provider: FerrisKey and its database in
//! containers, a Ferrisflow server that introspects against it, and the `ferrisflow-mcp`
//! binary in front, spoken to over HTTP and stdio.
//!
//! It needs Docker or Podman, so it is ignored by default:
//!
//! ```sh
//! cargo test -p ferrisflow-mcp --test ferriskey -- --ignored
//! # with rootless Podman:
//! DOCKER_HOST=unix://$XDG_RUNTIME_DIR/podman/podman.sock cargo test ... -- --ignored
//! ```
//!
//! The server reads its settings from the environment, so this file holds a single test.

use ferrisflow_core::{Core, OpenOptions};
use ferrisflow_mcp::{Access, Scope, tools};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, Command, Stdio},
    time::Duration,
};
use testcontainers::{
    ContainerAsync, GenericImage, ImageExt,
    core::{ContainerPort, WaitFor, wait::ExitWaitStrategy},
    runners::AsyncRunner,
};

const FERRISKEY: &str = "ghcr.io/ferriskey/ferriskey-api";
const POSTGRES: &str = "docker.io/library/postgres";
const PASSWORD: &str = "Ferrisflow-e2e-password-1";
const READ: &str = "ferrisflow:read";
const WRITE: &str = "ferrisflow:write";
const ADMIN: &str = "ferrisflow:admin";

/// A running FerrisKey. Dropping it removes its containers and network.
struct FerrisKey {
    url: String,
    _api: ContainerAsync<GenericImage>,
    _database: ContainerAsync<GenericImage>,
}

async fn start_ferriskey() -> FerrisKey {
    let unique = format!("ferrisflow-e2e-{}", std::process::id());
    let database_host = format!("{unique}-db");
    let database = GenericImage::new(POSTGRES, "18.2")
        // The first start of the image restarts the server once, so wait for the second.
        .with_wait_for(WaitFor::message_on_stdout("PostgreSQL init process complete"))
        .with_wait_for(WaitFor::message_on_stderr("database system is ready to accept connections"))
        .with_env_var("POSTGRES_DB", "ferriskey")
        .with_env_var("POSTGRES_USER", "ferriskey")
        .with_env_var("POSTGRES_PASSWORD", "ferriskey")
        .with_network(&unique)
        .with_container_name(&database_host)
        .start()
        .await
        .expect("start PostgreSQL");
    let database_url = format!("postgres://ferriskey:ferriskey@{database_host}/ferriskey");
    let _migrated = GenericImage::new(FERRISKEY, "latest")
        .with_entrypoint("sqlx")
        .with_wait_for(WaitFor::exit(ExitWaitStrategy::new().with_exit_code(0)))
        .with_env_var("DATABASE_URL", database_url)
        .with_cmd(["migrate", "run", "--source", "/usr/local/src/ferriskey/migrations"])
        .with_network(&unique)
        .with_startup_timeout(Duration::from_secs(120))
        .start()
        .await
        .expect("migrate FerrisKey");
    let api = GenericImage::new(FERRISKEY, "latest")
        .with_exposed_port(ContainerPort::Tcp(3333))
        .with_wait_for(WaitFor::message_on_stderr("listening on"))
        .with_env_var("DATABASE_HOST", &database_host)
        .with_env_var("DATABASE_NAME", "ferriskey")
        .with_env_var("DATABASE_USER", "ferriskey")
        .with_env_var("DATABASE_PASSWORD", "ferriskey")
        .with_env_var("ADMIN_USERNAME", "admin")
        .with_env_var("ADMIN_PASSWORD", "admin")
        .with_env_var("ADMIN_EMAIL", "admin@localhost")
        .with_env_var("ALLOWED_ORIGINS", "http://localhost:5555")
        .with_env_var("WEBAPP_URL", "http://localhost:5555")
        .with_network(&unique)
        .with_startup_timeout(Duration::from_secs(120))
        .start()
        .await
        .expect("start FerrisKey");
    let port = api.get_host_port_ipv4(3333).await.expect("FerrisKey port");
    FerrisKey { url: format!("http://127.0.0.1:{port}"), _api: api, _database: database }
}

/// The `ferrisflow` realm, set up as the README describes, through FerrisKey's admin API.
struct Realm {
    http: reqwest::Client,
    url: String,
    admin_token: String,
    client: String,
    secret: String,
}

/// FerrisKey wraps some replies in `data` and not others.
fn data(mut body: Value) -> Value {
    if body.get("data").is_some() { body["data"].take() } else { body }
}

impl Realm {
    async fn create(base: &str) -> Self {
        let http = reqwest::Client::new();
        let form = [("grant_type", "password"), ("client_id", "admin-cli"), ("username", "admin"), ("password", "admin")];
        let login: Value = http
            .post(format!("{base}/realms/master/protocol/openid-connect/token"))
            .form(&form)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let mut realm = Self {
            url: format!("{base}/realms/ferrisflow"),
            admin_token: login["access_token"].as_str().expect("admin token").to_owned(),
            http,
            client: String::new(),
            secret: String::new(),
        };
        let created = realm.http.post(format!("{base}/realms")).bearer_auth(&realm.admin_token);
        assert!(created.json(&json!({ "name": "ferrisflow" })).send().await.unwrap().status().is_success());
        let client = realm
            .admin(
                reqwest::Method::POST,
                "clients",
                json!({
                    "name": "ferrisflow", "client_id": "ferrisflow", "client_type": "confidential",
                    "protocol": "openid-connect", "public_client": false, "enabled": true,
                    "service_account_enabled": true, "direct_access_grants_enabled": true,
                }),
            )
            .await;
        realm.client = client["id"].as_str().unwrap().to_owned();
        let secret = realm.admin(reqwest::Method::GET, &format!("clients/{}/client-secret", realm.client), Value::Null).await;
        realm.secret = secret["client_secret"].as_str().unwrap().to_owned();
        for name in [READ, WRITE, ADMIN] {
            let scope = json!({ "name": name, "protocol": "openid-connect", "is_default": false });
            let scope = realm.admin(reqwest::Method::POST, "client-scopes", scope).await;
            let path = format!("clients/{}/default-client-scopes/{}", realm.client, scope["id"].as_str().unwrap());
            realm.admin(reqwest::Method::PUT, &path, Value::Null).await;
        }
        realm
    }

    async fn admin(&self, method: reqwest::Method, path: &str, body: Value) -> Value {
        let mut request = self.http.request(method, format!("{}/{path}", self.url)).bearer_auth(&self.admin_token);
        if !body.is_null() {
            request = request.json(&body);
        }
        let response = request.send().await.unwrap();
        let status = response.status();
        let text = response.text().await.unwrap();
        assert!(status.is_success(), "{path}: {status} {text}");
        data(serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    async fn role(&self, name: &str) -> String {
        let role = self.admin(reqwest::Method::POST, "roles", json!({ "name": name, "permissions": [] })).await;
        role["id"].as_str().unwrap().to_owned()
    }

    async fn user(&self, name: &str, roles: &[&str]) -> String {
        let profile = json!({
            "username": name, "email": format!("{name}@example.com"), "email_verified": true,
            "firstname": name, "lastname": "Test",
        });
        let id = self.admin(reqwest::Method::POST, "users", profile).await["id"].as_str().unwrap().to_owned();
        let password = json!({ "credential_type": "password", "temporary": false, "value": PASSWORD });
        self.admin(reqwest::Method::PUT, &format!("users/{id}/reset-password"), password).await;
        for role in roles {
            self.admin(reqwest::Method::POST, &format!("users/{id}/roles/{role}"), Value::Null).await;
        }
        id
    }

    async fn request_token(&self, form: &[(&str, &str)]) -> (u16, Value) {
        let mut form = form.to_vec();
        form.extend([("client_id", "ferrisflow"), ("client_secret", self.secret.as_str())]);
        let response = self
            .http
            .post(format!("{}/protocol/openid-connect/token", self.url))
            .form(&form)
            .send()
            .await
            .unwrap();
        (response.status().as_u16(), response.json().await.unwrap_or(Value::Null))
    }

    /// An access token for a user, asking for `scope`.
    async fn token(&self, user: &str, scope: &str) -> String {
        let (status, body) = self
            .request_token(&[("grant_type", "password"), ("username", user), ("password", PASSWORD), ("scope", scope)])
            .await;
        assert_eq!(status, 200, "{user}: {body}");
        body["access_token"].as_str().unwrap().to_owned()
    }

    async fn introspect(&self, token: &str) -> Value {
        self.http
            .post(format!("{}/protocol/openid-connect/token/introspect", self.url))
            .basic_auth("ferrisflow", Some(&self.secret))
            .form(&[("token", token)])
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap()
    }
}

/// The `ferrisflow-mcp` binary, killed when dropped.
struct Mcp(Child);

impl Drop for Mcp {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn mcp_command(api: &str) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ferrisflow-mcp"));
    command.args(["--url", api]);
    for variable in ["FERRISFLOW_URL", "FERRISFLOW_TOKEN", "FERRISFLOW_USERNAME", "FERRISFLOW_PASSWORD", "FERRISFLOW_MCP_TOKEN"] {
        command.env_remove(variable);
    }
    command
}

/// Start the binary on a free port and read the address it reports.
fn serve_http(api: &str, extra: &[&str]) -> (Mcp, String) {
    let mut child = mcp_command(api)
        .args(["--http", "127.0.0.1:0"])
        .args(extra)
        .stderr(Stdio::piped())
        .spawn()
        .expect("start ferrisflow-mcp");
    let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
    let url = loop {
        let line = lines.next().expect("ferrisflow-mcp stopped").unwrap();
        if let Some((_, url)) = line.split_once("listening on ") {
            break url.to_owned();
        }
    };
    // Keep draining, so the process never blocks on a full pipe.
    std::thread::spawn(move || lines.for_each(drop));
    (Mcp(child), url)
}

/// An MCP client that signs in with one access token.
struct Caller<'a> {
    url: &'a str,
    token: String,
    http: reqwest::Client,
}

impl<'a> Caller<'a> {
    fn new(url: &'a str, token: impl Into<String>) -> Self {
        Self { url, token: token.into(), http: reqwest::Client::new() }
    }

    async fn send(&self, method: &str, params: Value) -> (u16, Value) {
        let message = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
        let mut request = self.http.post(self.url).json(&message);
        if !self.token.is_empty() {
            request = request.bearer_auth(&self.token);
        }
        let response = request.send().await.unwrap();
        (response.status().as_u16(), response.json().await.unwrap_or(Value::Null))
    }

    async fn status(&self) -> u16 {
        self.send("tools/list", json!({})).await.0
    }

    async fn offered(&self) -> Vec<String> {
        let (status, reply) = self.send("tools/list", json!({})).await;
        assert_eq!(status, 200, "{reply}");
        let list = reply["result"]["tools"].as_array().unwrap().iter();
        list.map(|tool| tool["name"].as_str().unwrap().to_owned()).collect()
    }

    async fn call(&self, name: &str, arguments: Value) -> Value {
        let (status, reply) = self.send("tools/call", json!({ "name": name, "arguments": arguments })).await;
        assert_eq!(status, 200, "{name}: {reply}");
        reply
    }

    /// The result of a call that must succeed.
    async fn ok(&self, name: &str, arguments: Value) -> Value {
        let reply = self.call(name, arguments).await;
        assert_eq!(reply["result"]["isError"], false, "{name}: {reply}");
        let text = reply["result"]["content"][0]["text"].as_str().unwrap();
        serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.to_owned()))
    }

    /// Refused either by MCP, because the tool is not offered, or by the server.
    async fn refused(&self, name: &str, arguments: Value) {
        let reply = self.call(name, arguments).await;
        assert!(reply["error"]["code"] == -32602 || reply["result"]["isError"] == true, "{name}: {reply}");
    }
}

fn offered_to(scopes: &[Scope]) -> Vec<String> {
    tools().iter().filter(|tool| scopes.contains(&tool.scope)).map(|tool| tool.name.to_owned()).collect()
}

#[test]
#[ignore = "needs Docker or Podman"]
fn ferriskey_users_get_exactly_their_access() {
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
    // Removing the containers needs a runtime, also when an assertion unwinds.
    let _in_runtime = runtime.enter();
    let ferriskey = runtime.block_on(start_ferriskey());
    let realm = runtime.block_on(Realm::create(&ferriskey.url));
    // SAFETY: set before the server is built, while nothing else reads the environment.
    unsafe {
        std::env::set_var("OAUTH_INTROSPECTION_URL", format!("{}/protocol/openid-connect/token/introspect", realm.url));
        std::env::set_var("OAUTH_CLIENT_ID", "ferrisflow");
        std::env::set_var("OAUTH_CLIENT_SECRET", &realm.secret);
        std::env::set_var("OAUTH_REQUIRE_ROLES", "true");
        for variable in ["AUTH_REQUIRED", "OIDC_ENABLED", "OAUTH_READ_SCOPE", "OAUTH_WRITE_SCOPE", "OAUTH_ADMIN_SCOPE"] {
            std::env::remove_var(variable);
        }
    }
    let directory = tempfile::tempdir().unwrap();
    runtime.block_on(async {
        let core = Core::open(OpenOptions::sqlite_file(directory.path().join("server.db"))).await.unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api = format!("http://{}", listener.local_addr().unwrap());
        let router = ferrisflow::build_router(core);
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        scenarios(&realm, &api).await;
    });
}

async fn scenarios(realm: &Realm, api: &str) {
    let (read, write, admin) = (realm.role(READ).await, realm.role(WRITE).await, realm.role(ADMIN).await);
    realm.user("vera", &[&read]).await;
    let eddie = realm.user("eddie", &[&read, &write]).await;
    realm.user("ada", &[&read, &write, &admin]).await;
    realm.user("nora", &[]).await;

    let (_mcp, url) = tokio::task::block_in_place(|| serve_http(api, &[]));
    let caller = async |user: &str| Caller::new(&url, realm.token(user, "openid").await);
    let (vera, ed, ada, nora) = (caller("vera").await, caller("eddie").await, caller("ada").await, caller("nora").await);

    // The reason for OAUTH_REQUIRE_ROLES: FerrisKey puts the admin scope in the token of a
    // user who has no role at all.
    let claims = realm.introspect(&nora.token).await;
    assert!(claims["scope"].as_str().unwrap().contains(ADMIN), "{claims}");
    assert_eq!(claims["realm_access"]["roles"], json!([]), "{claims}");

    // Nobody gets in without a token FerrisKey vouches for, and a role.
    for (token, status) in [("", 401), ("not-a-token", 401), (nora.token.as_str(), 403)] {
        assert_eq!(Caller::new(&url, token).status().await, status, "{token:.20}");
    }
    let mut forged = ada.token.clone();
    forged.truncate(forged.len() - 8);
    forged.push_str("AAAAAAAA");
    assert_eq!(Caller::new(&url, forged).status().await, 401, "a changed signature");

    // Each user is offered what their roles cover.
    assert_eq!(vera.offered().await, offered_to(&[Scope::Read]));
    assert_eq!(ed.offered().await, offered_to(&[Scope::Read, Scope::Write]));
    assert_eq!(ada.offered().await.len(), tools().len());
    for (caller, name) in [(&vera, "vera"), (&ada, "ada")] {
        let session = caller.ok("session", json!({})).await;
        assert_eq!(session["principal"]["username"], name);
    }

    // A writer makes and runs a workflow; a reader sees it but cannot change or run it.
    let definition = json!({
        "document": { "dsl": "1.0.0", "namespace": "default", "name": "greet", "version": "1.0.0" },
        "do": [{ "start": { "set": { "message": "hi" } } }],
    });
    let created = ed.ok("create_workflow", json!({ "name": "Greet", "definition_json": definition.to_string() })).await;
    let id = created["id"].clone();
    assert_eq!(ed.ok("run_workflow", json!({ "id": id })).await["success"], true);
    assert_eq!(vera.ok("get_workflow", json!({ "id": id })).await["name"], "Greet");
    assert_eq!(vera.ok("list_executions", json!({ "workflow_id": id })).await.as_array().unwrap().len(), 1);
    for (name, arguments) in [
        ("run_workflow", json!({ "id": id })),
        ("delete_workflow", json!({ "id": id })),
        ("update_workflow", json!({ "id": id, "name": "Taken" })),
        ("call_api", json!({ "method": "DELETE", "path": format!("/api/workflows/{id}") })),
    ] {
        vera.refused(name, arguments).await;
    }
    assert_eq!(vera.ok("get_workflow", json!({ "id": id })).await["name"], "Greet", "nothing changed it");

    // Secrets and accounts are the administrator's.
    let variable = json!({ "name": "region", "value": "eu", "secret": false });
    for caller in [&vera, &ed] {
        caller.refused("create_variable", variable.clone()).await;
        caller.refused("list_credentials", json!({})).await;
        caller.refused("get_table_records", json!({ "table": "app_settings" })).await;
    }
    ed.refused("call_api", json!({ "method": "GET", "path": "/api/variables" })).await;
    ada.ok("create_variable", variable).await;
    assert_eq!(ada.ok("list_variables", json!({})).await[0]["name"], "region");
    ada.ok("get_table_records", json!({ "table": "app_settings" })).await;

    // Everything a user is offered to read, the server lets them read.
    for caller in [&vera, &ed, &ada] {
        for name in caller.offered().await {
            let tool = tools().into_iter().find(|tool| tool.name == name).unwrap();
            let takes_nothing = tool.describe()["inputSchema"]["required"] == json!([]);
            if tool.access == Access::Read && takes_nothing && name != "get_appearance" {
                caller.ok(&name, json!({})).await;
            }
        }
    }

    // A service account has no role, so asking for the admin scope gets it nothing.
    let (status, service) =
        realm.request_token(&[("grant_type", "client_credentials"), ("scope", "openid ferrisflow:admin")]).await;
    assert_eq!(status, 200, "{service}");
    assert_eq!(Caller::new(&url, service["access_token"].as_str().unwrap()).status().await, 403);

    // A read-only gateway holds back changes even from an administrator.
    let (_read_only, read_only_url) = tokio::task::block_in_place(|| serve_http(api, &["--read-only"]));
    let careful = Caller::new(&read_only_url, ada.token.clone());
    assert!(careful.offered().await.iter().all(|name| {
        tools().iter().any(|tool| tool.name == name && tool.access == Access::Read)
    }));
    careful.refused("delete_workflow", json!({ "id": id })).await;

    // Over stdio the process holds one user's token, and the server holds them to it.
    let replies = tokio::task::block_in_place(|| {
        stdio(api, &vera.token, &[("list_workflows", json!({})), ("delete_workflow", json!({ "id": id }))])
    });
    assert_eq!(replies[0]["result"]["isError"], false, "{}", replies[0]);
    assert_eq!(replies[1]["result"]["isError"], true, "{}", replies[1]);

    // Taking a role away reaches the next token; the one already issued keeps it until it expires.
    realm.admin(reqwest::Method::DELETE, &format!("users/{eddie}/roles/{write}"), Value::Null).await;
    assert_eq!(ed.offered().await, offered_to(&[Scope::Read, Scope::Write]));
    let demoted = Caller::new(&url, realm.token("eddie", "openid").await);
    assert_eq!(demoted.offered().await, offered_to(&[Scope::Read]));

    // Disabling a user stops the tokens they already hold.
    let profile = json!({
        "username": "eddie", "email": "eddie@example.com", "email_verified": true,
        "firstname": "eddie", "lastname": "Test", "enabled": false,
    });
    realm.admin(reqwest::Method::PUT, &format!("users/{eddie}"), profile).await;
    for token in [ed.token.as_str(), demoted.token.as_str()] {
        assert_eq!(Caller::new(&url, token).status().await, 401);
    }
    assert_eq!(vera.status().await, 200, "others are unaffected");
}

/// Run the binary over stdio with `token`, make the calls and return the replies in order.
fn stdio(api: &str, token: &str, calls: &[(&str, Value)]) -> Vec<Value> {
    let mut child = mcp_command(api)
        .env("FERRISFLOW_TOKEN", token)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("start ferrisflow-mcp");
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap()).lines();
    let replies = calls
        .iter()
        .enumerate()
        .map(|(id, (name, arguments))| {
            let message = json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call",
                "params": { "name": name, "arguments": arguments } });
            writeln!(input, "{message}").unwrap();
            serde_json::from_str(&output.next().expect("a reply").unwrap()).unwrap()
        })
        .collect();
    drop(input);
    assert!(child.wait().unwrap().success());
    replies
}
