//! The server end to end, against a real on-device store in a temporary folder.

use ferrisflow_local::LocalStore;
use ferrisflow_mcp::{Access, Server, tools};
use serde_json::{Value, json};

struct Harness {
    server: Server,
    read_only: Server,
    runtime: tokio::runtime::Runtime,
    // Dropped after the servers that use them.
    _store: LocalStore,
    _dir: tempfile::TempDir,
}

impl Harness {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let store = LocalStore::open_without_background(dir.path()).unwrap();
        Self {
            server: Server::new(store.backend(), false),
            read_only: Server::new(store.backend(), true),
            runtime: tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap(),
            _store: store,
            _dir: dir,
        }
    }

    fn request(&self, server: &Server, method: &str, params: Value) -> Value {
        let message = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
        self.runtime.block_on(server.handle(message)).expect("a reply")
    }

    /// The text of a tool result, and whether it is an error.
    fn raw(&self, name: &str, arguments: Value) -> (String, bool) {
        let reply = self.request(&self.server, "tools/call", json!({ "name": name, "arguments": arguments }));
        let result = &reply["result"];
        let text = result["content"][0]["text"].as_str().unwrap_or_else(|| panic!("{name}: {reply}"));
        (text.to_owned(), result["isError"] == true)
    }

    fn call(&self, name: &str, arguments: Value) -> Value {
        let (text, is_error) = self.raw(name, arguments);
        assert!(!is_error, "{name}: {text}");
        serde_json::from_str(&text).unwrap_or(Value::String(text))
    }

    fn refused(&self, name: &str, arguments: Value) -> String {
        let (text, is_error) = self.raw(name, arguments);
        assert!(is_error, "{name} should have failed: {text}");
        text
    }
}

const DEFINITION: &str = r#"{"document":{"dsl":"1.0.0","namespace":"default","name":"greet","version":"1.0.0"},
"do":[{"start":{"set":{"message":"hi"}}}]}"#;

#[test]
fn initialize_and_list_tools() {
    let harness = Harness::new();
    let reply = harness.request(&harness.server, "initialize", json!({ "protocolVersion": "2025-03-26" }));
    assert_eq!(reply["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(reply["result"]["serverInfo"]["name"], "ferrisflow");

    let listed = harness.request(&harness.server, "tools/list", json!({}));
    assert_eq!(listed["result"]["tools"].as_array().unwrap().len(), tools().len());
    let mut names: Vec<_> = tools().iter().map(|tool| tool.name).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), tools().len(), "tool names are unique");

    let unknown = harness.request(&harness.server, "nope", json!({}));
    assert_eq!(unknown["error"]["code"], -32601);
    let notification = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
    assert!(harness.runtime.block_on(harness.server.handle(notification)).is_none());
}

#[test]
fn every_listed_tool_is_handled() {
    let harness = Harness::new();
    for tool in tools() {
        let schema = tool.describe()["inputSchema"].clone();
        let arguments: serde_json::Map<_, _> = schema["required"]
            .as_array()
            .unwrap()
            .iter()
            .map(|name| {
                let name = name.as_str().unwrap();
                let value = match schema["properties"][name]["type"].as_str() {
                    Some("integer") => json!(999_999),
                    Some("boolean") => json!(false),
                    Some("object") => json!({}),
                    _ => json!("x"),
                };
                (name.to_owned(), value)
            })
            .collect();
        // Rotating a key succeeds with no arguments; the point is only that each name is known.
        let (text, _) = harness.raw(tool.name, Value::Object(arguments));
        assert!(!text.starts_with("Unknown tool"), "{}", tool.name);
    }
}

#[test]
fn workflows_from_creation_to_deletion() {
    let harness = Harness::new();
    let created = harness.call("create_workflow", json!({ "name": "Greet", "definition_json": DEFINITION }));
    let id = created["id"].clone();

    let listed = harness.call("list_workflows", json!({ "search": "Greet" }));
    assert_eq!(listed["total"], 1);
    assert!(listed["items"][0].get("definition_json").is_none());

    // A partial update keeps what was not sent.
    let updated = harness.call("update_workflow", json!({ "id": id, "description": "Says hi" }));
    assert_eq!(updated["name"], "Greet");
    assert_eq!(updated["description"], "Says hi");

    let outcome = harness.call("run_workflow", json!({ "id": id }));
    assert_eq!(outcome["success"], true, "{outcome}");
    let runs = harness.call("list_executions", json!({ "workflow_id": id }));
    assert_eq!(runs.as_array().unwrap().len(), 1);
    let run = harness.call("get_execution", json!({ "id": runs[0]["id"] }));
    assert!(!run["logs"].as_array().unwrap().is_empty());
    assert_eq!(harness.call("run_definition", json!({ "definition_json": DEFINITION }))["success"], true);

    let yaml = harness.call("export_workflow", json!({ "id": id, "format": "yaml" }));
    harness.call("import_workflow", json!({ "text": yaml }));
    let copy = harness.call("duplicate_workflow", json!({ "id": id }));
    assert_eq!(copy["name"], "Copy of Greet");

    harness.call("delete_workflow", json!({ "id": id }));
    harness.refused("get_workflow", json!({ "id": id }));

    // The history brings it back, and an earlier revision with it.
    let deleted = harness.call("list_deleted_workflows", json!({}));
    assert_eq!(deleted[0]["id"], id);
    assert!(deleted[0].get("definition_json").is_none());
    let recovered = harness.call("recover_workflow", json!({ "id": id }));
    assert_eq!((&recovered["id"], &recovered["description"]), (&id, &json!("Says hi")));
    let revisions = harness.call("list_workflow_revisions", json!({ "id": id }));
    let changes: Vec<_> = revisions.as_array().unwrap().iter().map(|entry| entry["change"].as_str().unwrap()).collect();
    assert_eq!(changes, ["recovered", "deleted", "updated", "created"]);
    let first = harness.call("get_workflow_revision", json!({ "id": id, "revision": 1 }));
    assert!(first["definition_json"].is_string());
    let restored = harness.call("restore_workflow_revision", json!({ "id": id, "revision": 1 }));
    assert_eq!(restored["description"], Value::Null);

    harness.refused("purge_workflow", json!({ "id": id }));
    harness.call("delete_workflow", json!({ "id": id }));
    harness.call("purge_workflow", json!({ "id": id }));
    harness.refused("recover_workflow", json!({ "id": id }));
}

#[test]
fn content_types_and_records_are_reachable() {
    let harness = Harness::new();
    let package = json!({
        "id": "acme.inventory", "name": "Inventory", "version": "1.0.0",
        "dependencies": [{ "id": "ferrisflow.content-types", "version": "*" }],
        "database": { "contentTypes": [{ "uid": "products", "display_name": "Products",
            "schema": { "fields": [{ "name": "name", "label": "Name", "type": "text", "required": true }] } }] },
    });
    harness.call("install_plugin", json!({ "package": package }));
    let plugins = harness.call("list_plugins", json!({}));
    assert!(plugins.as_array().unwrap().iter().any(|plugin| plugin["uid"] == "acme.inventory"));

    let written = harness.call(
        "call_api",
        json!({ "method": "POST", "path": "/api/content/products", "body": { "name": "Bolt" } }),
    );
    assert_eq!(written["success"], true, "{written}");
    let read = harness.call("read_data", json!({ "path": "/api/content/products" }));
    assert!(read.to_string().contains("Bolt"), "{read}");
    harness.refused("read_data", json!({ "path": "/api/users" }));

    let shown = harness.call("set_plugin_public", json!({ "uid": "acme.inventory", "public": true }));
    assert_eq!(shown["visibility"], "public", "{shown}");
    let hidden = harness.call("set_plugin_public", json!({ "uid": "acme.inventory", "public": false }));
    assert_eq!(hidden["visibility"], "private", "{hidden}");
    harness.call("list_public_content", json!({}));
    harness.call("set_plugin_enabled", json!({ "uid": "acme.inventory", "enabled": false }));
    harness.call("delete_plugin", json!({ "uid": "acme.inventory" }));
}

#[test]
fn secrets_are_write_only_and_survive_a_partial_update() {
    let harness = Harness::new();
    let credential = harness.call(
        "create_credential",
        json!({ "name": "github", "kind": "bearer", "fields": { "token": "s3cret-token" } }),
    );
    assert!(!credential.to_string().contains("s3cret-token"));
    let updated = harness.call(
        "update_credential",
        json!({ "id": credential["id"], "description": "CI", "labels": { "tags": ["ci"] } }),
    );
    assert_eq!(updated["secrets_set"], json!(["token"]));
    assert_eq!(updated["name"], "github");

    let variable = harness.call("create_variable", json!({ "name": "region", "value": "eu", "secret": false }));
    let renamed = harness.call("update_variable", json!({ "id": variable["id"], "name": "zone" }));
    assert_eq!((renamed["name"].as_str(), renamed["value"].as_str()), (Some("zone"), Some("eu")));
}

#[test]
fn settings_and_users() {
    let harness = Harness::new();
    harness.call("set_appearance", json!({ "theme": "dark" }));
    assert_eq!(harness.call("get_appearance", json!({}))["theme"], "dark");

    let user = harness.call("create_user", json!({ "username": "sam", "display_name": "Sam" }));
    let updated = harness.call("update_user", json!({ "id": user["id"], "email": "sam@example.com" }));
    assert_eq!(updated["display_name"], "Sam");

    let provider = harness.call(
        "create_ai_provider",
        json!({ "name": "Local", "provider": "ollama", "base_url": "http://localhost:11434/v1", "model": "m", "active": true }),
    );
    let changed = harness.call("update_ai_provider", json!({ "id": provider["id"], "model": "n" }));
    assert_eq!((changed["model"].as_str(), changed["active"].as_bool()), (Some("n"), Some(true)));
}

#[test]
fn a_misspelled_argument_is_refused() {
    let harness = Harness::new();
    let message = harness.refused("create_variable", json!({ "name": "a", "vaule": "b" }));
    assert!(message.contains("vaule"), "{message}");
    assert!(harness.refused("get_workflow", json!({})).contains("`id` is required"));
}

#[test]
fn read_only_offers_and_runs_only_reads() {
    let harness = Harness::new();
    let listed = harness.request(&harness.read_only, "tools/list", json!({}));
    let offered = listed["result"]["tools"].as_array().unwrap();
    assert_eq!(offered.len(), tools().iter().filter(|tool| tool.access == Access::Read).count());
    assert!(offered.iter().all(|tool| tool["annotations"]["readOnlyHint"] == true));
    let reply = harness.request(
        &harness.read_only,
        "tools/call",
        json!({ "name": "delete_workflow", "arguments": { "id": 1 } }),
    );
    assert_eq!(reply["error"]["code"], -32602);
}

#[test]
fn serves_lines_until_the_input_closes() {
    let harness = Harness::new();
    let input: &[u8] = b"{\"jsonrpc\":\"2.0\",\"id\":7,\"method\":\"ping\"}\nnot json\n";
    let (mut reader, writer) = tokio::io::duplex(4096);
    let text = harness.runtime.block_on(async {
        harness.server.clone().serve(input, writer).await.unwrap();
        let mut text = String::new();
        tokio::io::AsyncReadExt::read_to_string(&mut reader, &mut text).await.unwrap();
        text
    });
    let replies: Vec<Value> = text.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
    assert_eq!(replies.len(), 2);
    assert!(replies.iter().any(|reply| reply["id"] == 7 && reply["result"] == json!({})));
    assert!(replies.iter().any(|reply| reply["error"]["code"] == -32700));
}

const TOKEN: &str = "open-sesame";

/// A client that sends the owner's token.
fn signed_in() -> reqwest::Client {
    let value = format!("Bearer {TOKEN}").parse().unwrap();
    reqwest::Client::builder()
        .default_headers([(reqwest::header::AUTHORIZATION, value)].into_iter().collect())
        .build()
        .unwrap()
}

/// Run `client` against the server listening on a free loopback port.
fn over_http<F: Future<Output = ()>>(client: impl FnOnce(String) -> F) {
    let harness = Harness::new();
    harness.runtime.block_on(async {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/mcp", listener.local_addr().unwrap());
        let server = harness.server.clone().serve_http(listener, TOKEN.to_owned());
        tokio::select! {
            stopped = server => panic!("the server stopped: {stopped:?}"),
            () = client(url) => {}
        }
    });
}

#[test]
fn http_answers_requests_and_acknowledges_notifications() {
    over_http(|url| async move {
        let client = signed_in();
        let call = json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call",
            "params": { "name": "create_workflow", "arguments": { "name": "Greet", "definition_json": DEFINITION } } });
        let reply = client.post(&url).json(&call).send().await.unwrap();
        assert_eq!(reply.status(), 200);
        let body: Value = reply.json().await.unwrap();
        assert_eq!((body["id"].as_i64(), body["result"]["isError"].as_bool()), (Some(3), Some(false)), "{body}");

        let notification = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
        assert_eq!(client.post(&url).json(&notification).send().await.unwrap().status(), 202);
        assert_eq!(client.get(&url).send().await.unwrap().status(), 405);
        let batch = client.post(&url).json(&json!([call])).send().await.unwrap();
        assert_eq!(batch.status(), 400);
    });
}

#[test]
fn http_refuses_foreign_origins_and_other_content() {
    over_http(|url| async move {
        let client = signed_in();
        let ping = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" });
        for (origin, status) in [("https://evil.example", 403), ("null", 403), ("http://localhost:3000", 200)] {
            let reply = client.post(&url).header("origin", origin).json(&ping).send().await.unwrap();
            assert_eq!(reply.status(), status, "{origin}");
        }
        let plain = client.post(&url).header("content-type", "text/plain").body(ping.to_string());
        assert_eq!(plain.send().await.unwrap().status(), 415);
        let version = client.post(&url).header("mcp-protocol-version", "1999-01-01").json(&ping);
        assert_eq!(version.send().await.unwrap().status(), 400);
    });
}

#[test]
fn http_with_a_token_needs_it() {
    over_http(|url| async move {
        let client = reqwest::Client::new();
        let ping = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" });
        assert_eq!(client.post(&url).json(&ping).send().await.unwrap().status(), 401);
        assert_eq!(client.post(&url).bearer_auth("wrong").json(&ping).send().await.unwrap().status(), 401);
        assert_eq!(client.post(&url).bearer_auth("open-sesame").json(&ping).send().await.unwrap().status(), 200);
    });
}
