//! Content view writes follow the same rules for every front end.

use ferrisflow_core::{Core, CoreError, OpenOptions};
use serde_json::{Value, json};

async fn open() -> Core {
    // A counter, not a timestamp: parallel tests must never share a database file.
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let path = std::env::temp_dir().join(format!(
        "ferrisflow-core-views-{}-{}.db",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let _ = std::fs::remove_file(&path);
    let url = format!("sqlite://{}?mode=rwc", path.display());
    Core::open(OpenOptions { database_url: url, seed_admin: false }).await.expect("open core")
}

fn standalone_page(id: &str, name: &str) -> Value {
    json!({ "id": id, "source": "core.page", "type": "grid", "name": name, "options": { "showContent": false } })
}

#[tokio::test(flavor = "multi_thread")]
async fn standalone_pages_can_be_created_updated_and_removed() {
    let core = open().await;
    let views = core.content_views();

    let saved = views.create("core.page", standalone_page("home", "Home")).await.unwrap();
    assert_eq!(saved.id, "home");
    assert_eq!(views.list_for_type("core.page").await.unwrap().len(), 1);

    views.update("core.page", "home", standalone_page("home", "Start")).await.unwrap();
    assert_eq!(views.get("core.page", "home").await.unwrap()["name"], "Start");

    views.delete("core.page", "home").await.unwrap();
    assert!(matches!(views.get("core.page", "home").await, Err(CoreError::NotFound(_))));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_view_id_cannot_change_on_update() {
    let core = open().await;
    let views = core.content_views();
    views.create("core.page", standalone_page("home", "Home")).await.unwrap();

    let renamed = views.update("core.page", "home", standalone_page("other", "Home")).await;
    assert!(matches!(renamed, Err(CoreError::Invalid(message)) if message.contains("cannot be changed")));
}

#[tokio::test(flavor = "multi_thread")]
async fn standalone_pages_cannot_show_content() {
    let core = open().await;
    let bad = json!({ "id": "x", "source": "core.page", "type": "grid", "options": { "showContent": true } });
    let result = core.content_views().create("core.page", bad).await;
    assert!(matches!(result, Err(CoreError::Invalid(message)) if message.contains("standalone")));
}

#[tokio::test(flavor = "multi_thread")]
async fn data_views_need_a_known_content_type() {
    let core = open().await;
    let view = json!({ "id": "list", "source": "article", "type": "grid" });
    let result = core.content_views().create("article", view).await;
    assert!(matches!(result, Err(CoreError::NotFound(message)) if message.contains("content type")));
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_view_types_are_refused() {
    let core = open().await;
    let view = json!({ "id": "h", "source": "core.page", "type": "carousel", "options": { "showContent": false } });
    let result = core.content_views().create("core.page", view).await;
    assert!(matches!(result, Err(CoreError::Invalid(message)) if message.contains("unsupported view type")));
}

fn echo_workflow(name: &str, metadata: Value) -> ferrisflow_core::models::workflow::WorkflowCreate {
    let definition = json!({
        "document": { "dsl": "1.0.0", "namespace": "tests", "name": name, "version": "1.0.0", "metadata": metadata },
        "do": [{ "answer": { "set": { "got": "${ . }", "rows": [{ "name": "Ada" }] } } }],
    });
    ferrisflow_core::models::workflow::WorkflowCreate {
        active: true,
        definition_json: definition.to_string(),
        description: None,
        name: name.to_owned(),
        version: 1,
    }
}

fn typed_page(id: &str, workflow: &str, action: &str) -> Value {
    let mut page = standalone_page(id, id);
    page["schemaVersion"] = json!(2);
    page["params"] = json!([{ "name": "region" }]);
    page["state"] = json!({ "query": "" });
    page["data"] = json!([{
        "id": "people", "type": "workflow", "workflow": { "namespace": "tests", "name": workflow },
        "input": { "region": "{{ params.region }}", "query": "{{ state.query }}" },
    }]);
    page["root"] = json!({ "id": "root", "component": "v_flex", "children": [{
        "id": "go", "component": "Button", "props": { "label": "Go", "onClick": {
            "type": "workflow", "workflow": { "namespace": "tests", "name": action },
        } },
    }] });
    page
}

#[tokio::test(flavor = "multi_thread")]
async fn a_typed_page_loads_its_data_with_its_parameters() {
    use ferrisflow_core::services::page_data::PageAddress;
    let core = open().await;
    core.workflows().create(echo_workflow("people", json!({ "exposedTo": ["view"] }))).await.unwrap();
    core.workflows().create(echo_workflow("wipe", json!({}))).await.unwrap();
    let views = core.content_views();
    let id = views.create("core.page", typed_page("home", "people", "wipe")).await.unwrap().record_id;

    let context = json!({ "params": { "region": "north" }, "state": { "query": "a" }, "form": { "query": "no" } });
    let data = core.page_data().load(&PageAddress::Stored(id), "people", &context).await.unwrap();
    assert_eq!(data["output"]["got"], json!({ "region": "north", "query": "a" }), "{data}");
    assert!(core.workflows().executions().await.unwrap().is_empty(), "loading a page is not a run people made");
    let missing = core.page_data().load(&PageAddress::Stored(id), "go", &context).await;
    assert!(matches!(missing, Err(CoreError::NotFound(_))), "an action is not data");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_typed_page_needs_workflows_that_exist_and_are_open_to_pages() {
    let core = open().await;
    core.workflows().create(echo_workflow("people", json!({ "exposedTo": ["view"] }))).await.unwrap();
    core.workflows().create(echo_workflow("wipe", json!({}))).await.unwrap();
    let views = core.content_views();
    let refused = views.create("core.page", typed_page("a", "wipe", "wipe")).await.unwrap_err().to_string();
    assert!(refused.contains("not available to pages"), "{refused}");
    let refused = views.create("core.page", typed_page("a", "people", "gone")).await.unwrap_err().to_string();
    assert!(refused.contains("no active workflow “gone”"), "{refused}");
    let mut broken = typed_page("a", "people", "wipe");
    broken["root"]["children"][0]["props"]["colour"] = json!("#ff0000");
    assert!(matches!(views.create("core.page", broken).await, Err(CoreError::Invalid(_))));
}
