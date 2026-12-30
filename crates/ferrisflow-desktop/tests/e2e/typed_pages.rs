//! A typed page opened to use it: its data comes from workflows, its form and buttons run them.

use crate::harness::Ui;
use ferrisflow_client::{Backend, WorkflowDraft};
use gpui_kit::TestAppContext;
use serde_json::{Value, json};

fn crud(name: &str) -> Value {
    json!({ "namespace": "ferrisflow_core", "name": format!("library_book-{name}") })
}

/// A page that lists books, adds one from a sheet, and removes them from their row.
fn books_page() -> Value {
    json!({
        "schemaVersion": 2, "id": "shelf", "name": "Shelf", "source": "core.page", "type": "grid",
        "options": { "showContent": false },
        "data": [{ "id": "books", "type": "collection", "collection": "library_book" }],
        "root": { "id": "root", "component": "v_flex", "style": { "gap": 4 }, "children": [
            { "id": "count", "component": "heading", "props": { "text": "{{ data.books | count }} books" } },
            { "id": "table", "component": "DataTable", "props": {
                "rows": "{{ data.books }}",
                "columns": [{ "field": "title", "label": "Title" }, { "field": "author", "label": "Author" }],
                "empty": "No books yet",
                "toolbar": [{ "label": "Add book…", "onClick": { "type": "open", "overlay": "add" } }],
                "rowActions": [{ "label": "Delete", "onClick": {
                    "type": "workflow", "workflow": crud("delete"), "input": { "id": "{{ item.id }}" },
                    "then": [{ "type": "refresh", "sources": ["books"] }],
                } }],
            } },
        ] },
        "overlays": [{ "id": "add", "kind": "sheet", "title": "Add book", "root": {
            "id": "add-root", "component": "v_flex", "children": [{
                "id": "form", "component": "Form",
                "props": { "submit": "Save book", "onSubmit": {
                    "type": "workflow", "workflow": crud("create"),
                    "input": { "title": "{{ form.title }}", "author": "{{ form.author }}", "source": "shelf" },
                    "then": [{ "type": "refresh", "sources": ["books"] }, { "type": "close" }],
                } },
                "children": [
                    { "id": "title", "component": "Input", "props": { "name": "title", "label": "Book title", "required": true } },
                    { "id": "author", "component": "Input", "props": { "name": "author", "label": "Written by" } },
                ],
            }],
        } }],
    })
}

async fn install_library(backend: &dyn Backend) {
    let package = include_str!("../../../ferrisflow-server/tests/fixtures/library.plugin.json");
    backend.install_plugin(&serde_json::from_str(package).unwrap()).await.unwrap();
}

#[gpui_kit::test]
async fn a_form_runs_its_workflow_and_the_table_shows_the_result(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    let backend = ui.backend();
    install_library(&*backend).await;
    backend.create_content_view("core.page", &books_page()).await.unwrap();

    ui.go("Pages");
    ui.click("Open Shelf");
    ui.wait_for_text("No books yet");
    ui.wait_for_text("0 books");

    ui.click("Add book…");
    ui.click("Save book");
    ui.settle();
    assert!(ui.has("Save book"), "a required field keeps the form open");
    ui.fill("Book title", "Dune");
    ui.fill("Written by", "Frank Herbert");
    ui.click("Save book");
    ui.wait_until_gone("Save book");
    ui.wait_for_text("Frank Herbert");
    ui.wait_for_text("1 books");
    let runs = backend.executions().await.unwrap();
    assert_eq!(runs.len(), 1, "only the form is a run: {runs:?}");

    ui.click("Delete");
    ui.wait_for_text("No books yet");
}

#[gpui_kit::test]
async fn a_page_whose_data_fails_says_so_and_can_try_again(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    let backend = ui.backend();
    let mut draft = WorkflowDraft::blank("People");
    draft.active = true;
    draft.definition_json = json!({
        "document": { "dsl": "1.0.0", "namespace": "tests", "name": "people", "version": "1.0.0",
            "metadata": { "exposedTo": ["view"] } },
        "do": [{ "answer": { "set": { "rows": [{ "name": "Ada" }] } } }],
    })
    .to_string();
    let workflow = backend.create_workflow(&draft).await.unwrap();
    let mut page = books_page();
    page["data"] = json!([{ "id": "books", "type": "workflow", "select": "rows",
        "workflow": { "namespace": "tests", "name": "people" } }]);
    page["root"]["children"][1]["props"] =
        json!({ "rows": "{{ data.books }}", "columns": [{ "field": "name", "label": "Name" }] });
    page["overlays"] = json!([]);
    backend.create_content_view("core.page", &page).await.unwrap();
    draft.active = false;
    backend.update_workflow(workflow.id, &draft).await.unwrap();

    ui.go("Pages");
    ui.click("Open Shelf");
    ui.wait_for_label("Try again");
    draft.active = true;
    backend.update_workflow(workflow.id, &draft).await.unwrap();
    ui.click("Try again");
    ui.wait_for_text("Ada");
}
