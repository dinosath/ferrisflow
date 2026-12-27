use crate::harness::Ui;
use gpui_kit::TestAppContext;

/// Start a new page named `name` with one heading reading `heading`, and save it. The list
/// shows the saved page through its row actions, since a row's name is not a label.
fn create_page(ui: &mut Ui, name: &str, heading: &str) {
    ui.go("Pages");
    ui.click("New page");
    ui.wait_for_label("Add…");
    ui.click("Title");
    ui.press("secondary-a");
    ui.type_text(name);
    ui.click("Add…");
    ui.click("Heading · Title text");
    ui.click("Text");
    ui.press("secondary-a");
    ui.type_text(heading);
    ui.click("Save");
    ui.wait_for_label(&format!("Edit {name}"));
}

#[gpui_kit::test]
async fn a_page_built_from_the_add_menu_is_saved_and_listed(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    create_page(&mut ui, "Team home", "Welcome");
    assert!(!ui.has("Add…"), "saving a new page returns to the list");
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
    ui.go("Pages");
    ui.click("New page");
    ui.wait_for_label("Add…");
    ui.click("Title");
    ui.press("secondary-a");
    ui.press("backspace");
    ui.click("Save");
    ui.settle();
    assert!(ui.has("Add…"), "a blank name must keep the editor open");
    assert!(!ui.has("New page"), "nothing should be saved without a name");
}

#[gpui_kit::test]
async fn a_saved_page_opens_for_editing_with_its_name(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    create_page(&mut ui, "Team home", "Welcome");
    ui.click("Edit Team home");
    ui.wait_for_label("Add…");
    assert_eq!(ui.value_of("Title").as_deref(), Some("Team home"));
    ui.click("Save");
    ui.wait_for_label("Edit Team home");
    assert!(!ui.has("Add…"), "saving a stored page returns to the list");
}

#[gpui_kit::test]
async fn a_heading_can_be_removed_from_the_canvas(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    ui.go("Pages");
    ui.click("New page");
    ui.wait_for_label("Add…");
    ui.click("Add…");
    ui.click("Heading · Title text");
    ui.wait_for_label("Remove component");
    ui.click("Remove component");
    ui.wait_until_gone("Remove component");
    assert!(ui.has("Add…"), "the editor stays open after removing an element");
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
    ui.go("Pages");
    ui.click("New page");
    ui.wait_for_label("Add…");
    ui.click("Add…");
    ui.click("Heading · Title text");
    ui.click("Add…");
    ui.click("Text · Paragraph");
    // The paragraph is last, so it can move up but not down.
    ui.wait_for_label("Move up");
    assert!(!ui.has("Move down"), "the last element has nothing below it");
    ui.click("Move up");
    // Now it is first, so the only move left is down.
    ui.wait_until_gone("Move up");
    assert!(ui.has("Move down"), "the first element can move down");
}

#[gpui_kit::test]
async fn preview_shows_the_page_without_the_inspector(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    ui.go("Pages");
    ui.click("New page");
    ui.wait_for_label("Add…");
    ui.click("Add…");
    ui.click("Heading · Title text");
    ui.wait_for_label("Remove component");
    ui.click("Preview");
    ui.wait_until_gone("Remove component");
    ui.click("Build");
    ui.wait_for_label("Remove component");
}

#[gpui_kit::test]
async fn an_element_dragged_onto_another_takes_its_place(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    ui.go("Pages");
    ui.click("New page");
    ui.wait_for_label("Add…");
    ui.click("Add…");
    ui.click("Heading · Title text");
    ui.click("Add…");
    ui.click("Text · Paragraph");
    ui.wait_for_label("Drag Text");
    // The paragraph starts last, so it can move up but not down.
    ui.wait_for_label("Move up");
    ui.drag_label_onto("Drag Text", "Drag Heading");
    // Dropped onto the heading, the paragraph now comes first and stays selected.
    ui.wait_until_gone("Move up");
    assert!(ui.has("Move down"), "the dragged paragraph should now sit first on the canvas");
}

#[gpui_kit::test]
async fn the_grid_outline_can_be_shown_and_hidden_while_building(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    ui.go("Pages");
    ui.click("New page");
    ui.wait_for_label("Add…");
    ui.click("Show grid");
    ui.wait_for_label("Hide grid");
    ui.click("Hide grid");
    ui.wait_for_label("Show grid");
    // The grid is a build-time aid, so it is not offered in the preview.
    ui.click("Preview");
    ui.wait_until_gone("Show grid");
}

#[gpui_kit::test]
async fn a_list_with_search_takes_text_in_its_search_box(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    ui.go("Pages");
    ui.click("New page");
    ui.wait_for_label("Add…");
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
        ui.wait_for_label("Add…");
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
