use crate::harness::Ui;
use gpui_kit::TestAppContext;

/// Create a workflow named `name` from the list and land in its editor.
pub(crate) fn create(ui: &mut Ui, name: &str) {
    ui.go("Workflows");
    ui.click("New workflow…");
    ui.fill("Workflow name", name);
    ui.click("Create");
    ui.wait_for_label("Save");
}

#[gpui_kit::test]
async fn a_workflow_needs_a_name(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    ui.go("Workflows");
    ui.click("New workflow…");
    ui.click("Create");
    assert!(ui.has("Workflow name"), "a blank name must keep the dialog open");
    assert!(!ui.has("Save"), "no editor should open without a name");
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
    ui.wait_for_label("Actions for Nightly sync");
}

#[gpui_kit::test]
async fn workflows_say_where_they_come_from_and_can_be_narrowed_to_it(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    create(&mut ui, "Nightly sync");
    ui.go("Workflows");
    ui.wait_for_label("Actions for Nightly sync");
    ui.wait_for_label("Actions for Content types list");
    assert!(ui.shows_text("This workspace") && ui.shows_text("Content types"), "{:?}", ui.labels());

    ui.click("Filter by source");
    ui.press("down");
    ui.press("enter");
    ui.wait_until_gone("Actions for Content types list");
    assert!(ui.has("Actions for Nightly sync"), "{:?}", ui.labels());

    ui.click("Filter by source");
    ui.press("down");
    ui.press("enter");
    ui.wait_for_label("Actions for Content types list");
    ui.wait_until_gone("Actions for Nightly sync");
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
    ui.wait_for_label("Actions for Imported flow");
    ui.wait_until_gone("OWS document");
}

/// The refusal itself ("Workflow URLs must use HTTPS…") is a notification, which a test cannot read;
/// `a_workflow_url_must_be_public_https_and_says_why_not` in the client tests checks the message.
#[gpui_kit::test]
async fn a_refused_import_url_adds_no_workflow(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    ui.go("Workflows");
    let before = ui.count_prefixed("Actions for");
    ui.click("Import…");
    ui.fill("Workflow URL", "http://example.com/flow.yaml");
    ui.click("Import");
    ui.wait_until_gone("Workflow URL");
    ui.settle();
    assert_eq!(ui.count_prefixed("Actions for"), before);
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

/// The node editor itself comes from ows-rs; these check what the page does with it.
#[gpui_kit::test]
async fn a_new_workflow_shows_its_first_node_with_nothing_to_save(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    create(&mut ui, "Daily report");
    ui.wait_for_label("Edit node");
    assert!(ui.has("Add node connected to start"));
    assert!(ui.disabled("Save"), "opening a workflow changes nothing");
}

#[gpui_kit::test]
async fn a_change_on_the_canvas_can_be_saved_and_is_there_on_reopening(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    create(&mut ui, "Daily report");
    ui.wait_for_label("Deactivate node");
    ui.click("Deactivate node");
    ui.wait_until("the change to show", |ui| !ui.disabled("Save"));

    ui.click("Save");
    ui.wait_until("the save to finish", |ui| ui.disabled("Save"));
    ui.go("Home");
    ui.go("Workflows");
    ui.click("Daily report");
    ui.wait_for_label("Edit workflow");
    ui.click("Edit workflow");
    // The node's power button offers to switch it back on.
    ui.wait_for_label("Activate node");
    assert!(ui.disabled("Save"));
}

#[gpui_kit::test]
async fn unsaved_changes_are_not_run(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    create(&mut ui, "Daily report");
    ui.wait_for_label("Deactivate node");
    ui.click("Deactivate node");
    ui.wait_until("the change to show", |ui| !ui.disabled("Save"));
    ui.click("Run workflow");
    ui.go("Runs");
    ui.wait_for_label("Search runs");
    ui.settle();
    assert!(!ui.has("Details"), "no run was recorded: {:?}", ui.labels());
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
    ui.wait_for_label("Actions for Save the notes");
    ui.click("Save the notes");
    ui.wait_for_text("Lands in Notes entries");
}

#[gpui_kit::test]
async fn a_workflow_is_made_public_in_its_settings(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    create(&mut ui, "Daily report");
    for public in [true, false] {
        ui.click("Settings…");
        ui.wait_for_label("Public");
        ui.click("Public");
        ui.click("Apply");
        ui.wait_until_gone("Public");
        ui.click("Save");
        ui.settle();

        ui.go("Workflows");
        ui.click("Daily report");
        ui.click("Definition");
        ui.wait_for_label("Workflow definition");
        let definition = ui.value_of("Workflow definition").unwrap_or_default();
        assert_eq!(definition.contains("\"visibility\": \"public\""), public, "{definition}");
        ui.click("Edit workflow");
        ui.wait_for_label("Settings…");
    }
}

#[gpui_kit::test]
async fn an_earlier_revision_is_viewed_and_restored_from_the_history(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    create(&mut ui, "Daily report");
    ui.wait_for_label("Deactivate node");
    ui.click("Deactivate node");
    ui.wait_until("the change to show", |ui| !ui.disabled("Save"));
    ui.click("Save");
    ui.wait_until("the save to finish", |ui| ui.disabled("Save"));

    ui.go("Workflows");
    ui.click("Daily report");
    ui.click("Definition");
    ui.wait_for_label("Workflow definition");
    let edited = ui.value_of("Workflow definition").unwrap();
    ui.click("History");
    ui.wait_for_text("Revision 2");
    ui.wait_for_text("Edited");
    ui.wait_for_text("Created");

    // The oldest revision is the last on the page.
    ui.click("View");
    ui.wait_for_label("Revision definition");
    let original = ui.value_of("Revision definition").unwrap();
    assert_ne!(original, edited);
    ui.press("escape");
    ui.wait_until_gone("Revision definition");

    ui.click("Restore…");
    ui.click("Restore");
    ui.wait_for_text("Restored revision 1");
    ui.wait_for_text("Revision 3");
    ui.click("Definition");
    ui.wait_until("the restored definition", |ui| ui.value_of("Workflow definition").as_ref() == Some(&original));
}

#[gpui_kit::test]
async fn a_deleted_workflow_is_recovered_and_then_deleted_permanently(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    let delete = |ui: &mut Ui| {
        ui.click("Delete…");
        ui.click("Delete");
        ui.wait_for_label("Deleted workflows");
        ui.click("Deleted workflows");
    };
    ui.go("Workflows");
    ui.click("Deleted workflows");
    ui.wait_for_text("No deleted workflows");

    create(&mut ui, "Daily report");
    ui.go("Workflows");
    ui.click("Daily report");
    delete(&mut ui);
    ui.click("Recover");
    ui.wait_for_label("Edit workflow");
    ui.click("History");
    ui.wait_for_text("Recovered");

    delete(&mut ui);
    ui.click("Delete Daily report permanently…");
    ui.click("Delete permanently");
    ui.wait_for_text("No deleted workflows");
}
