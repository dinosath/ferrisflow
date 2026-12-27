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

mod common;

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use common::*;
use ferrisflow_core::{Core, OpenOptions, services::users::UserInput};
use ferrisflow_mcp::{Access, Scope, tools};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, Command, Stdio},
};

/// A local account in the server's database, so that there is a password hash to go after.
const LOCAL_PASSWORD: &str = "a-local-password-worth-stealing";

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

fn jwt_claims(token: &str) -> Value {
    let payload = token.split('.').nth(1).expect("a JWT");
    serde_json::from_slice(&URL_SAFE_NO_PAD.decode(payload).unwrap()).unwrap()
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
    // SAFETY: the server is built below, and nothing else runs yet.
    unsafe { configure_server(&realm) };
    let directory = tempfile::tempdir().unwrap();
    runtime.block_on(async {
        let mut options = OpenOptions::sqlite_file(directory.path().join("server.db"));
        options.seed_admin = true;
        let core = Core::open(options).await.unwrap();
        core.users()
            .create(UserInput {
                username: "local".into(),
                email: None,
                display_name: "Local".into(),
                password: Some(LOCAL_PASSWORD.into()),
            })
            .await
            .unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api = format!("http://{}", listener.local_addr().unwrap());
        let router = ferrisflow::build_router(core);
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        scenarios(&realm, &api).await;
    });
}

async fn scenarios(realm: &Realm, api: &str) {
    let [read, write, admin] = realm.scope_roles().await;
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
    let roles = &jwt_claims(&nora.token)["realm_access"]["roles"];
    assert!(roles.as_array().is_none_or(|roles| roles.is_empty()), "{roles}");

    // Nobody gets in without a token FerrisKey vouches for, and a role.
    for (token, status) in [("", 401), ("not-a-token", 401), (nora.token.as_str(), 403)] {
        assert_eq!(Caller::new(&url, token).status().await, status, "{token:.20}");
    }
    let mut forged = ada.token.clone();
    forged.truncate(forged.len() - 8);
    forged.push_str("AAAAAAAA");
    assert_eq!(Caller::new(&url, forged).status().await, 401, "a changed signature");

    // Roles written into a token by hand count for nothing, signed, unsigned or otherwise.
    let mut claims = jwt_claims(&vera.token);
    claims["realm_access"] = json!({ "roles": [READ, WRITE, ADMIN] });
    let parts: Vec<&str> = vera.token.split('.').collect();
    let encode = |value: &Value| URL_SAFE_NO_PAD.encode(value.to_string());
    let unsigned_header = json!({ "alg": "none", "typ": "JWT" });
    for forged in [
        format!("{}.{}.{}", parts[0], encode(&claims), parts[2]),
        format!("{}.{}.", encode(&unsigned_header), encode(&claims)),
        format!("{}.{}.AAAA", parts[0], encode(&claims)),
    ] {
        assert_eq!(Caller::new(&url, forged).status().await, 401);
    }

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

    accounts_stay_out_of_reach(&vera, &ed, &ada).await;
    a_callers_sign_in_is_not_recorded(&vera, &ada).await;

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

/// A query or content route that reached the accounts would show a hash, or succeed.
async fn kept_out(caller: &Caller<'_>, name: &str, arguments: Value) {
    let reply = caller.call(name, arguments.clone()).await;
    let text = reply.to_string();
    assert!(!text.contains("$argon2"), "{name} {arguments}: {text}");
    let refused = reply["error"].is_object()
        || reply["result"]["isError"] == true
        || serde_json::from_str::<Value>(reply["result"]["content"][0]["text"].as_str().unwrap())
            .is_ok_and(|run| run["success"] == false);
    assert!(refused, "{name} {arguments}: {text}");
}

fn workflow_running(name: &str, sql: &str) -> String {
    json!({
        "document": { "dsl": "1.0.3", "namespace": "attack", "name": name, "version": "1.0.0" },
        "do": [{ "query": { "call": "core.database", "with": { "operation": "executeQuery", "query": sql } } }],
    })
    .to_string()
}

/// Write access must not turn into administrator access by way of the server's database.
async fn accounts_stay_out_of_reach(vera: &Caller<'_>, ed: &Caller<'_>, ada: &Caller<'_>) {
    let before = ada.ok("get_table_records", json!({ "table": "users" })).await;
    let settings = ada.ok("get_table_records", json!({ "table": "app_settings" })).await;
    assert!(settings.to_string().contains("$argon2"), "there is something to protect");

    // The built-in content routes take a table name from the address.
    for table in ["users", "USERS", "app_settings", "credentials", "variables"] {
        for caller in [vera, ed] {
            kept_out(caller, "read_data", json!({ "path": format!("/api/content/{table}") })).await;
            kept_out(caller, "read_data", json!({ "path": format!("/api/content/{table}/1") })).await;
        }
        let path = format!("/api/content/{table}/1");
        let body = json!({ "password_hash": "mine", "value": "mine" });
        kept_out(ed, "call_api", json!({ "method": "PUT", "path": path, "body": body })).await;
        kept_out(ed, "call_api", json!({ "method": "DELETE", "path": path })).await;
    }

    // A writer's own SQL, run directly or saved first.
    for (number, sql) in [
        "SELECT * FROM users",
        "SELECT value FROM \"app_settings\"",
        "UPDATE app_settings SET value = 'mine'",
        "CREATE VIEW leak AS SELECT * FROM users",
        "SELECT * FROM database_events",
        "ATTACH DATABASE 'server.db' AS other",
    ]
    .into_iter()
    .enumerate()
    {
        let definition = workflow_running(&format!("sql-{number}"), sql);
        kept_out(ed, "run_definition", json!({ "definition_json": definition })).await;
        let saved = ed.ok("create_workflow", json!({ "name": sql, "definition_json": definition })).await;
        kept_out(ed, "run_workflow", json!({ "id": saved["id"] })).await;
    }
    // The same node still serves ordinary tables.
    let allowed = workflow_running("allowed", "SELECT uid FROM content_types");
    assert_eq!(ed.ok("run_definition", json!({ "definition_json": allowed })).await["success"], true);

    // Watching a table would hand over its rows as they change.
    kept_out(ed, "wait_for_database_event", json!({ "table": "users" })).await;
    let body = json!({ "table": "app_settings" });
    kept_out(ed, "call_api", json!({ "method": "POST", "path": "/api/database/events/listen", "body": body })).await;

    assert_eq!(ada.ok("get_table_records", json!({ "table": "users" })).await, before);
    assert_eq!(ada.ok("get_table_records", json!({ "table": "app_settings" })).await, settings);
}

/// Readers see the run history, so a run must not keep what its caller signed in with.
async fn a_callers_sign_in_is_not_recorded(vera: &Caller<'_>, ada: &Caller<'_>) {
    ada.ok("call_api", json!({ "method": "GET", "path": "/api/content-type-registry" })).await;
    let runs = vera.ok("list_executions", json!({ "limit": 1 })).await;
    let run = vera.ok("get_execution", json!({ "id": runs[0]["id"] })).await.to_string();
    assert!(run.contains("content-type-registry"), "the run of that call: {run}");
    assert!(!run.contains(&ada.token), "the token is in the history");
    assert!(!run.to_lowercase().contains("authorization"), "{run}");
}
