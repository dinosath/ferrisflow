use crate::harness::Ui;
use gpui_kit::{Role, TestAppContext};

const NOTES: &str = r#"{"plugin":{"id":"acme.notes","name":"Notes","version":"1.0.0"}}"#;

/// Open the Plugins screen and import `Notes`, whose row is the last "Open".
fn import_notes(ui: &mut Ui) {
    ui.go("Plugins");
    ui.click("Import plugin…");
    ui.fill("Plugin package JSON", NOTES);
    ui.click("Import");
    ui.wait_for_label("Remove Notes");
}

#[gpui_kit::test]
async fn a_pasted_package_installs_and_garbage_keeps_the_dialog_open(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    ui.go("Plugins");
    ui.click("Import plugin…");
    ui.fill("Plugin package JSON", "not json");
    ui.click("Import");
    assert!(ui.has("Plugin package JSON"), "an invalid package must keep the dialog open");

    ui.press("secondary-a");
    ui.type_text(NOTES);
    ui.click("Import");
    ui.wait_for_label("Remove Notes");
    ui.wait_until_gone("Plugin package JSON");
}

#[gpui_kit::test]
async fn an_empty_import_is_refused(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    ui.go("Plugins");
    ui.click("Import plugin…");
    ui.click("Import");
    assert!(ui.has("Plugin package JSON"), "an empty import must keep the dialog open");
}

/// A plugin whose only contents are one content type, declared under `resources`. Content types
/// need the built-in content-types plugin, as the bundled novels plugin declares.
const SCHEMA_PLUGIN: &str = r#"{"plugin":{"id":"acme.schema","name":"Schema plugin","version":"1.0.0"},"dependencies":[{"id":"ferrisflow.content-types","version":"^1.0.0"}],"resources":[{"type":"content-type","definition":{"uid":"notes","display_name":"Notes","schema":{"fields":[{"name":"title","label":"Title","type":"text","required":true}]}}}]}"#;

#[gpui_kit::test]
async fn the_plugin_screen_counts_the_content_types_a_plugin_brings(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    ui.go("Plugins");
    ui.click("Import plugin…");
    ui.fill("Plugin package JSON", SCHEMA_PLUGIN);
    ui.click("Import");
    ui.wait_for_label("Remove Schema plugin");
    ui.click("Open");
    ui.wait_for_text("Database schemas: 1");
    assert!(ui.shows_text("Workflows: 0"), "a plugin without workflows should count none");
}

#[gpui_kit::test]
async fn a_plugin_can_be_disabled_updated_and_deleted(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    import_notes(&mut ui);
    ui.click("Open");
    ui.wait_for_label("Export");

    // Disable and enable.
    ui.click("Disable");
    ui.wait_for_label("Enable");
    ui.click("Enable");
    ui.wait_for_label("Disable");

    // The new version starts from the next patch number, and keeps it.
    ui.click("New version…");
    ui.wait_for_label("Plugin package JSON");
    let package = ui.value_of("Plugin package JSON").unwrap();
    assert!(package.contains("\"version\": \"1.0.1\""), "the bumped version belongs under `plugin`: {package}");
    ui.click("Update");
    ui.wait_until_gone("Plugin package JSON");
    ui.click("New version…");
    ui.wait_for_label("Plugin package JSON");
    let package = ui.value_of("Plugin package JSON").unwrap();
    assert!(package.contains("\"version\": \"1.0.2\""), "the saved version should be 1.0.1, so the next is 1.0.2: {package}");
    ui.press("escape");

    // Delete asks first, then goes back to the list without the plugin.
    ui.click("Delete…");
    ui.click_role(Role::Button, "Remove");
    ui.wait_for_label("Import plugin…");
    ui.wait_until_gone("Remove Notes");
}

#[gpui_kit::test]
async fn built_in_plugins_cannot_be_deleted(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    ui.go("Plugins");
    ui.wait_for_label("Open");
    ui.click("Open");
    ui.wait_for_label("Export");
    let delete = ui.disabled("Delete…");
    assert!(delete, "the delete button of a built-in plugin must be disabled");
}

// The GPUI port has no content-type creation screen yet (no "Content types" destination, no
// "Create…" or "Fields schema" controls), so this test cannot pass. Re-enable it with that screen.
#[gpui_kit::test]
#[ignore = "content-type creation screen is not ported to GPUI yet"]
async fn the_content_types_page_creates_a_type_and_opens_it(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    ui.go("Content types");
    ui.assert_no_load_error("Content types");
    ui.click("Create…");
    ui.fill("API ID", "article");
    ui.fill("Display name", "Article");
    ui.click("Fields schema");
    ui.press("secondary-a");
    ui.type_text(r#"{"fields":[{"name":"title","label":"Title","type":"text"}]}"#);
    ui.click("Run");
    ui.wait_for_label("Article");
    ui.press("escape");
    ui.wait_until_gone("API ID");
    ui.click("Article");
    ui.wait_for_label("Export type plugin");
}

#[gpui_kit::test]
async fn a_workflow_list_view_lists_only_the_workflows_it_names(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    crate::workflows::create(&mut ui, "Daily report");
    crate::workflows::create(&mut ui, "Other work");

    ui.go("Plugins");
    ui.click("Import plugin…");
    ui.fill(
        "Plugin package JSON",
        r#"{"plugin":{"id":"acme.wf","name":"Workflow list plugin","version":"1.0.0"},"menuItems":[{"label":"Acme workflows","path":"/plugins/acme.wf/views/wf"}],"views":[{"id":"wf","name":"Acme workflows","type":"workflow-list","config":{"workflowNames":["daily-report"]}}]}"#,
    );
    ui.click("Import");
    ui.wait_for_label("Remove Workflow list plugin");
    // Plugin pages are listed under "Your pages" on the Pages screen.
    ui.go("Pages");
    ui.wait_for_label("Acme workflows");

    ui.click("Acme workflows");
    ui.wait_for_label("Configure view…");
    // One row per named workflow: its run button is the only one on the view.
    let runs = ui.labels().iter().filter(|label| *label == "Run…").count();
    assert_eq!(runs, 1, "only the named workflow should be listed: {:?}", ui.labels());
}
