use crate::harness::Ui;
use gpui_kit::TestAppContext;

#[gpui_kit::test]
async fn a_search_can_be_saved_and_applied_again(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    ui.go("Data");
    ui.fill("Search records", "nightly");

    ui.click("+ Custom view");
    ui.fill("View name", "Nightly jobs");
    ui.click("Save");
    ui.wait_for_label("Nightly jobs");

    // Clear the search, then bring it back from the sidebar.
    ui.click("Search records");
    ui.press("secondary-a");
    ui.press("backspace");
    assert_eq!(ui.value_of("Search records").as_deref(), Some(""));
    ui.click("Nightly jobs");
    assert_eq!(ui.value_of("Search records").as_deref(), Some("nightly"));
}

#[gpui_kit::test]
async fn a_saved_search_needs_a_name(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    ui.go("Data");
    ui.click("+ Custom view");
    ui.click("Save");
    assert!(ui.has("View name"), "a blank name must keep the dialog open");
}

#[gpui_kit::test]
async fn only_enabled_plugins_add_tables_to_the_sidebar(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    ui.go("Plugins");
    ui.click("Import plugin…");
    ui.fill(
        "Plugin package JSON",
        r#"{"plugin":{"id":"acme.rows","name":"Rows plugin","version":"1.0.0"},"views":[{"id":"rows","name":"Acme rows","type":"datatable"}]}"#,
    );
    ui.click("Import");
    crate::plugins::confirm_install(&mut ui);

    ui.go("Data");
    ui.wait_for_label("Acme rows");

    ui.go("Plugins");
    ui.wait_for_label("Remove Rows plugin");
    ui.click("Open");
    ui.wait_for_label("Disable");
    ui.click("Disable");
    ui.wait_for_label("Enable");

    ui.go("Data");
    ui.wait_for_label("Search records");
    assert!(!ui.has("Acme rows"), "a disabled plugin must not add a table: {:?}", ui.labels());
}

/// Create a workflow from the list, then open the workflows table of Data tables.
fn open_workflows_table(ui: &mut Ui, name: &str) {
    ui.go("Workflows");
    ui.click("New workflow…");
    ui.fill("Workflow name", name);
    ui.click("Create");
    ui.wait_for_label("Save");
    ui.go("Data");
    ui.wait_for_label("Board");
}

#[gpui_kit::test]
async fn the_board_lists_workflows_filters_them_and_opens_one(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    open_workflows_table(&mut ui, "Nightly sync");
    ui.click("Board");
    ui.wait_for_label("Nightly sync");

    ui.fill("Search records", "zzz-no-match");
    ui.wait_until_gone("Nightly sync");
    ui.press("secondary-a");
    ui.type_text("nightly");
    ui.wait_for_label("Nightly sync");

    ui.click("Nightly sync");
    ui.wait_until_gone("Board");
}

#[gpui_kit::test]
async fn the_form_edits_a_record_and_refuses_a_bad_version(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    open_workflows_table(&mut ui, "Nightly sync");
    ui.click("Form");
    ui.wait_for_label("Record name");
    ui.click("Nightly sync");
    assert_eq!(ui.value_of("Record name").as_deref(), Some("Nightly sync"));

    // A bad version saves nothing, even though the name changed.
    ui.click("Record name");
    ui.press("secondary-a");
    ui.type_text("Should not save");
    ui.click("Record version");
    ui.press("secondary-a");
    ui.type_text("abc");
    ui.click("Save record");
    ui.click("Refresh");
    ui.wait_for_label("Record name");
    assert_eq!(ui.value_of("Record name").as_deref(), Some("Nightly sync"));

    // A valid change is stored and the list follows it.
    ui.click("Record name");
    ui.press("secondary-a");
    ui.type_text("Nightly sync v2");
    ui.click("Save record");
    ui.wait_for_label("Nightly sync v2");
    assert_eq!(ui.value_of("Record name").as_deref(), Some("Nightly sync v2"));
}

#[gpui_kit::test]
async fn an_applied_custom_view_is_the_selected_tab_until_a_layout_is_picked(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    ui.go("Data");
    ui.fill("Search records", "nightly");
    ui.click("+ Custom view");
    ui.fill("View name", "Nightly jobs");
    ui.click("Save");
    ui.wait_for_label("Nightly jobs");

    // Applying it from the sidebar adds a tab with its name beside the layout tabs.
    ui.click("Nightly jobs");
    ui.wait_until("the custom view's tab", |ui| ui.labels().iter().filter(|label| *label == "Nightly jobs").count() == 2);

    // Picking a layout puts the view away, leaving only its entry in the sidebar.
    ui.click("Board");
    ui.wait_until("the custom view's tab to go", |ui| {
        ui.labels().iter().filter(|label| *label == "Nightly jobs").count() == 1
    });
}

#[gpui_kit::test]
async fn the_system_tables_stay_in_a_group_until_asked_for(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    ui.go("Data");
    ui.wait_for_text("Workflows");
    assert!(!ui.shows_text("Users"), "system tables stay hidden until the group opens");

    let toggle = ui
        .labels()
        .into_iter()
        .find(|label| label.starts_with("System tables"))
        .expect("the system group has a toggle");
    ui.click(&toggle);
    ui.wait_for_text("Users");
    let close = ui
        .labels()
        .into_iter()
        .find(|label| label.starts_with("Hide system tables"))
        .expect("the group can close");
    ui.click(&close);
    assert!(!ui.shows_text("Users"));
}

#[gpui_kit::test]
async fn a_record_opens_in_full_beside_the_table_and_closes(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    ui.go("Data");
    ui.wait_for_label("Show record 1");
    assert!(!ui.has("Close record"), "no record is open until one is picked");
    ui.click("Show record 1");
    ui.wait_for_label("Close record");
    assert!(
        ui.with(|window, _| gpui_kit::base::test_support::texts(window).iter().any(|shown| shown.visible() && shown.text().starts_with("id: "))),
        "the inspector should list the record's fields in full"
    );
    ui.click("Close record");
    ui.wait_until_gone("Close record");
}
