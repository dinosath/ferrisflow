//! Public content through the real router: what a visitor can read, and that nothing else opens up.

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Method, Request, StatusCode, header},
};
use base64::Engine as _;
use ferrisflow_core::{
    Core, OpenOptions,
    models::workflow::WorkflowCreate,
    services::{ListQuery, public::Visibility, users::UserInput},
};
use serde_json::{Value, json};
use tower::ServiceExt as _;

const PASSWORD: &str = "editor-password-123";
const BOOKS: &str = "/api/collections/library_book";

async fn open() -> (Core, Router) {
    let core = Core::open(OpenOptions { database_url: "sqlite::memory:".to_owned(), seed_admin: false })
        .await
        .expect("open core");
    core.users()
        .create(UserInput {
            username: "editor".to_owned(),
            email: None,
            display_name: "Editor".to_owned(),
            password: Some(PASSWORD.to_owned()),
        })
        .await
        .expect("create the editor");
    let router = ferrisflow::build_router(core.clone());
    (core, router)
}

/// A server with the Library fixture, one book and one chapter.
async fn with_books() -> (Core, Router) {
    let (core, app) = open().await;
    let package = serde_json::from_str(include_str!("fixtures/library.plugin.json")).unwrap();
    core.plugins().install(package).await.expect("install the library");
    let book = json!({ "title": "Dune", "source": "https://example.com/dune" });
    assert_eq!(send(&app, Method::POST, BOOKS, Some(book), true).await.0, StatusCode::OK);
    let chapter = json!({
        "book_source": "https://example.com/dune", "number": 1, "title": "Arrival",
        "body": "<p>Sand.</p>",
    });
    let chapters = "/api/collections/library_chapter";
    assert_eq!(send(&app, Method::POST, chapters, Some(chapter), true).await.0, StatusCode::OK);
    (core, app)
}

async fn send(app: &Router, method: Method, path: &str, body: Option<Value>, signed_in: bool) -> (StatusCode, Value) {
    let mut request = Request::builder().method(method).uri(path).header(header::CONTENT_TYPE, "application/json");
    if signed_in {
        let encoded = base64::engine::general_purpose::STANDARD.encode(format!("editor:{PASSWORD}"));
        request = request.header(header::AUTHORIZATION, format!("Basic {encoded}"));
    }
    let body = body.map_or_else(Body::empty, |body| Body::from(body.to_string()));
    let response = app.clone().oneshot(request.body(body).unwrap()).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

async fn visit(app: &Router, path: &str) -> (StatusCode, Value) {
    send(app, Method::GET, path, None, false).await
}

async fn assert_denied(app: &Router, method: Method, path: &str, body: Option<Value>) {
    let (status, reply) = send(app, method.clone(), path, body, false).await;
    assert!(
        matches!(status, StatusCode::UNAUTHORIZED | StatusCode::SERVICE_UNAVAILABLE),
        "{method} {path} answered {status}: {reply}"
    );
}

fn workflow(name: &str, path: &str, metadata: Value) -> WorkflowCreate {
    let mut definition = json!({
        "document": { "dsl": "1.0.0", "namespace": "tests", "name": name, "version": "0.1.0", "metadata": metadata },
        "do": [{ "answer": { "set": { "rows": [{ "id": 1, "name": "Ada" }] } } }],
    });
    definition["document"]["metadata"]["rest_api"] = json!({ "enabled": true, "method": "GET", "path": path });
    WorkflowCreate {
        active: true,
        definition_json: definition.to_string(),
        description: None,
        name: name.to_owned(),
        version: 1,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn anyone_can_read_books_and_their_chapters() {
    let (core, app) = with_books().await;
    let recorded = core.workflows().executions().await.unwrap().len();

    let (status, books) = visit(&app, BOOKS).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(books["output"][0]["title"], "Dune");
    let id = books["output"][0]["id"].as_i64().unwrap();
    let (status, book) = visit(&app, &format!("{BOOKS}/{id}")).await;
    assert_eq!((status, &book["output"]["title"]), (StatusCode::OK, &json!("Dune")));
    let (_, chapters) = visit(&app, "/api/collections/library_chapter").await;
    assert_eq!(chapters["output"][0]["body"], "<p>Sand.</p>");

    // The reply holds the content and nothing about the run, which is not kept either.
    let keys: std::collections::BTreeSet<_> = books.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(keys, ["output", "success"].into());
    assert_eq!(core.workflows().executions().await.unwrap().len(), recorded);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_visitor_finds_the_library_pages_without_the_editing_actions() {
    let (_, app) = with_books().await;
    let (status, content) = visit(&app, "/api/public").await;
    assert_eq!(status, StatusCode::OK);
    let labels: Vec<_> = content["menu_items"].as_array().unwrap().iter().map(|item| &item["label"]).collect();
    assert_eq!(labels, ["Books"]);
    assert_eq!(content["workflows"], json!([]), "the plugin's workflows are not listed");

    let (status, plugin) = visit(&app, "/api/plugins/test.library").await;
    assert_eq!(status, StatusCode::OK);
    assert!(plugin["manifest"].get("workflows").is_none(), "definitions stay private");
    let config = &plugin["manifest"]["views"][0]["config"];
    assert!(config["columns"].is_array());
    for key in ["createAction", "rowActions"] {
        assert!(config.get(key).is_none(), "{key} must not reach visitors");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn changing_public_content_needs_a_sign_in() {
    let (core, app) = with_books().await;
    let id = core.workflows().list(&ListQuery::default()).await.unwrap().items[0].id;
    let (_, books) = visit(&app, BOOKS).await;
    let book = format!("{BOOKS}/{}", books["output"][0]["id"]);

    assert_denied(&app, Method::POST, BOOKS, Some(json!({ "title": "X", "source": "https://x" }))).await;
    assert_denied(&app, Method::PUT, &book, Some(json!({ "title": "X" }))).await;
    assert_denied(&app, Method::DELETE, &book, None).await;
    assert_denied(&app, Method::POST, "/api/books/import", Some(json!({}))).await;
    assert_denied(&app, Method::PUT, "/api/plugins/test.library/visibility", Some(json!({ "visibility": "public" }))).await;
    assert_denied(&app, Method::DELETE, "/api/plugins/test.library", None).await;
    for path in [
        "/api/plugins",
        "/api/plugins/ferrisflow.content-types",
        "/api/workflows",
        &format!("/api/workflows/{id}"),
        "/api/executions",
        "/api/content-views",
        "/api/content-type-registry",
        // The generic content routes reach every content type, so they stay closed.
        "/api/content/library_book",
        "/api/database/tables",
        "/api/database/tables/users/records",
        "/api/users",
        "/api/credentials",
        "/api/variables",
        "/api/ai/providers",
        "/api/no/such/route",
    ] {
        assert_denied(&app, Method::GET, path, None).await;
    }

    // Someone with write access still edits.
    let (status, saved) = send(&app, Method::PUT, &book, Some(json!({ "title": "Dune Messiah" })), true).await;
    assert_eq!((status, &saved["success"]), (StatusCode::OK, &json!(true)), "{saved}");
    assert_eq!(visit(&app, &book).await.1["output"]["title"], "Dune Messiah");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_plugin_made_private_stays_private_through_an_update() {
    let (core, app) = with_books().await;
    let path = "/api/plugins/test.library/visibility";
    let (status, plugin) = send(&app, Method::PUT, path, Some(json!({ "visibility": "private" })), true).await;
    assert_eq!((status, &plugin["visibility"]), (StatusCode::OK, &json!("private")));

    let package: Value = serde_json::from_str(include_str!("fixtures/library.plugin.json")).unwrap();
    core.plugins().update("test.library", package).await.unwrap();
    assert_denied(&app, Method::GET, BOOKS, None).await;
    assert_denied(&app, Method::GET, "/api/plugins/test.library", None).await;
    assert_eq!(visit(&app, "/api/public").await.1["menu_items"], json!([]));

    let (status, _) = send(&app, Method::PUT, path, Some(json!({ "visibility": "public" })), true).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(visit(&app, BOOKS).await.0, StatusCode::OK);

    core.plugins().set_enabled("test.library", false).await.unwrap();
    assert_denied(&app, Method::GET, BOOKS, None).await;

    let (status, _) = send(&app, Method::PUT, path, Some(json!({ "visibility": "everyone" })), true).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let builtin = "/api/plugins/ferrisflow.content-types/visibility";
    let (status, _) = send(&app, Method::PUT, builtin, Some(json!({ "visibility": "public" })), true).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_workflow_is_public_only_when_it_says_so() {
    let (core, app) = open().await;
    let open = core.workflows().create(workflow("open", "/api/open", json!({ "visibility": "public" }))).await.unwrap();
    let inner = core.workflows().create(workflow("inner", "/api/inner", json!({}))).await.unwrap();

    let (status, reply) = visit(&app, "/api/open").await;
    assert_eq!((status, &reply["output"]["rows"][0]["name"]), (StatusCode::OK, &json!("Ada")));
    assert_eq!(visit(&app, &format!("/api/workflows/{}", open.id)).await.1["name"], "open");
    assert_eq!(visit(&app, "/api/public").await.1["workflows"], json!([{ "id": open.id, "name": "open", "description": null }]));

    assert_denied(&app, Method::GET, "/api/inner", None).await;
    assert_denied(&app, Method::GET, &format!("/api/workflows/{}", inner.id), None).await;
    assert_denied(&app, Method::DELETE, &format!("/api/workflows/{}", open.id), None).await;
    // Its history may hold what it was before someone made it public.
    let revisions = format!("/api/workflows/{}/revisions", open.id);
    assert_denied(&app, Method::GET, &revisions, None).await;
    assert_denied(&app, Method::GET, &format!("{revisions}/1"), None).await;
    assert_denied(&app, Method::GET, "/api/workflows/deleted", None).await;
    assert_denied(&app, Method::POST, "/api/executions", Some(json!({ "workflow_id": open.id }))).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failing_public_workflow_does_not_say_why() {
    let (core, app) = open().await;
    let mut input = workflow("broken", "/api/broken", json!({ "visibility": "public" }));
    let mut definition: Value = serde_json::from_str(&input.definition_json).unwrap();
    definition["do"] = json!([{ "fail": { "set": "${ error(\"internal-host.example\") }" } }]);
    input.definition_json = definition.to_string();
    core.workflows().create(input).await.unwrap();

    let (status, reply) = visit(&app, "/api/broken").await;
    assert_eq!((status, &reply["success"]), (StatusCode::OK, &json!(false)));
    assert!(!reply.to_string().contains("internal-host"), "{reply}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_public_page_loads_its_rows_but_runs_no_actions() {
    let (core, app) = open().await;
    core.workflows().create(workflow("people", "/api/people", json!({ "exposedTo": ["view"] }))).await.unwrap();
    let reference = json!({ "workflow": { "namespace": "tests", "name": "people", "version": "*" } });
    let page = |id: &str, visibility: &str| {
        json!({
            "id": id, "source": "core.page", "type": "grid", "name": id, "visibility": visibility,
            "options": { "showContent": false },
            "components": [{ "id": "a", "component": "ferrisflow/list" }],
            "workflows": { "component-a": reference, "pageAction": reference },
        })
    };
    let views = core.content_views();
    let open = views.create("core.page", page("open", "public")).await.unwrap().record_id;
    let inner = views.create("core.page", page("inner", "private")).await.unwrap().record_id;
    assert!(views.create("core.page", page("typo", "publik")).await.is_err());

    let (_, content) = visit(&app, "/api/public").await;
    assert_eq!(content["pages"].as_array().unwrap().len(), 1);
    assert_eq!(content["pages"][0]["recordId"], open);
    assert_eq!(visit(&app, &format!("/api/content-views/{open}")).await.1["name"], "open");
    assert_denied(&app, Method::GET, &format!("/api/content-views/{inner}"), None).await;
    assert_denied(&app, Method::DELETE, &format!("/api/content-views/{open}"), None).await;

    let run = |page: &str, slot: &str| format!("/api/content-types/core.page/views/{page}/workflows/{slot}/execute");
    let (status, rows) = send(&app, Method::POST, &run("open", "component-a"), Some(json!({})), false).await;
    assert_eq!((status, &rows["result"]["rows"][0]["name"]), (StatusCode::OK, &json!("Ada")), "{rows}");
    assert!(rows.get("execution").is_none(), "the run itself stays private: {rows}");
    assert_denied(&app, Method::POST, &run("open", "pageAction"), Some(json!({}))).await;
    assert_denied(&app, Method::POST, &run("inner", "component-a"), Some(json!({}))).await;
    assert!(core.workflows().executions().await.unwrap().is_empty());
}

/// A page in the typed format with one data source and one button.
fn typed_page(id: &str, visibility: &str, workflow: &str) -> Value {
    let reference = json!({ "namespace": "tests", "name": workflow });
    json!({
        "schemaVersion": 2, "id": id, "source": "core.page", "type": "grid", "name": id, "visibility": visibility,
        "options": { "showContent": false },
        "data": [{ "id": "people", "type": "workflow", "workflow": reference }],
        "root": { "id": "root", "component": "v_flex", "children": [{
            "id": "go", "component": "Button",
            "props": { "label": "Go", "onClick": { "type": "workflow", "workflow": reference } },
        }] },
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn a_visitor_loads_the_data_of_a_public_typed_page_and_nothing_else() {
    let (core, app) = open().await;
    let view = json!({ "exposedTo": ["view"] });
    let closed = json!({ "exposedTo": ["view"], "visibility": "private" });
    core.workflows().create(workflow("people", "/api/people", view)).await.unwrap();
    core.workflows().create(workflow("staff", "/api/staff", closed)).await.unwrap();
    let views = core.content_views();
    let open = views.create("core.page", typed_page("open", "public", "people")).await.unwrap().record_id;
    let inner = views.create("core.page", typed_page("inner", "private", "people")).await.unwrap().record_id;
    let staff = views.create("core.page", typed_page("staff", "public", "staff")).await.unwrap().record_id;
    let data = |id: i32, source: &str| format!("/api/content-views/{id}/data/{source}?context=%7B%7D");

    let (status, reply) = visit(&app, &data(open, "people")).await;
    assert_eq!((status, &reply["output"]["rows"][0]["name"]), (StatusCode::OK, &json!("Ada")), "{reply}");
    assert_denied(&app, Method::GET, &data(open, "go"), None).await;
    assert_denied(&app, Method::GET, &data(inner, "people"), None).await;
    assert_denied(&app, Method::GET, &data(staff, "people"), None).await;
    assert_denied(&app, Method::POST, &data(open, "people"), Some(json!({}))).await;
    assert_denied(&app, Method::POST, "/api/executions", Some(json!({ "workflow_id": 1 }))).await;
    assert_denied(&app, Method::GET, "/api/workflows/summaries", None).await;

    let (status, reply) = send(&app, Method::GET, &data(staff, "people"), None, true).await;
    assert_eq!((status, &reply["success"]), (StatusCode::OK, &json!(true)), "{reply}");
    let (_, summaries) = send(&app, Method::GET, "/api/workflows/summaries", None, true).await;
    let people = summaries.as_array().unwrap().iter().find(|item| item["name"] == "people").unwrap();
    assert_eq!((&people["namespace"], &people["loads"]), (&json!("tests"), &json!(true)));
    assert!(people.get("definition_json").is_none(), "summaries stay light");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_plugin_page_loads_its_data_as_its_plugin_allows() {
    let (core, app) = open().await;
    let mut package: Value = serde_json::from_str(include_str!("fixtures/library.plugin.json")).unwrap();
    package["pages"].as_array_mut().unwrap().push(json!({
        "schemaVersion": 2, "id": "shelf", "name": "Shelf",
        "data": [{ "id": "books", "type": "workflow", "workflow": { "namespace": "ferrisflow_core", "name": "library_book-list" } }],
        "root": { "id": "root", "component": "v_flex" },
    }));
    core.plugins().install(package).await.expect("install the library");
    let book = json!({ "title": "Dune", "source": "https://example.com/dune" });
    assert_eq!(send(&app, Method::POST, BOOKS, Some(book), true).await.0, StatusCode::OK);

    let address = "/api/plugins/test.library/pages/shelf/data/books";
    let (status, reply) = visit(&app, address).await;
    assert_eq!((status, &reply["output"][0]["title"]), (StatusCode::OK, &json!("Dune")), "{reply}");
    core.plugins().set_visibility("test.library", Visibility::Private).await.unwrap();
    assert_denied(&app, Method::GET, address, None).await;
    let (status, reply) = send(&app, Method::GET, address, None, true).await;
    assert_eq!((status, &reply["output"][0]["title"]), (StatusCode::OK, &json!("Dune")), "{reply}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_workflow_goes_back_to_a_revision_and_is_recovered_over_the_api() {
    let (core, app) = open().await;
    let id = core.workflows().create(workflow("first", "/api/first", json!({}))).await.unwrap().id;
    let path = format!("/api/workflows/{id}");
    let (_, mut stored) = send(&app, Method::GET, &path, None, true).await;
    stored["name"] = json!("second");
    send(&app, Method::PUT, &path, Some(stored), true).await;

    let (status, revisions) = send(&app, Method::GET, &format!("{path}/revisions"), None, true).await;
    assert_eq!((status, revisions.as_array().unwrap().len()), (StatusCode::OK, 2));
    assert_eq!(revisions[0]["changed"], json!(["name"]));
    let (status, first) = send(&app, Method::GET, &format!("{path}/revisions/1"), None, true).await;
    assert_eq!((status, first["definition_json"].is_string()), (StatusCode::OK, true));
    let (status, restored) = send(&app, Method::POST, &format!("{path}/revisions/1/restore"), None, true).await;
    assert_eq!((status, &restored["name"]), (StatusCode::OK, &json!("first")));

    let recover = format!("/api/workflows/deleted/{id}/recover");
    assert_eq!(send(&app, Method::POST, &recover, None, true).await.0, StatusCode::CONFLICT);
    send(&app, Method::DELETE, &path, None, true).await;
    assert_denied(&app, Method::POST, &recover, None).await;
    let (_, deleted) = send(&app, Method::GET, "/api/workflows/deleted", None, true).await;
    assert_eq!(deleted[0]["id"], id);
    let (status, recovered) = send(&app, Method::POST, &recover, None, true).await;
    assert_eq!((status, &recovered["id"], &recovered["active"]), (StatusCode::OK, &json!(id), &json!(false)));

    send(&app, Method::DELETE, &path, None, true).await;
    let purge = format!("/api/workflows/deleted/{id}");
    assert_eq!(send(&app, Method::DELETE, &purge, None, true).await.0, StatusCode::NO_CONTENT);
    assert_eq!(send(&app, Method::POST, &recover, None, true).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn importing_and_exporting_a_table_needs_a_sign_in_and_stays_out_of_the_apps_own() {
    let (_core, app) = with_books().await;
    let records = "/api/database/tables/library_book/records";
    let rows = json!({ "rows": [{ "title": "Emma", "source": "https://example.com/emma" }] });
    // Neither works for a visitor, although the plugin itself is public.
    let (refused, _) = send(&app, Method::POST, records, Some(rows.clone()), false).await;
    assert_ne!(refused, StatusCode::OK);
    let (refused, _) = send(&app, Method::GET, &format!("{records}?all=true"), None, false).await;
    assert_ne!(refused, StatusCode::OK);

    let (status, done) = send(&app, Method::POST, records, Some(rows), true).await;
    assert_eq!((status, &done["added"]), (StatusCode::OK, &json!(1)), "{done}");
    let (status, all) = send(&app, Method::GET, &format!("{records}?all=true"), None, true).await;
    assert_eq!((status, all["rows"].as_array().unwrap().len()), (StatusCode::OK, 2), "{all}");

    // More than the default limit for a request body.
    let long = json!({ "rows": [{ "title": "x".repeat(3 * 1024 * 1024), "source": "https://example.com/long" }] });
    assert_eq!(send(&app, Method::POST, records, Some(long), true).await.0, StatusCode::OK);

    // One record at a time, by its key.
    assert_eq!(all["key"], "id");
    let first = format!("{records}?id={}", all["rows"][0]["id"]);
    let (refused, _) = send(&app, Method::DELETE, &first, None, false).await;
    assert!(!refused.is_success(), "{refused}");
    assert_eq!(send(&app, Method::DELETE, &first, None, true).await.0, StatusCode::NO_CONTENT);
    assert_eq!(send(&app, Method::DELETE, &first, None, true).await.0, StatusCode::NOT_FOUND);
    let (_, left) = send(&app, Method::GET, records, None, true).await;
    assert_eq!(left["rows"].as_array().unwrap().len(), 2, "the new one and the long one: {left}");
    assert_eq!(send(&app, Method::DELETE, records, None, true).await.0, StatusCode::BAD_REQUEST, "no id, no deletion");

    for table in ["users", "public.users", "app_settings", "workflows", "executions", "plugins", "content_types", "content_views"] {
        let path = format!("/api/database/tables/{table}/records");
        let (status, answer) = send(&app, Method::DELETE, &format!("{path}?id=1"), None, true).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{table}: {answer}");
        let (status, answer) = send(&app, Method::POST, &path, Some(json!({ "rows": [{ "id": 1 }] })), true).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{table}: {answer}");
    }
}
