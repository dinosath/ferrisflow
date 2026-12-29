//! Someone who is not signed in, on a real server: what they can read, and that they cannot change it.

use crate::harness::Ui;
use ferrisflow_client::HttpBackend;
use ferrisflow_core::{
    Core, OpenOptions,
    models::workflow::WorkflowCreate,
    services::users::UserInput,
    workflow_role,
};
use testcontainers::{
    GenericImage, ImageExt,
    core::{ContainerPort, WaitFor},
    runners::AsyncRunner,
};
use gpui_kit::TestAppContext;
use serde_json::{Value, json};
use std::rc::Rc;
use tokio::runtime::Runtime;

pub const PASSWORD: &str = "editor-password-123";

/// The real server on a free port, with one account and an empty database.
pub struct Server {
    runtime: Runtime,
    core: Core,
    address: String,
}

impl Server {
    /// Lives until the test process ends, see [`Server::enter`].
    pub fn start() -> &'static Self {
        Self::on(Runtime::new().unwrap(), "sqlite::memory:".to_owned())
    }

    /// The same server on a PostgreSQL set up as `docker-compose.yml` sets it up. Needs Docker or
    /// Podman; the container lives as long as the server.
    pub fn start_on_postgres() -> &'static Self {
        let runtime = Runtime::new().unwrap();
        let script = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docker/postgres-init.sh");
        let (container, port) = runtime.block_on(async {
            let container = GenericImage::new("docker.io/library/postgres", "18.2")
                .with_exposed_port(ContainerPort::Tcp(5432))
                // The first start restarts the server once, after the init script.
                .with_wait_for(WaitFor::message_on_stdout("PostgreSQL init process complete"))
                .with_wait_for(WaitFor::message_on_stderr("database system is ready to accept connections"))
                .with_env_var("POSTGRES_PASSWORD", PASSWORD)
                .with_env_var("FERRISFLOW_DB_PASSWORD", PASSWORD)
                .with_env_var("FERRISFLOW_WORKFLOW_DB_PASSWORD", PASSWORD)
                .with_copy_to("/docker-entrypoint-initdb.d/ferrisflow.sh", script)
                .start()
                .await
                .expect("start PostgreSQL");
            let port = container.get_host_port_ipv4(5432).await.unwrap();
            (container, port)
        });
        std::mem::forget(container);
        let url = |user: &str| format!("postgres://{user}:{PASSWORD}@127.0.0.1:{port}/ferrisflow");
        // SAFETY: ignored tests run on their own (`--ignored`), and this is the only one of them
        // that reads or writes the environment.
        unsafe { std::env::set_var(workflow_role::ENV, url("ferrisflow_workflow")) };
        Self::on(runtime, url("ferrisflow"))
    }

    fn on(runtime: Runtime, database_url: String) -> &'static Self {
        let (core, address) = runtime.block_on(async {
            let options = OpenOptions { database_url, seed_admin: false };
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
    pub fn block_on<T>(&self, future: impl std::future::Future<Output = T>) -> T {
        self.runtime.block_on(future)
    }

    pub fn enter(&'static self) {
        std::mem::forget(self.runtime.enter());
    }

    pub fn backend(&self) -> Rc<HttpBackend> {
        Rc::new(HttpBackend::new(self.address.clone()))
    }

    /// The Library fixture with one book and one chapter.
    fn add_books(&self) {
        let package = serde_json::from_str(include_str!("../../../ferrisflow-server/tests/fixtures/library.plugin.json")).unwrap();
        self.runtime.block_on(async {
            self.core.plugins().install(package).await.unwrap();
            for (path, record) in [
                (
                    "/api/collections/library_book",
                    json!({ "title": "Dune", "source": "https://example.com/dune", "synopsis": "Spice." }),
                ),
                (
                    "/api/collections/library_chapter",
                    json!({
                        "book_source": "https://example.com/dune", "number": 1, "title": "Arrival",
                        "body": "<p>Sand.</p>",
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
async fn a_visitor_reads_a_book_and_gets_the_editing_actions_after_signing_in(cx: &mut TestAppContext) {
    let server = Server::start();
    server.add_books();
    server.enter();
    let mut ui = Ui::open(cx, 1300., server.backend()).await;

    ui.wait_for_label("Dune");
    for hidden in ["Create…", "Edit…", "Plugins", "Home", "Workflows"] {
        assert!(!ui.has(hidden), "a visitor must not see {hidden:?}: {:?}", ui.labels());
    }
    ui.click("Dune");
    ui.wait_for_label("Start reading");
    ui.assert_no_load_error("the book");
    ui.click("Books");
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
    ui.go("Books");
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
    server.add_books();
    server.enter();
    let mut ui = Ui::open(cx, 390., server.backend()).await;
    ui.wait_for_label("Books");
    ui.wait_for_label("Sign in");
}
