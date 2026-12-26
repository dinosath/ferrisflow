use crate::harness::Ui;
use gpui_kit::TestAppContext;

/// Create a workflow named `name` from the list and land in its editor.
pub(crate) fn create(ui: &mut Ui, name: &str) {
    ui.go("Workflows");
    ui.click("New workflow…");
    ui.fill("Workflow name", name);
    ui.click("Create");
    ui.wait_for_label("More");
}

#[gpui_kit::test]
async fn a_workflow_needs_a_name(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    ui.go("Workflows");
    ui.click("New workflow…");
    ui.click("Create");
    assert!(ui.has("Workflow name"), "a blank name must keep the dialog open");
    assert!(!ui.has("More"), "no editor should open without a name");
}

#[gpui_kit::test]
async fn a_created_workflow_opens_in_the_editor_and_can_be_renamed_in_its_title(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    create(&mut ui, "Daily report");
    ui.wait_for_label("Daily report");

    ui.click("Daily report");
    ui.wait_for_label("Workflow name");
    ui.press("secondary-a");
    ui.type_text("Morning digest");
    ui.press("enter");
    ui.wait_for_label("Morning digest");
    assert!(!ui.has("Workflow name"), "the rename field should turn back into the title");
}

#[gpui_kit::test]
async fn a_blank_rename_brings_the_saved_name_back(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    create(&mut ui, "Daily report");
    ui.click("Daily report");
    ui.wait_for_label("Workflow name");
    ui.press("secondary-a");
    ui.press("backspace");
    ui.press("enter");
    ui.wait_for_label("Daily report");
}

#[gpui_kit::test]
async fn a_created_workflow_appears_in_the_list(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    create(&mut ui, "Nightly sync");
    ui.click("Workflows");
    ui.wait_for_label("More actions for Nightly sync");
}

#[gpui_kit::test]
async fn workflows_are_grouped_under_a_header_that_folds_them(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    create(&mut ui, "Nightly sync");
    ui.click("Workflows");
    ui.wait_for_label("Made in this workspace · 1 workflow");
    ui.click("Made in this workspace · 1 workflow");
    ui.wait_until_gone("More actions for Nightly sync");
    ui.click("Made in this workspace · 1 workflow");
    ui.wait_for_label("More actions for Nightly sync");
}

const IMPORTED: &str = r#"{"document":{"dsl":"1.0.0","namespace":"default","name":"imported-flow","version":"2.0.0"},"do":[{"start":{"set":{"message":"hi"}}}]}"#;

#[gpui_kit::test]
async fn a_pasted_document_is_imported_and_garbage_is_refused(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    ui.go("Workflows");
    ui.click("Import…");
    ui.fill("OWS document", "this is not a workflow");
    ui.click("Import");
    assert!(ui.has("OWS document"), "an invalid document must keep the dialog open");

    ui.press("secondary-a");
    ui.type_text(IMPORTED);
    ui.click("Import");
    ui.wait_for_label("More actions for imported-flow");
    ui.wait_until_gone("OWS document");
}

/// The refusal itself ("Workflow URLs must use HTTPS…") is a notification, which a test cannot read;
/// `a_workflow_url_must_be_public_https_and_says_why_not` in the client tests checks the message.
#[gpui_kit::test]
async fn a_refused_import_url_adds_no_workflow(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    ui.go("Workflows");
    let before = ui.count_prefixed("More actions for");
    ui.click("Import…");
    ui.fill("Workflow URL", "http://example.com/flow.yaml");
    ui.click("Import");
    ui.wait_until_gone("Workflow URL");
    ui.settle();
    assert_eq!(ui.count_prefixed("More actions for"), before);
}

#[gpui_kit::test]
async fn escape_leaves_the_title_as_it_was(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    create(&mut ui, "Daily report");
    ui.click("Daily report");
    ui.wait_for_label("Workflow name");
    ui.press("secondary-a");
    ui.type_text("Something else");
    ui.press("escape");
    ui.wait_for_label("Daily report");
    assert!(!ui.has("Workflow name"), "the rename field should be gone");
    assert!(!ui.has("Something else"));
}

#[gpui_kit::test]
async fn nodes_are_added_linked_and_removed_on_the_canvas(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    create(&mut ui, "Daily report");
    // The new workflow starts with one set task, named "start".
    ui.wait_for_label("Edit start");
    ui.click("+ call");
    ui.wait_for_label("Edit call-2");

    ui.click("Connect start");
    ui.click("Connect start to call-2");
    ui.wait_for_label("Delete connection start → call-2");
    ui.click("Delete connection start → call-2");
    ui.wait_until_gone("Delete connection start → call-2");

    ui.click("Delete call-2");
    ui.wait_until_gone("Edit call-2");
    assert!(ui.has("Edit start"), "deleting one node keeps the others");
}

#[gpui_kit::test]
async fn a_node_can_be_renamed_in_its_settings_and_switched_off(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    create(&mut ui, "Daily report");
    ui.wait_for_label("Edit start");

    ui.click("Edit start");
    ui.wait_for_label("Node name");
    ui.press("secondary-a");
    ui.type_text("Greeting");
    ui.click("Apply");
    ui.wait_until_gone("Node name");
    ui.wait_for_label("Edit Greeting");
    assert!(!ui.has("Edit start"));

    ui.click("Deactivate Greeting");
    ui.wait_for_label("Activate Greeting");
    ui.click("Activate Greeting");
    ui.wait_for_label("Deactivate Greeting");
}

#[gpui_kit::test]
async fn a_duplicate_node_appears_beside_its_original(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    create(&mut ui, "Daily report");
    ui.wait_for_label("Edit start");
    ui.click("Duplicate start");
    ui.wait_for_label("Edit start-copy");
}

#[gpui_kit::test]
async fn the_canvas_and_the_json_show_the_same_definition(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    create(&mut ui, "Daily report");
    ui.wait_for_label("Edit start");
    ui.click("JSON");
    ui.wait_for_label("Workflow definition");
    assert!(!ui.has("+ call"), "the JSON view replaces the canvas");
    ui.click("Canvas");
    ui.wait_for_label("+ call");
    assert!(ui.has("Edit start"));
}


#[gpui_kit::test]
async fn a_node_dragged_on_the_canvas_follows_the_pointer(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    create(&mut ui, "Daily report");
    ui.wait_for_label("Edit start");
    let (x, before) = ui.center_of("Edit start");
    ui.drag((x, before), (x, before + 120.0));
    let (_, moved) = ui.center_of("Edit start");
    assert!(moved - before > 60.0, "the node should follow the pointer down the canvas: {before} → {moved}");
}

#[gpui_kit::test]
async fn the_logs_drawer_opens_after_a_run_and_can_be_closed_and_resized(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    create(&mut ui, "Daily report");
    ui.wait_for_label("Edit start");
    assert!(!ui.has("Taller"), "the drawer starts closed");
    ui.click("Run");
    ui.wait_for_label("Taller");
    // The run's step is listed by its name; plain text such as "Last run" is not visible to the harness.
    ui.wait_for_label("start");

    ui.click("Taller");
    ui.click("Shorter");
    ui.click("Logs");
    ui.wait_until_gone("Taller");
    ui.click("Logs");
    ui.wait_for_label("Taller");
}

#[gpui_kit::test]
async fn a_run_lists_its_steps_and_shows_the_one_picked(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    create(&mut ui, "Daily report");
    ui.wait_for_label("Edit start");
    ui.click("Run");
    // The blank workflow has one step, named after its task.
    ui.wait_for_label("start");
    ui.click("start");
    ui.settle();
    assert!(ui.has("start"), "the picked step stays listed");
}

#[gpui_kit::test]
async fn a_node_inserted_into_a_link_splits_it(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    create(&mut ui, "Daily report");
    ui.wait_for_label("Edit start");
    ui.click("+ call");
    ui.wait_for_label("Edit call-2");
    ui.click("Connect start");
    ui.click("Connect start to call-2");
    ui.wait_for_label("Insert a node into start → call-2");

    ui.click("Insert a node into start → call-2");
    ui.click("+ set");
    ui.wait_for_label("Edit set-3");
    ui.wait_for_label("Delete connection start → set-3");
    ui.wait_for_label("Delete connection set-3 → call-2");
    assert!(!ui.has("Delete connection start → call-2"), "the original link is replaced");
}

#[gpui_kit::test]
async fn zooming_the_canvas_moves_its_nodes(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    create(&mut ui, "Daily report");
    ui.wait_for_label("Edit start");
    let (before_x, before_y) = ui.center_of("Edit start");
    ui.click("Zoom out");
    let (after_x, after_y) = ui.center_of("Edit start");
    assert!(
        (before_x - after_x).abs() > 1.0 || (before_y - after_y).abs() > 1.0,
        "zooming out should move the node's controls: {before_x},{before_y} → {after_x},{after_y}"
    );
    ui.click("Reset view");
    let (reset_x, reset_y) = ui.center_of("Edit start");
    assert!(((reset_x - before_x).abs() + (reset_y - before_y).abs()) < 2.0, "reset should bring the node back");
}

#[gpui_kit::test]
async fn a_typed_field_in_node_settings_changes_the_definition(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    create(&mut ui, "Daily report");
    ui.wait_for_label("Edit start");
    ui.click("Edit start");
    ui.wait_for_label("message");
    ui.click("message");
    ui.press("secondary-a");
    ui.type_text("Good morning");
    ui.click("Apply");
    ui.wait_until_gone("Node name");

    ui.click("JSON");
    ui.wait_for_label("Workflow definition");
    let definition = ui.value_of("Workflow definition").unwrap_or_default();
    assert!(definition.contains("Good morning"), "the form's change should reach the definition: {definition}");
}

#[gpui_kit::test]
async fn applying_node_settings_unchanged_keeps_the_whole_definition(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    create(&mut ui, "Daily report");
    ui.wait_for_label("Edit start");
    ui.click("Edit start");
    ui.wait_for_label("message");
    ui.click("Apply");
    ui.wait_until_gone("Node name");

    ui.click("JSON");
    ui.wait_for_label("Workflow definition");
    let definition = ui.value_of("Workflow definition").unwrap_or_default();
    assert!(definition.contains("Hello from Ferrisflow"), "the message must survive: {definition}");
    assert!(definition.contains("\"set\""), "the task kind must survive: {definition}");
}

#[gpui_kit::test]
async fn a_call_service_is_picked_in_its_settings(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    create(&mut ui, "Daily report");
    ui.wait_for_label("Edit start");
    ui.click("+ call");
    ui.wait_for_label("Edit call-2");
    ui.click("Edit call-2");
    ui.wait_for_label("Function name");
    assert_eq!(ui.value_of("Function name").as_deref(), Some("core.noop"), "a new call targets core.noop");

    ui.click("Service");
    ui.wait_for_label("HTTP request");
    ui.click("HTTP request");
    ui.wait_until("the function name to follow the service", |ui| {
        ui.value_of("Function name").as_deref() == Some("http")
    });
    ui.click("Apply");
    ui.wait_until_gone("Node name");

    ui.click("JSON");
    ui.wait_for_label("Workflow definition");
    let definition = ui.value_of("Workflow definition").unwrap_or_default();
    assert!(definition.contains("\"call\": \"http\""), "the service should reach the definition: {definition}");
}

#[gpui_kit::test]
async fn a_database_trigger_is_added_edited_and_removed(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    create(&mut ui, "Daily report");
    ui.wait_for_label("Edit start");
    ui.click("Database trigger");
    ui.wait_for_label("Edit trigger Database Trigger");

    ui.click("Edit trigger Database Trigger");
    ui.wait_for_label("Trigger table");
    ui.click("Trigger table");
    ui.type_text("orders");
    ui.click("DELETE");
    ui.click("Apply");
    ui.wait_until_gone("Trigger table");

    ui.click("JSON");
    ui.wait_for_label("Workflow definition");
    let definition = ui.value_of("Workflow definition").unwrap_or_default();
    assert!(definition.contains("\"orders\""), "the table should be saved: {definition}");
    assert!(!definition.contains("\"DELETE\""), "the switched-off event should be dropped: {definition}");

    ui.click("Canvas");
    ui.wait_for_label("Remove trigger Database Trigger");
    ui.click("Remove trigger Database Trigger");
    ui.wait_until_gone("Remove trigger Database Trigger");
}

#[gpui_kit::test]
async fn searching_nodes_opens_the_one_named(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    create(&mut ui, "Daily report");
    ui.wait_for_label("Edit start");
    ui.click("+ call");
    ui.wait_for_label("Edit call-2");
    ui.fill("Search nodes", "call");
    ui.wait_for_label("Open call-2");
    assert!(!ui.has("Open start"), "only matching nodes are offered");
    ui.click("Open call-2");
    ui.wait_for_label("Node name");
}

#[gpui_kit::test]
async fn a_trigger_table_can_be_picked_from_the_database(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    create(&mut ui, "Daily report");
    ui.wait_for_label("Edit start");
    ui.click("Database trigger");
    ui.wait_for_label("Edit trigger Database Trigger");
    ui.click("Edit trigger Database Trigger");
    ui.wait_for_label("Use workflows");
    ui.click("Use workflows");
    assert_eq!(ui.value_of("Trigger table").as_deref(), Some("workflows"));
    ui.click("Apply");
    ui.wait_until_gone("Trigger table");
    ui.click("Remove trigger Database Trigger");
    ui.wait_until_gone("Remove trigger Database Trigger");
}

#[gpui_kit::test]
async fn ctrl_wheel_and_pinch_zoom_the_canvas(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    create(&mut ui, "Daily report");
    ui.wait_for_label("Edit start");
    ui.wait_for_text("100%");
    let at = ui.center_of("Edit start");

    // Ctrl+wheel down zooms out by one step.
    // Over empty canvas beside the node: the node card itself covers the canvas underneath it.
    ui.ctrl_scroll((at.0 + 110.0, at.1), false);
    ui.wait_for_text("90%");
    let (out_x, out_y) = ui.center_of("Edit start");

    // A pinch that opens by half zooms in by half of the current level: 90% → 135%.
    ui.pinch(at, 0.5);
    ui.wait_for_text("135%");
    let (in_x, in_y) = ui.center_of("Edit start");
    assert!(in_x > out_x && in_y > out_y, "zooming in should move the node away from the origin: {out_x},{out_y} → {in_x},{in_y}");
}

#[gpui_kit::test]
async fn a_plain_wheel_over_the_canvas_does_not_zoom_it(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    create(&mut ui, "Daily report");
    ui.wait_for_label("Edit start");
    ui.wait_for_text("100%");
    let at = ui.center_of("Edit start");
    ui.wheel((at.0 + 110.0, at.1), false, false);
    assert!(ui.shows_text("100%"), "a plain scroll must leave the zoom alone");
}

#[gpui_kit::test]
async fn a_workflow_opens_from_its_name_and_its_tabs_show_what_it_does(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    create(&mut ui, "Daily report");
    ui.go("Workflows");
    ui.wait_for_label("Daily report");
    ui.click("Daily report");
    ui.wait_for_label("Definition");

    // A blank workflow runs only when someone starts it, and has not run yet.
    ui.wait_for_text("Only when you run it.");
    ui.click("Steps");
    ui.wait_for_text("start");
    ui.click("Runs");
    ui.wait_for_text("This workflow has not run yet.");
    ui.click("Definition");
    ui.wait_for_label("Workflow definition");
}

#[gpui_kit::test]
async fn the_rarer_editor_actions_sit_in_more_and_run_stays_on_a_valid_definition(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    create(&mut ui, "Daily report");
    ui.wait_for_label("More");
    ui.click("More");
    ui.click("Check definition");
    ui.wait_for_text("The definition is valid.");
    assert!(!ui.disabled("Run"), "a saved, valid definition can run");
}

const SAVES_NOTES: &str = r#"{"document":{"dsl":"1.0.0","namespace":"default","name":"save-notes","title":"Save the notes","version":"1.0.0"},"do":[{"save":{"call":"database","with":{"table":"notes_entries","operation":"upsert"}}}]}"#;

#[gpui_kit::test]
async fn a_workflow_page_says_which_tables_its_results_land_in(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    create(&mut ui, "Blank one");
    ui.go("Workflows");
    ui.click("Blank one");
    ui.wait_for_text("Each run keeps its output. Open a run in Runs to read it.");

    ui.go("Workflows");
    ui.click("Import…");
    ui.fill("OWS document", SAVES_NOTES);
    ui.click("Import");
    ui.wait_until_gone("OWS document");
    ui.wait_for_label("More actions for save-notes");
    ui.click("Save the notes");
    ui.wait_for_text("Lands in Notes entries");
}

const SWITCH_WITHOUT_CASES: &str = r#"{"document":{"dsl":"1.0.0","namespace":"default","name":"daily-report","version":"1.0.0"},"do":[{"choose":{"switch":[]}}]}"#;

#[gpui_kit::test]
async fn a_failed_check_marks_the_step_it_names_and_turns_run_off(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    create(&mut ui, "Daily report");
    ui.wait_for_label("Edit start");
    ui.click("JSON");
    ui.click("Workflow definition");
    ui.press("secondary-a");
    ui.type_text(SWITCH_WITHOUT_CASES);
    ui.click("More");
    ui.click("Check definition");
    ui.click("Canvas");
    ui.wait_for_text("Problem in choose: switch must define at least one case");
    assert!(ui.disabled("Run"), "an invalid definition cannot run");
}

#[gpui_kit::test]
async fn a_narrow_editor_lists_the_steps_to_edit_instead_of_a_canvas(cx: &mut TestAppContext) {
    let mut ui = Ui::start_with_width(cx, 600.).await;
    ui.press(if cfg!(target_os = "macos") { "cmd-k" } else { "ctrl-k" });
    ui.wait_for_label("Command palette");
    ui.type_text("New workflow");
    ui.press("enter");
    ui.fill("Workflow name", "Phone flow");
    ui.click("Create");
    ui.wait_for_text("Steps. Open a wider window to arrange them on the canvas.");
    ui.wait_for_label("Edit start");
    assert!(!ui.has("Drag start"), "the canvas is not drawn on a narrow window");
    ui.click("Delete start");
    ui.wait_until_gone("Edit start");
}

#[gpui_kit::test]
async fn a_workflow_is_made_public_in_its_settings(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    create(&mut ui, "Daily report");
    for (label, public) in [("on", true), ("off", false)] {
        ui.click("More");
        ui.click("Settings…");
        ui.wait_for_label("Public");
        ui.click("Public");
        ui.click("Apply");
        ui.wait_until_gone("Public");
        ui.click("JSON");
        let definition = ui.value_of("Workflow definition").unwrap_or_default();
        assert_eq!(definition.contains("\"visibility\": \"public\""), public, "switched {label}: {definition}");
        ui.click("Canvas");
    }
}
