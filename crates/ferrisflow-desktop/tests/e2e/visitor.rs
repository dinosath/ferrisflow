//! Someone who is not signed in, on a real server: what they can read, and that they cannot change it.

use crate::harness::Ui;
use ferrisflow_client::HttpBackend;
use ferrisflow_core::{
    Core, OpenOptions,
    models::workflow::WorkflowCreate,
    services::users::UserInput,
};
use gpui_kit::TestAppContext;
use serde_json::{Value, json};
use std::rc::Rc;
use tokio::runtime::Runtime;

const PASSWORD: &str = "editor-password-123";

/// The real server on a free port, with one account and an empty database.
struct Server {
    runtime: Runtime,
    core: Core,
    address: String,
}

impl Server {
    /// Lives until the test process ends, see [`Server::enter`].
    fn start() -> &'static Self {
        let runtime = Runtime::new().unwrap();
        let (core, address) = runtime.block_on(async {
            let options = OpenOptions { database_url: "sqlite::memory:".to_owned(), seed_admin: false };
            let core = Core::open(options).await.unwrap();
            let editor = UserInput {
                username: "editor".to_owned(),
                email: None,
                display_name: "Editor".to_owned(),
                password: Some(PASSWORD.to_owned()),
            };
            core.users().create(editor).await.unwrap();
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = format!("http://{}", listener.local_addr().unwrap());
            let router = ferrisflow::build_router(core.clone());
            tokio::spawn(async move { axum::serve(listener, router).await });
            (core, address)
        });
        Box::leak(Box::new(Self { runtime, core, address }))
    }

    /// Lets this thread's requests find the runtime, for good. GPUI finishes the work that is left
    /// after the test's body has returned, so a guard held by the body would be gone too early.
    fn enter(&'static self) {
        std::mem::forget(self.runtime.enter());
    }

    fn backend(&self) -> Rc<HttpBackend> {
        Rc::new(HttpBackend::new(self.address.clone()))
    }

    /// The bundled Novels plugin with one novel and one chapter.
    fn add_novels(&self) {
        let package = serde_json::from_str(include_str!("../../../ferrisflow-server/plugins/local.novels.json")).unwrap();
        self.runtime.block_on(async {
            self.core.plugins().install(package).await.unwrap();
            for (path, record) in [
                (
                    "/api/collections/local_novels_novel",
                    json!({ "title": "Dune", "source": "https://example.com/dune", "synopsis": "Spice." }),
                ),
                (
                    "/api/collections/local_novels_chapter",
                    json!({
                        "novel_source": "https://example.com/dune", "number": 1, "title": "Arrival",
                        "source_url": "https://example.com/dune/1", "body": "<p>Sand.</p>",
                    }),
                ),
            ] {
                let call = ferrisflow_core::services::workflows::RestCall {
                    method: "POST".to_owned(),
                    path: path.to_owned(),
                    query: None,
                    headers: Default::default(),
                    body: record,
                };
                let saved = self.core.workflows().call_rest(call).await.unwrap();
                assert_eq!(saved["success"], true, "{saved}");
            }
        });
    }

    fn add_workflow(&self, name: &str, metadata: Value) {
        let mut document =
            json!({ "dsl": "1.0.0", "namespace": "tests", "name": name, "version": "0.1.0", "metadata": metadata });
        document["metadata"]["exposedTo"] = json!(["view"]);
        let definition = json!({
            "document": document,
            "do": [{ "answer": { "set": { "rows": [{ "id": 1, "name": "Ada" }] } } }],
        });
        let draft = WorkflowCreate {
            active: true,
            definition_json: definition.to_string(),
            description: Some("Lists people".to_owned()),
            name: name.to_owned(),
            version: 1,
        };
        self.runtime.block_on(self.core.workflows().create(draft)).unwrap();
    }

    fn add_page(&self, id: &str, name: &str, visibility: &str) {
        let page = json!({
            "id": id, "source": "core.page", "type": "grid", "name": name, "visibility": visibility,
            "options": { "showContent": false },
            "components": [
                { "id": "list", "component": "ferrisflow/list", "inputs": {
                    "title": "People", "sourceMode": "workflow", "itemsPath": "rows", "itemLabel": "name", "showSearch": true
                } },
                { "id": "go", "component": "ferrisflow/button", "inputs": { "label": "Send", "action": "workflow" } }
            ],
            "workflows": {
                "component-list": { "workflow": { "namespace": "tests", "name": "people", "version": "*" } },
                "pageAction": { "workflow": { "namespace": "tests", "name": "people", "version": "*" } },
            },
        });
        self.runtime.block_on(self.core.content_views().create("core.page", page)).unwrap();
    }
}

fn sign_in(ui: &mut Ui, password: &str) {
    ui.fill("Username", "editor");
    ui.fill("Password", password);
    ui.click_role(gpui_kit::Role::Button, "Sign in");
}

#[gpui_kit::test]
async fn a_visitor_reads_a_novel_and_gets_the_editing_actions_after_signing_in(cx: &mut TestAppContext) {
    let server = Server::start();
    server.add_novels();
    server.enter();
    let mut ui = Ui::open(cx, 1300., server.backend()).await;

    ui.wait_for_label("Dune");
    for hidden in ["Create…", "Edit…", "Plugins", "Home", "Workflows"] {
        assert!(!ui.has(hidden), "a visitor must not see {hidden:?}: {:?}", ui.labels());
    }
    ui.click("Dune");
    ui.wait_for_label("Start reading");
    ui.assert_no_load_error("the novel");
    ui.click("Novels");
    ui.wait_for_label("Dune");

    ui.click("Sign in");
    ui.wait_for_label("Username");
    ui.click("Continue without signing in");
    ui.wait_for_label("Dune");

    ui.click("Sign in");
    ui.wait_for_label("Username");
    sign_in(&mut ui, "not the password");
    // The form takes no second attempt until the first one is answered.
    ui.wait_for_text("Wrong username or password.");
    assert!(!ui.has("Home"), "a wrong password must not open the workspace");
    ui.press("secondary-a");
    ui.click("Password");
    ui.press("secondary-a");
    ui.type_text(PASSWORD);
    ui.click_role(gpui_kit::Role::Button, "Sign in");
    ui.wait_for_label("Home");
    ui.go("Novels");
    ui.wait_for_label("Dune");
    ui.wait_for_label("Create…");

    ui.click("Sign out");
    ui.wait_until_gone("Home");
    ui.wait_for_label("Dune");
    assert!(!ui.has("Create…"), "signing out must take the editing actions away");
}

#[gpui_kit::test]
async fn without_public_content_the_app_asks_to_sign_in(cx: &mut TestAppContext) {
    let server = Server::start();
    server.add_workflow("people", json!({}));
    server.add_page("inner", "Inner page", "private");
    server.enter();
    let mut ui = Ui::open(cx, 1300., server.backend()).await;
    ui.wait_for_label("Username");
    assert!(!ui.has("Continue without signing in"));
    assert!(!ui.has("Inner page"));
}

#[gpui_kit::test]
async fn a_visitor_reads_a_public_page_and_workflow_and_cannot_edit_them(cx: &mut TestAppContext) {
    let server = Server::start();
    server.add_workflow("people", json!({}));
    server.add_workflow("prices", json!({ "visibility": "public" }));
    server.add_page("team", "Our team", "public");
    server.add_page("inner", "Inner page", "private");
    server.enter();
    let mut ui = Ui::open(cx, 1300., server.backend()).await;

    ui.wait_for_label("Our team");
    ui.wait_for_label("Send");
    ui.assert_no_load_error("the public page");
    assert!(ui.disabled("Send"), "a button that runs a workflow needs a sign-in");
    for hidden in ["Inner page", "people", "Save", "Build", "JSON", "Add…"] {
        assert!(!ui.has(hidden), "a visitor must not see {hidden:?}: {:?}", ui.labels());
    }

    ui.click("prices");
    ui.wait_for_text("Lists people");
    let definition = ui.value_of("Workflow definition").unwrap_or_default();
    assert!(definition.contains("Ada"), "{definition}");
    assert!(!ui.has("Run"));
}

#[gpui_kit::test]
async fn a_narrow_window_keeps_the_public_menu_and_the_sign_in_button(cx: &mut TestAppContext) {
    let server = Server::start();
    server.add_novels();
    server.enter();
    let mut ui = Ui::open(cx, 390., server.backend()).await;
    ui.wait_for_label("Novels");
    ui.wait_for_label("Sign in");
}
