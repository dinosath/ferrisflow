//! What every table of records can do: its columns, sorting, selection, and actions on one or several rows.

use crate::harness::Ui;
use ferrisflow_client::{Backend, VariableDraft, WorkflowDraft};
use gpui_kit::base::test_support::texts;
use gpui_kit::test::{TestEventExt as _, TestQueryExt as _};
use gpui_kit::{MouseButton, Role, TestAppContext};
use serde_json::json;
use std::rc::Rc;

/// The labels that start with `prefix`, without it, by where they are: along the lines of the page.
fn placed(ui: &mut Ui, prefix: &str) -> Vec<String> {
    ui.settle();
    ui.with(|window, _| {
        let mut found: Vec<_> = window
            .elements()
            .into_iter()
            .filter(|element| element.visible())
            .filter_map(|element| Some((element.label()?.strip_prefix(prefix)?.to_owned(), element.bounds().origin)))
            .collect();
        found.sort_by(|(_, a), (_, b)| (a.y, a.x).partial_cmp(&(b.y, b.x)).unwrap());
        found.into_iter().map(|(label, _)| label).collect()
    })
}

fn columns(ui: &mut Ui) -> Vec<String> {
    placed(ui, "Sort by ")
}

/// Whether a checkbox is ticked, or `None` when it stands for some of the rows.
fn ticked(ui: &mut Ui, label: &str) -> Option<bool> {
    ui.settle();
    ui.with(|window, _| {
        let found = window.find_all_by_label(label);
        let checkbox = found.iter().find(|element| element.visible()).unwrap_or_else(|| panic!("no “{label}”"));
        if checkbox.indeterminate() == Some(true) { None } else { Some(checkbox.checked() == Some(true)) }
    })
}

/// Answer yes to the question on screen. The selected rows' bar has a button of the same name, so this takes the
/// one beside “Cancel”.
fn confirm(ui: &mut Ui, answer: &str) {
    ui.wait_for_label("Cancel");
    let (_, line) = ui.center_of("Cancel");
    ui.with(|window, cx| {
        let found = window.find_all_by_label(answer).into_iter().map(|element| element.bounds().center());
        let at = found.min_by(|a, b| (f32::from(a.y) - line).abs().total_cmp(&(f32::from(b.y) - line).abs())).expect(answer);
        window.pointer_move(at, None, cx);
        window.pointer_down(at, MouseButton::Left, cx);
        window.pointer_up(at, MouseButton::Left, cx);
    });
    ui.settle();
}

fn variable(name: &str, value: &str) -> VariableDraft {
    VariableDraft { name: name.into(), value: Some(value.into()), ..VariableDraft::default() }
}

async fn variables<'a>(cx: &'a mut TestAppContext, names: &[(&str, &str)]) -> Ui<'a> {
    cx.executor().allow_parking();
    let mut ui = Ui::start_prepared(cx, 1300., async |backend| {
        for (name, value) in names {
            backend.create_variable(&variable(name, value)).await.unwrap();
        }
    })
    .await;
    open_variables(&mut ui);
    ui.wait_for_label(&format!("Edit {}", names[0].0));
    ui
}

fn open_variables(ui: &mut Ui) {
    ui.go("Settings");
    ui.click("Variables");
}

/// A content type whose table has records with these page counts, or none.
async fn books(backend: &Rc<dyn Backend>, books: &[(&str, Option<i64>)]) {
    let kind = json!({ "uid": "book", "display_name": "Book", "schema": { "fields": [
        { "name": "title", "label": "Title", "type": "text", "required": true },
        { "name": "pages", "label": "Pages", "type": "integer" },
    ] } });
    backend.api_call("POST", "/api/content-type-registry", Some(&kind)).await.unwrap();
    let rows: Vec<_> = books.iter().map(|(title, pages)| json!({ "title": title, "pages": pages })).collect();
    backend.import_table_records("book", &rows, false).await.unwrap();
}

async fn open_books<'a>(cx: &'a mut TestAppContext, width: f32) -> Ui<'a> {
    cx.executor().allow_parking();
    let mut ui = Ui::start_prepared(cx, width, async |backend| {
        books(&backend, &[("Dune", Some(412)), ("Emma", None), ("It", Some(1138)), ("Ulysses", Some(730))]).await;
    })
    .await;
    ui.go("Data");
    ui.wait_for_label("Board");
    ui.click_text("Book");
    ui.wait_for_label("Show record 1");
    ui
}

#[gpui_kit::test]
async fn columns_are_hidden_moved_and_remembered(cx: &mut TestAppContext) {
    let mut ui = variables(cx, &[("region", "eu")]).await;
    assert_eq!(columns(&mut ui), ["Name", "Value", "Type"], "the description waits until it is asked for");

    ui.click("Columns");
    ui.click("Show Value");
    ui.click("Show Description");
    ui.click("Move Type up");
    ui.click("Move Type up");
    assert_eq!(columns(&mut ui), ["Type", "Name", "Description"]);
    ui.press("escape");

    ui.go("Home");
    open_variables(&mut ui);
    ui.wait_until("the columns as they were left", |ui| columns(ui) == ["Type", "Name", "Description"]);

    ui.click("Columns");
    ui.click("Show Type");
    ui.click("Show Description");
    assert!(ui.disabled("Show Name"), "one column has to stay");
    ui.click("Show Name");
    assert_eq!(columns(&mut ui), ["Name"]);
    ui.click("Reset");
    assert_eq!(columns(&mut ui), ["Name", "Value", "Type"]);
}

#[gpui_kit::test]
async fn numbers_sort_as_numbers_and_missing_ones_come_last(cx: &mut TestAppContext) {
    let mut ui = open_books(cx, 1300.).await;
    let stored = ["record 1", "record 2", "record 3", "record 4"];
    assert_eq!(placed(&mut ui, "Select "), [&["all rows"][..], &stored].concat());

    let order = |ui: &mut Ui| placed(ui, "Show record ").join(" ");
    ui.click("Sort by pages");
    assert_eq!(order(&mut ui), "3 4 1 2", "1138, 730, 412, none");
    ui.click("Sort by pages");
    assert_eq!(order(&mut ui), "1 4 3 2", "412, 730, 1138, none");
    ui.click("Sort by pages");
    assert_eq!(order(&mut ui), "1 2 3 4", "the third click lets go of the order");
}

#[gpui_kit::test]
async fn the_server_sorts_the_workflows_of_every_page(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let mut ui = Ui::start_prepared(cx, 1300., async |backend| {
        for number in 10..40 {
            backend.create_workflow(&WorkflowDraft::blank(format!("Task {number}"))).await.unwrap();
        }
    })
    .await;
    ui.go("Workflows");
    ui.fill("Search workflows", "Task");
    ui.wait_until("the newest first", |ui| placed(ui, "Run Task ").first().is_some_and(|first| first == "39"));
    ui.click("Sort by Name");
    ui.click("Sort by Name");
    ui.wait_until("the first by name", |ui| placed(ui, "Run Task ").first().is_some_and(|first| first == "10"));

    // The selection outlives the page and the search it was made on.
    ui.click("Select Task 10");
    ui.fill("Search workflows", " 39");
    ui.wait_until("the search", |ui| placed(ui, "Run Task ") == ["39"]);
    assert!(ui.shows_text("1 selected"));
    assert!(ui.shows_text("1 is not on this page or hidden by the search. Actions affect all 1."));
}

#[gpui_kit::test]
async fn rows_are_selected_without_opening_them_and_stay_selected(cx: &mut TestAppContext) {
    let mut ui = open_books(cx, 1300.).await;
    ui.click("Select record 1");
    assert!(!ui.has("Close record"), "a checkbox does not open the row");
    assert!(ui.shows_text("1 selected"));
    assert_eq!(ticked(&mut ui, "Select all rows"), None, "some of the rows are selected");

    ui.click("Sort by pages");
    ui.click("Sort by pages");
    assert_eq!(ticked(&mut ui, "Select record 1"), Some(true));
    assert_eq!(ticked(&mut ui, "Select record 3"), Some(false));

    ui.fill("Search records", "ulysses");
    ui.wait_until_gone("Show record 1");
    assert!(ui.shows_text("1 is hidden by the search or filters. Actions affect all 1."));
    ui.click("Select all rows");
    ui.wait_for_text("2 selected");
    ui.press("escape");
    ui.wait_until("nothing selected", |ui| !ui.shows_text("2 selected"));

    ui.click_field("Search records");
    ui.press("secondary-a");
    ui.press("backspace");
    ui.wait_for_label("Show record 1");
    ui.click("Select all rows");
    ui.wait_for_text("4 selected");
    assert_eq!(ticked(&mut ui, "Select all rows"), Some(true));
    ui.click("Clear selection");
    assert_eq!(ticked(&mut ui, "Select record 1"), Some(false));
}

#[gpui_kit::test]
async fn several_variables_are_deleted_after_a_question(cx: &mut TestAppContext) {
    let mut ui = variables(cx, &[("one", "1"), ("two", "2"), ("three", "3")]).await;
    ui.click("Select one");
    ui.click("Select three");
    ui.click("Delete");
    ui.wait_for_label("Delete 2 variables?");
    ui.click_role(Role::Button, "Cancel");
    ui.wait_until_gone("Delete 2 variables?");
    assert!(ui.has("Edit one") && ui.shows_text("2 selected"), "cancelling changes nothing");

    ui.click("Delete");
    ui.wait_for_label("Delete 2 variables?");
    confirm(&mut ui, "Delete");
    ui.wait_until_gone("Edit one");
    ui.wait_until_gone("Edit three");
    assert!(ui.has("Edit two") && !ui.shows_text("2 selected"));
    let left = ui.backend().variables().await.unwrap();
    assert_eq!(left.iter().map(|variable| variable.name.as_str()).collect::<Vec<_>>(), ["two"]);
}

#[gpui_kit::test]
async fn workflows_deleted_together_can_be_recovered(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    for name in ["Alpha", "Beta"] {
        crate::workflows::create(&mut ui, name);
    }
    ui.go("Workflows");
    ui.click("Select Alpha");
    ui.click("Select Beta");
    ui.click("Delete");
    ui.wait_for_text("You can recover it later from Deleted workflows.");
    confirm(&mut ui, "Delete");
    ui.wait_until_gone("Actions for Alpha");
    ui.click("Deleted workflows");
    ui.wait_for_label("Delete Alpha permanently…");
    ui.wait_for_label("Delete Beta permanently…");
}

#[gpui_kit::test]
async fn records_are_deleted_and_exported_but_not_the_apps_own(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let mut ui = open_books(cx, 1300.).await;
    ui.row_menu("record 2", "Delete…");
    ui.wait_for_label("Delete “record 2”?");
    confirm(&mut ui, "Delete");
    ui.wait_until_gone("Show record 2");

    ui.click("Select record 1");
    ui.click("Select record 4");
    let file = dir.path().join("some.csv");
    ui.click("Export as CSV…");
    ui.wait_until("the save dialog", |ui| ui.cx.did_prompt_for_new_path());
    ui.cx.simulate_new_path_selection(|_| Some(file.clone()));
    ui.wait_until("the file", |_| file.exists());
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("Dune") && text.contains("Ulysses") && !text.contains("It,"), "{text}");

    // The workflows have a screen of their own, which keeps their history when they are deleted.
    ui.go("Home");
    ui.go("Data");
    ui.wait_for_label("Board");
    ui.wait_for_label("Show record 1");
    assert!(!ui.has("Select all rows") && !ui.has("Actions for record 1"), "{:?}", ui.labels());
}

/// Two workflows of a view that can run several at once. The second one fails.
const RUNNERS: &str = r#"{"plugin":{"id":"acme.run","name":"Runners","version":"1.0.0"},"menuItems":[{"label":"Runners","path":"/plugins/acme.run/views/wf"}],"views":[{"id":"wf","name":"Runners","type":"workflow-list","config":{"workflowNames":["works","breaks"],"listView":{"settings":{"enableBulkActions":true}}}}]}"#;

#[gpui_kit::test]
async fn what_fails_in_a_bulk_action_stays_selected(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let mut ui = Ui::start_prepared(cx, 1300., async |backend| {
        for (name, task) in [
            ("works", json!({ "set": { "done": true } })),
            ("breaks", json!({ "raise": { "error": { "type": "https://example.com/broken", "status": 500, "title": "Broken" } } })),
        ] {
            let mut draft = WorkflowDraft::blank(name);
            draft.active = true;
            draft.definition_json = json!({
                "document": { "dsl": "1.0.0", "namespace": "tests", "name": name, "version": "1.0.0" },
                "do": [{ "step": task }],
            })
            .to_string();
            backend.create_workflow(&draft).await.unwrap();
        }
        backend.install_plugin(&serde_json::from_str(RUNNERS).unwrap()).await.unwrap();
    })
    .await;
    ui.go("Pages");
    ui.click("Runners");
    ui.click("Select works");
    ui.click("Select breaks");
    ui.click("Run");
    ui.wait_for_label("Run 2 workflows?");
    confirm(&mut ui, "Run");
    ui.wait_for_text("1 selected");
    assert_eq!(ticked(&mut ui, "Select breaks"), Some(true));
    assert_eq!(ticked(&mut ui, "Select works"), Some(false));
    assert_eq!(ui.backend().executions().await.unwrap().len(), 2);
}

/// A plugin table whose bulk action hands every selected row to one run.
const SHELF: &str = r#"{"plugin":{"id":"acme.shelf","name":"Shelf","version":"1.0.0"},"menuItems":[{"label":"Shelf","path":"/plugins/acme.shelf/views/shelf"}],"views":[{"id":"shelf","name":"Shelf","type":"datatable","dataSource":{"api":{"path":"/api/collections/book"}},"config":{"workflowNames":["pack"],"columns":[{"label":"Title","mapping":"title"},{"label":"Pages","mapping":"pages"}],"bulkActions":[{"label":"Pack","workflow":"pack","inputMapping":{"name":"title"}}]}}]}"#;

#[gpui_kit::test]
async fn a_plugins_bulk_action_gets_the_rows_as_one_input(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let mut ui = Ui::start_prepared(cx, 1300., async |backend| {
        books(&backend, &[("Dune", Some(412)), ("Emma", None)]).await;
        let mut draft = WorkflowDraft::blank("pack");
        draft.active = true;
        draft.definition_json = json!({
            "document": { "dsl": "1.0.0", "namespace": "tests", "name": "pack", "version": "1.0.0",
                "metadata": { "ferrisflow": { "plugin": "acme.shelf" } } },
            "do": [{ "step": { "set": { "packed": true } } }],
        })
        .to_string();
        backend.create_workflow(&draft).await.unwrap();
        backend.install_plugin(&serde_json::from_str(SHELF).unwrap()).await.unwrap();
    })
    .await;
    ui.go("Pages");
    ui.click("Shelf");
    ui.click("Select all rows");
    ui.click("Pack…");
    ui.wait_for_label("Workflow input");
    let input: serde_json::Value = serde_json::from_str(&ui.value_of("Workflow input").unwrap()).unwrap();
    assert_eq!(input, json!({ "rows": [{ "name": "Dune" }, { "name": "Emma" }] }));
    ui.click_role(Role::Button, "Run");
    ui.wait_for_text("Run succeeded");
}

#[gpui_kit::test]
async fn failed_runs_are_acknowledged_together(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let mut ui = Ui::start_prepared(cx, 1300., async |backend| {
        for (name, task) in [
            ("Works", json!({ "set": { "done": true } })),
            ("Breaks", json!({ "raise": { "error": { "type": "https://example.com/broken", "status": 500, "title": "Broken" } } })),
        ] {
            let mut draft = WorkflowDraft::blank(name);
            draft.definition_json = json!({
                "document": { "dsl": "1.0.0", "namespace": "tests", "name": name.to_lowercase(), "version": "1.0.0" },
                "do": [{ "step": task }],
            })
            .to_string();
            let workflow = backend.create_workflow(&draft).await.unwrap();
            for _ in 0..2 {
                backend.run_workflow(workflow.id, None).await.unwrap();
            }
        }
    })
    .await;
    ui.go("Runs");
    ui.click("Select all rows");
    ui.click("Acknowledge 2 of 4");
    ui.wait_until_gone("Acknowledge 2 of 4");
    ui.click("Select all rows");
    assert!(ui.disabled("Acknowledge"), "nothing is left to acknowledge");
    let runs = ui.backend().executions().await.unwrap();
    assert!(runs.iter().all(|run| run.acknowledged_at.is_some() == (run.status == "failed")), "{runs:?}");
}

#[gpui_kit::test]
async fn users_are_deleted_one_at_a_time(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    ui.go("Settings");
    ui.click("Account");
    ui.click("New user…");
    ui.fill("Username", "ada");
    ui.fill("Display name", "Ada Lovelace");
    ui.click("Create user");
    ui.wait_for_label("Actions for ada");
    assert!(!ui.has("Select ada") && !ui.has("Select all rows"));
    ui.row_menu("ada", "Delete…");
    ui.wait_for_label("Delete “ada”?");
    ui.click_role(Role::Button, "Cancel");
    ui.settle();
    assert!(ui.has("Actions for ada"));
}

#[gpui_kit::test]
async fn a_narrow_window_shows_the_record_below_its_table(cx: &mut TestAppContext) {
    let mut ui = open_books(cx, 900.).await;
    ui.click("Show record 1");
    ui.wait_for_label("Close record");
    let (_, table) = ui.center_of("Show record 1");
    let (_, record) = ui.center_of("Close record");
    assert!(record > table, "the record is below the table");
    assert!(texts_shown(&mut ui, "title: Dune"));
    ui.click("Close record");
    ui.wait_until_gone("Close record");
}

fn texts_shown(ui: &mut Ui, text: &str) -> bool {
    ui.settle();
    ui.with(|window, _| texts(window).iter().any(|shown| shown.text() == text))
}

#[gpui_kit::test]
async fn the_line_above_a_table_counts_what_the_search_leaves(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let mut ui = Ui::start_prepared(cx, 1300., async |backend| {
        for name in ["Alpha", "Beta"] {
            let id = backend.create_workflow(&WorkflowDraft::blank(name)).await.unwrap().id;
            backend.run_workflow(id, None).await.unwrap();
        }
    })
    .await;
    ui.go("Workflows");
    ui.fill("Search workflows", "alpha");
    ui.wait_for_text("1 workflow");
    ui.go("Runs");
    ui.wait_for_text("2 runs");
    ui.fill("Search runs", "alpha");
    ui.wait_for_text("1 of 2 runs");
}
