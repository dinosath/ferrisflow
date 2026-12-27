//! Per-user authorization, end to end: an identity provider that answers introspection, a real
//! Ferrisflow server, and the MCP gateway in front of it.
//!
//! The server reads its settings from the environment, so this file holds a single test.

use axum::{Form, Json, Router, routing::post};
use ferrisflow_core::{Core, OpenOptions, services::users::UserInput};
use ferrisflow_mcp::{Gateway, Scope, Scopes, tools};
use serde_json::{Value, json};
use std::collections::HashMap;
use tokio::net::TcpListener;

/// Listen on a free loopback port and serve `router` there.
async fn start(router: Router) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    url
}

/// The token is its own description: the scopes it carries, or `revoked`.
async fn introspect(Form(form): Form<HashMap<String, String>>) -> Json<Value> {
    let scope = match form["token"].as_str() {
        "reader" => "ferrisflow:read",
        "writer" => "ferrisflow:read ferrisflow:write",
        "outsider" => "openid profile",
        _ => return Json(json!({ "active": false })),
    };
    Json(json!({ "active": true, "sub": form["token"], "scope": scope }))
}

#[test]
fn each_caller_gets_their_own_access() {
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
    let provider = runtime.block_on(start(Router::new().route("/introspect", post(introspect))));
    // SAFETY: set before the server is built, while no other thread reads the environment.
    unsafe {
        std::env::set_var("OAUTH_INTROSPECTION_URL", format!("{provider}/introspect"));
        std::env::set_var("OAUTH_CLIENT_ID", "ferrisflow");
        std::env::set_var("OAUTH_CLIENT_SECRET", "secret");
        std::env::set_var("ADMIN_PASSWORD", "admin-password-for-tests");
    }
    let directory = tempfile::tempdir().unwrap();
    runtime.block_on(async {
        let mut options = OpenOptions::sqlite_file(directory.path().join("server.db"));
        options.seed_admin = true;
        let core = Core::open(options).await.unwrap();
        core.users()
            .create(UserInput {
                username: "sam".into(),
                email: None,
                display_name: "Sam".into(),
                password: Some("sam-password-for-tests".into()),
            })
            .await
            .unwrap();
        let api = start(ferrisflow::build_router(core)).await;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/mcp", listener.local_addr().unwrap());
        let gateway = Gateway::new(&api, Scopes::default(), false);
        tokio::task::LocalSet::new()
            .run_until(async move {
                tokio::select! {
                    stopped = gateway.serve_http(listener) => panic!("the gateway stopped: {stopped:?}"),
                    () = check(url) => {}
                }
            })
            .await;
    });
}

async fn check(url: String) {
    let client = reqwest::Client::new();
    let request = |who: Option<(&str, &str)>, method: &str, params: Value| {
        let message = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
        let request = client.post(&url).json(&message);
        match who {
            Some(("bearer", token)) => request.bearer_auth(token),
            Some((username, password)) => request.basic_auth(username, Some(password)),
            None => request,
        }
        .send()
    };
    let offered = async |who| {
        let reply: Value = request(Some(who), "tools/list", json!({})).await.unwrap().json().await.unwrap();
        let names = reply["result"]["tools"].as_array().unwrap().iter();
        names.map(|tool| tool["name"].as_str().unwrap().to_owned()).collect::<Vec<_>>()
    };
    let call = async |who, name: &str, arguments: Value| -> Value {
        let params = json!({ "name": name, "arguments": arguments });
        request(Some(who), "tools/call", params).await.unwrap().json().await.unwrap()
    };
    let of = |scopes: &[Scope]| {
        tools().iter().filter(|tool| scopes.contains(&tool.scope)).map(|tool| tool.name.to_owned()).collect::<Vec<_>>()
    };

    let reader = ("bearer", "reader");
    let writer = ("bearer", "writer");
    let sam = ("sam", "sam-password-for-tests");
    let admin = ("admin", "admin-password-for-tests");

    // No sign-in, a bad one, or one without any Ferrisflow access gets nothing at all.
    for (who, status) in [
        (None, 401),
        (Some(("bearer", "revoked")), 401),
        (Some(("sam", "wrong-password-entirely")), 401),
        (Some(("nobody", "wrong-password-entirely")), 401),
        (Some(("bearer", "outsider")), 403),
    ] {
        for method in ["initialize", "tools/list", "tools/call"] {
            let reply = request(who, method, json!({ "name": "list_workflows" })).await.unwrap();
            assert_eq!(reply.status(), status, "{who:?} {method}");
        }
    }

    assert_eq!(offered(reader).await, of(&[Scope::Read]));
    assert_eq!(offered(writer).await, of(&[Scope::Read, Scope::Write]));
    assert_eq!(offered(sam).await, of(&[Scope::Read, Scope::Write]));
    assert_eq!(offered(admin).await.len(), tools().len());

    // Hiding a tool is not the guard: calling it anyway is refused.
    for (who, name) in [(reader, "create_workflow"), (writer, "list_users"), (sam, "list_credentials")] {
        let reply = call(who, name, json!({})).await;
        assert_eq!(reply["error"]["code"], -32602, "{reply}");
    }
    // The server still decides where a general tool may go.
    let reply = call(sam, "call_api", json!({ "method": "GET", "path": "/api/users" })).await;
    assert_eq!(reply["result"]["isError"], true, "{reply}");

    // Password hashes are for administrators, through either tool.
    for table in ["users", "app_settings"] {
        for who in [reader, sam] {
            let reply = call(who, "get_table_records", json!({ "table": table })).await;
            assert_eq!(reply["result"]["isError"], true, "{who:?} {table}: {reply}");
        }
        let path = format!("/api/database/tables/{table}/records");
        let reply = call(sam, "call_api", json!({ "method": "GET", "path": path })).await;
        assert_eq!(reply["result"]["isError"], true, "{reply}");
        let reply = call(admin, "get_table_records", json!({ "table": table })).await;
        assert_eq!(reply["result"]["isError"], false, "{reply}");
    }
    let reply = call(reader, "get_table_records", json!({ "table": "plugins" })).await;
    assert_eq!(reply["result"]["isError"], false, "{reply}");

    // Everything a role is offered to read, the server lets it read.
    for who in [reader, writer, sam, admin] {
        for name in offered(who).await {
            let tool = tools().into_iter().find(|tool| tool.name == name).unwrap();
            let takes_nothing = tool.describe()["inputSchema"]["required"] == json!([]);
            if tool.access == ferrisflow_mcp::Access::Read && takes_nothing && name != "get_appearance" {
                let reply = call(who, &name, json!({})).await;
                assert_eq!(reply["result"]["isError"], false, "{who:?} {name}: {reply}");
            }
        }
    }

    // One user's sign-in never carries over to the next request.
    let session = call(sam, "session", json!({})).await;
    assert!(session["result"]["content"][0]["text"].as_str().unwrap().contains("sam"));
    assert_eq!(request(None, "tools/list", json!({})).await.unwrap().status(), 401);
}
