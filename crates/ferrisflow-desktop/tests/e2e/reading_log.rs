//! Plugins whose pages are typed documents, and older ones whose pages are views.

use crate::harness::Ui;
use ferrisflow_client::PageAddress;
use gpui_kit::{Role, TestAppContext};
use serde_json::{Value, json};

const EXAMPLE: &str = include_str!("../../../../examples/plugins/reading-log.json");

/// The app with a plugin installed, and one of its workflows run.
async fn open_with<'a>(cx: &'a mut TestAppContext, package: &str, workflow: Option<(&str, Option<Value>)>) -> Ui<'a> {
    cx.executor().allow_parking();
    let package = serde_json::from_str(package).unwrap();
    Ui::start_prepared(cx, 1300., async |backend| {
        backend.install_plugin(&package).await.unwrap();
        let Some((name, input)) = workflow else { return };
        let workflows = backend.workflow_summaries().await.unwrap();
        let id = workflows.iter().find(|workflow| workflow.name == name).unwrap().id;
        let run = backend.run_workflow(id, input).await.unwrap();
        assert!(run.success, "{:?}", run.error);
    })
    .await
}

/// The example plugin's dashboard, with its sample books.
async fn open_log<'a>(cx: &'a mut TestAppContext) -> Ui<'a> {
    let mut ui = open_with(cx, EXAMPLE, Some(("samples", None))).await;
    ui.click("Reading log");
    ui
}

#[gpui_kit::test]
async fn a_plugins_dashboard_shows_its_data_and_runs_its_workflows(cx: &mut TestAppContext) {
    let mut ui = open_log(cx).await;
    ui.wait_for_text("7 finished");
    ui.wait_for_text("Books finished");

    ui.click("Add book…");
    ui.wait_for_label("Notes");
    // The table's headings have the same names.
    ui.click_role(Role::TextInput, "Title");
    ui.type_text("Solaris");
    ui.click_role(Role::TextInput, "Author");
    ui.type_text("Stanisław Lem");
    ui.click_role(Role::Button, "Add book");
    // Its pages, rating and date were left empty, which is fine for a new book.
    ui.wait_for_text("of 10 in the log");
}

#[gpui_kit::test]
async fn emptying_a_number_and_a_date_clears_them(cx: &mut TestAppContext) {
    let mut ui = open_log(cx).await;
    ui.scroll_sheet(600.);
    ui.fill("Search Books", "dune");
    ui.click_role(Role::Link, "Dune");
    ui.wait_for_text("612");
    ui.wait_for_text("2026-08-14");
    ui.click("Edit");
    ui.wait_for_label("Save changes");
    ui.click("Pages");
    ui.press("secondary-a");
    ui.press("backspace");
    ui.click("Finished on");
    ui.press("backspace");
    ui.press("escape");
    ui.click("Save changes");
    ui.click("About");
    ui.wait_for_text("Not known");
    ui.wait_for_text("Not yet");
    ui.wait_for_text("5");

    let backend = ui.backend();
    let plugin = PageAddress::Plugin { uid: "example.reading-log".into(), page: "dashboard".into() };
    let books = backend.page_data(&plugin, "books", &json!({ "params": {}, "state": {} })).await.unwrap();
    let dune = books.as_array().unwrap().iter().find(|book| book["title"] == "Dune").unwrap();
    assert!(dune["pages"].is_null() && dune["finished_on"].is_null(), "{dune}");
    assert_eq!((&dune["rating"], &dune["author"]), (&json!(5), &json!("Frank Herbert")), "the rest is left alone");
}

#[gpui_kit::test]
async fn a_row_opens_a_page_about_it(cx: &mut TestAppContext) {
    let mut ui = open_log(cx).await;
    ui.scroll_sheet(600.);
    ui.fill("Search Books", "uly");
    ui.click_role(Role::Link, "Ulysses");
    ui.wait_for_text("by James Joyce");
    ui.wait_for_text("Not rated");
    ui.click("Mark as finished");
    ui.wait_until_gone("Mark as finished");
    ui.click("Edit");
    ui.wait_for_label("Save changes");
    assert_eq!(ui.value_of("Title").as_deref(), Some("Ulysses"), "the form starts from the book");
    ui.click("All books");
    ui.wait_for_text("8 finished");
}

#[gpui_kit::test]
async fn a_plugins_widget_is_in_the_palette_and_on_the_page(cx: &mut TestAppContext) {
    let mut ui = open_log(cx).await;
    ui.go("Pages");
    ui.click("New page");
    ui.click("Components");
    ui.click("Find a component");
    ui.type_text("goal");
    ui.click_role(Role::Button, "Goal");
    ui.wait_for_label("Percent done");
    ui.click("Title");
    ui.press("secondary-a");
    ui.type_text("Kilometres");
    ui.wait_for_text("Kilometres");
    ui.click("Preview");
    ui.wait_for_text("Kilometres");
    ui.click("Build");
    ui.click("Layers");
    ui.click("Page settings");
    ui.click("Title");
    ui.press("secondary-a");
    ui.type_text("Running");
    ui.click("Save");
    ui.click("Open Running");
    ui.wait_for_text("Kilometres");
}

/// The Novels plugin as it shipped before typed pages: a page that names a datatable view.
#[gpui_kit::test]
async fn a_plugin_from_before_typed_pages_still_works(cx: &mut TestAppContext) {
    let novels = include_str!("../fixtures/novels-1.0.0.plugin.json");
    let novel = json!({ "title": "Dune", "author": "Frank Herbert", "synopsis": "" });
    let mut ui = open_with(cx, novels, Some(("novels-create", Some(novel)))).await;
    ui.click("Novels");
    ui.wait_for_text("Frank Herbert");
}

/// A plugin page written in the first page format is converted when it opens.
#[gpui_kit::test]
async fn a_plugin_page_in_the_old_format_is_drawn(cx: &mut TestAppContext) {
    let page: Value = json!({
        "id": "hello", "name": "Hello", "source": "core.page", "type": "grid", "options": { "showContent": false },
        "components": [{ "id": "one", "component": "ferrisflow/heading", "inputs": { "text": "From long ago" } }],
    });
    let package = json!({
        "id": "acme.old", "name": "Old pages", "version": "1.0.0", "pages": [page],
        "menuItems": [{ "label": "Old page", "path": "/plugins/acme.old/pages/hello" }],
    });
    let mut ui = open_with(cx, &package.to_string(), None).await;
    ui.click("Old page");
    ui.wait_for_text("From long ago");
}
