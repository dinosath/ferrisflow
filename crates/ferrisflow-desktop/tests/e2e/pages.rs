//! Making pages: in the builder for a page of its own, in the view editor for a content type's entries.

use crate::harness::Ui;
use ferrisflow_client::{Backend, WorkflowDraft, page_document::default_view};
use gpui_kit::{Role, TestAppContext};
use serde_json::json;

fn open_builder(ui: &mut Ui) {
    ui.go("Pages");
    ui.click("New page");
    ui.wait_for_label("Components");
}

/// Adds a component from the palette, then shows the layers again.
fn add(ui: &mut Ui, component: &str) {
    find(ui, component);
    ui.click_role(Role::Button, component);
    ui.click("Layers");
}

fn find(ui: &mut Ui, component: &str) {
    ui.click("Components");
    rewrite(ui, "Find a component", component);
}

/// Replaces what a field says.
fn rewrite(ui: &mut Ui, label: &str, text: &str) {
    ui.click(label);
    ui.press("secondary-a");
    ui.type_text(text);
}

/// Start a new page named `name` with one heading reading `heading`, and save it. The list
/// shows the saved page through its row actions, since a row's name is not a label.
fn create_page(ui: &mut Ui, name: &str, heading: &str) {
    open_builder(ui);
    rewrite(ui, "Title", name);
    add(ui, "Heading");
    rewrite(ui, "Text", heading);
    ui.click("Save");
    ui.wait_for_label(&format!("Edit {name}"));
}

#[gpui_kit::test]
async fn a_page_built_from_the_palette_is_saved_and_listed(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    create_page(&mut ui, "Team home", "Welcome");
    assert!(!ui.has("Components"), "saving a new page returns to the list");
    ui.click("Open Team home");
    ui.wait_for_text("Welcome");
}

#[gpui_kit::test]
async fn a_page_card_names_its_kind_and_its_content_type(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    create_page(&mut ui, "Team home", "Welcome");
    // A standalone page reads as a grid of "Page" content, not as the raw `core.page` id.
    ui.wait_for_text("Grid · Page");
    assert!(!ui.shows_text("Grid · core.page"), "the raw content type id should not be shown");
}

#[gpui_kit::test]
async fn a_page_needs_a_name_before_it_is_saved(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    open_builder(&mut ui);
    ui.click("Title");
    ui.press("secondary-a");
    ui.press("backspace");
    ui.click("Save");
    ui.settle();
    assert!(ui.has("Components"), "a blank name must keep the editor open");
}

#[gpui_kit::test]
async fn a_page_that_would_not_work_is_not_saved(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    open_builder(&mut ui);
    add(&mut ui, "Heading");
    rewrite(&mut ui, "Text", "{{ data.nothing }}");
    ui.click("Page settings");
    ui.click("Save");
    // The editor stays, on the component that has the problem.
    ui.wait_for_label("Remove component");
    assert_eq!(ui.value_of("Text").as_deref(), Some("{{ data.nothing }}"));
}

#[gpui_kit::test]
async fn a_saved_page_opens_for_editing_with_its_name(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    create_page(&mut ui, "Team home", "Welcome");
    ui.click("Edit Team home");
    ui.wait_for_label("Components");
    assert_eq!(ui.value_of("Title").as_deref(), Some("Team home"));
    ui.click("Save");
    ui.wait_for_label("Edit Team home");
    assert!(!ui.has("Components"), "saving a stored page returns to the list");
}

#[gpui_kit::test]
async fn a_heading_can_be_removed_and_brought_back(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    open_builder(&mut ui);
    add(&mut ui, "Heading");
    rewrite(&mut ui, "Text", "Welcome");
    ui.click("Remove component");
    ui.wait_until_gone("Welcome on the canvas");
    ui.click("Undo");
    ui.wait_for_label("Welcome on the canvas");
}

#[gpui_kit::test]
async fn a_stored_page_can_be_removed_from_the_list(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    create_page(&mut ui, "Spare page", "Spare");
    ui.click("Remove Spare page");
    ui.click("Remove");
    ui.wait_until_gone("Edit Spare page");
}

#[gpui_kit::test]
async fn an_element_moves_up_the_canvas_from_the_inspector(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    open_builder(&mut ui);
    add(&mut ui, "Heading");
    rewrite(&mut ui, "Text", "First");
    add(&mut ui, "Text");
    rewrite(&mut ui, "Text", "Second");
    // The paragraph is last, so it can move up but not down.
    assert!(ui.disabled("Move down") && !ui.disabled("Move up"));
    ui.click("Move up");
    assert!(ui.disabled("Move up") && !ui.disabled("Move down"));
    let (first, second) = (ui.center_of("First on the canvas"), ui.center_of("Second on the canvas"));
    assert!(second.1 < first.1, "the second one is drawn above the first now");
}

#[gpui_kit::test]
async fn preview_shows_the_page_without_the_panels(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    open_builder(&mut ui);
    add(&mut ui, "Heading");
    rewrite(&mut ui, "Text", "Welcome");
    ui.click("Preview");
    ui.wait_until_gone("Layers");
    assert!(!ui.has("Remove component") && !ui.has("Welcome on the canvas"));
    ui.wait_for_text("Welcome");
    ui.click("Build");
    ui.wait_for_label("Remove component");
}

#[gpui_kit::test]
async fn a_component_dragged_from_the_palette_lands_where_it_is_dropped(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    open_builder(&mut ui);
    add(&mut ui, "Group box");
    rewrite(&mut ui, "Title", "Summary");
    find(&mut ui, "Heading");
    ui.drag_label_onto("Heading", "Summary on the canvas");
    ui.click("Layers");
    rewrite(&mut ui, "Text", "Inside");
    let (group, heading) = (ui.center_of("Summary on the canvas"), ui.center_of("Inside on the canvas"));
    // It is in the box and not after it.
    ui.click_role(Role::TreeItem, "Summary");
    ui.click("Close Summary");
    assert!(!ui.has_role(Role::TreeItem, "Inside"), "closing the box's layer hides what is in it");
    assert!((group.0 - heading.0).abs() < 400. && (group.1 - heading.1).abs() < 100.);
}

#[gpui_kit::test]
async fn the_page_is_drawn_as_wide_as_the_chosen_size(cx: &mut TestAppContext) {
    let mut ui = Ui::start_with_width(cx, 1600.).await;
    open_builder(&mut ui);
    add(&mut ui, "Grid");
    add(&mut ui, "Stat card");
    add(&mut ui, "Stat card");
    // The starting grid has one column on a phone and more on a wide page.
    let rows = |ui: &mut Ui| {
        let tops = ui.with(|window, _| {
            use gpui_kit::test::TestQueryExt as _;
            window.find_all_by_label("Total on the canvas").iter().map(|e| f32::from(e.bounds().top())).collect::<Vec<_>>()
        });
        assert_eq!(tops.len(), 2);
        if tops[0] == tops[1] { 1 } else { 2 }
    };
    assert_eq!(rows(&mut ui), 1);
    ui.click("Compact width");
    assert_eq!(rows(&mut ui), 2);
    ui.click("Full width");
    assert_eq!(rows(&mut ui), 1);
}

#[gpui_kit::test]
async fn a_page_is_shown_as_rust_code_to_copy(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    open_builder(&mut ui);
    rewrite(&mut ui, "Title", "Team home");
    add(&mut ui, "Heading");
    rewrite(&mut ui, "Text", "Welcome");
    ui.click("Export Rust…");
    ui.wait_for_label("Exported Rust code");
    let code = ui.value_of("Exported Rust code").unwrap_or_default();
    assert!(code.contains("impl RenderOnce for TeamHome") && code.contains("\"Welcome\""), "{code}");
    ui.click("Copy code");
    let copied = ui.with(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied.as_deref(), Some(code.as_str()));
}

#[gpui_kit::test]
async fn a_narrow_window_shows_one_part_of_the_builder_at_a_time(cx: &mut TestAppContext) {
    let mut ui = Ui::start_with_width(cx, 820.).await;
    ui.go("Pages");
    ui.click("New page");
    ui.wait_for_label("Layers and components");
    ui.click("Layers and components");
    find(&mut ui, "Heading");
    ui.click_role(Role::Button, "Heading");
    ui.click_role(Role::Button, "Settings");
    rewrite(&mut ui, "Text", "Welcome");
    ui.click_role(Role::Button, "Page");
    ui.wait_for_label("Welcome on the canvas");
}

async fn install_library(backend: &dyn Backend) {
    let package = include_str!("../../../ferrisflow-server/tests/fixtures/library.plugin.json");
    backend.install_plugin(&serde_json::from_str(package).unwrap()).await.unwrap();
}

/// Opens a view of a content type that was stored before pages had data sources of their own.
async fn open_view_editor(ui: &mut Ui<'_>) {
    let backend = ui.backend();
    install_library(&*backend).await;
    let mut workflow = WorkflowDraft::blank("Shelf");
    workflow.active = true;
    workflow.definition_json = json!({
        "document": { "dsl": "1.0.0", "namespace": "tests", "name": "shelf", "version": "1.0.0",
            "metadata": { "exposedTo": ["view"] } },
        "do": [{ "answer": { "set": { "rows": [] } } }],
    })
    .to_string();
    backend.create_workflow(&workflow).await.unwrap();
    let mut view = default_view(&json!({ "uid": "library_book", "display_name": "Books" }));
    view["workflows"]["dataSource"]["workflow"] = json!({ "namespace": "tests", "name": "shelf" });
    backend.create_content_view("library_book", &view).await.unwrap();
    ui.go("Pages");
    ui.click("Edit Books page");
    ui.wait_for_label("Add…");
}

#[gpui_kit::test]
async fn a_stored_view_of_a_content_type_still_opens_in_its_editor(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    open_view_editor(&mut ui).await;
    ui.click("Show grid");
    ui.wait_for_label("Hide grid");
    ui.click("Hide grid");
    ui.wait_for_label("Show grid");
    // The grid is a build-time aid, so it is not offered in the preview.
    ui.click("Preview");
    ui.wait_until_gone("Show grid");
    ui.click("Build");
    ui.click("Save");
    ui.wait_for_label("Edit Books page");
}

#[gpui_kit::test]
async fn a_new_page_knows_workflows_and_no_content_types(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    install_library(&*ui.backend()).await;
    open_builder(&mut ui);
    assert!(!ui.has("Source"), "a page has no content type");
    ui.click_role(Role::Tab, "Data");
    ui.click("Add data source");
    ui.click("Kind");
    ui.wait_for_label("Fixed values");
    assert!(!ui.has("Content type"));
}

#[gpui_kit::test]
async fn a_list_in_a_view_takes_text_in_its_search_box(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    open_view_editor(&mut ui).await;
    ui.click("Add…");
    ui.click("List · Static items or workflow output");
    ui.wait_for_label("Items (JSON array)");
    ui.click("Items (JSON array)");
    ui.press("secondary-a");
    ui.type_text(r#"["Ada Lovelace","Grace Hopper"]"#);
    assert!(!ui.has("Search list"), "the search box is off until the list asks for it");
    ui.click("Show search");
    ui.wait_for_label("Search list");
    ui.click("Search list");
    ui.type_text("grace");
    assert_eq!(ui.value_of("Search list").as_deref(), Some("grace"));
}

#[gpui_kit::test]
async fn a_page_made_public_stays_public_when_it_is_opened_again(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    create_page(&mut ui, "Team home", "Welcome");
    for (before, after) in [(false, true), (true, false)] {
        ui.click("Edit Team home");
        ui.wait_for_label("Components");
        ui.click("JSON");
        ui.wait_for_label("Page document");
        let stored = ui.value_of("Page document").unwrap_or_default();
        assert_eq!(stored.contains("\"visibility\": \"public\""), before, "{stored}");
        ui.click("Build");
        ui.click("Public");
        ui.click("JSON");
        let edited = ui.value_of("Page document").unwrap_or_default();
        assert_eq!(edited.contains("\"visibility\": \"public\""), after, "{edited}");
        ui.click("Save");
        ui.wait_for_label("Edit Team home");
    }
}
