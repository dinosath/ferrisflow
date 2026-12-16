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
