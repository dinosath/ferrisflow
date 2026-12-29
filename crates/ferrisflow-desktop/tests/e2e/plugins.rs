use crate::harness::Ui;
use gpui_kit::{Role, TestAppContext};

const NOTES: &str = r#"{"plugin":{"id":"acme.notes","name":"Notes","version":"1.0.0"}}"#;

/// Confirm the install that follows "Import". A finished install opens the plugin's own screen.
pub fn confirm_install(ui: &mut Ui) {
    ui.wait_for_label("Install");
    ui.click_role(Role::Button, "Install");
    ui.wait_for_label("Export");
}

/// Open the Plugins screen and import `Notes`, ending on its own screen.
fn import_notes(ui: &mut Ui) {
    ui.go("Plugins");
    ui.click("Import plugin…");
    ui.fill("Plugin package JSON", NOTES);
    ui.click("Import");
    confirm_install(ui);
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
    confirm_install(&mut ui);
    ui.wait_until_gone("Plugin package JSON");
}

#[gpui_kit::test]
async fn the_import_says_what_a_plugin_adds_before_installing_and_cancel_installs_nothing(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    ui.go("Plugins");
    ui.click("Import plugin…");
    ui.fill(
        "Plugin package JSON",
        r#"{"plugin":{"id":"acme.two","name":"Two views","version":"2.0.0"},"views":[{"id":"a","name":"A","type":"datatable"},{"id":"b","name":"B","type":"datatable"}]}"#,
    );
    ui.click("Import");
    ui.wait_for_label("Install");
    assert!(ui.shows_text("It adds 2 views."), "the preview should count what the package adds: {:?}", ui.labels());
    ui.click_role(Role::Button, "Cancel");
    ui.wait_until_gone("Install");
    assert!(!ui.has("Remove Two views"), "cancelling must not install the plugin");
}

#[gpui_kit::test]
async fn a_package_that_is_not_a_plugin_is_refused_before_installing(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    ui.go("Plugins");
    ui.click("Import plugin…");
    ui.fill("Plugin package JSON", r#"{"views":[]}"#);
    ui.click("Import");
    ui.wait_until_gone("Plugin package JSON");
    ui.settle();
    assert!(!ui.has("Install"), "nothing should be offered for install: {:?}", ui.labels());
    assert!(ui.has("Import plugin…"), "the user stays on the Plugins screen");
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
    confirm_install(&mut ui);
    ui.wait_for_text("Database schemas: 1");
    assert!(ui.shows_text("Workflows: 0"), "a plugin without workflows should count none");
}

#[gpui_kit::test]
async fn a_plugin_can_be_disabled_updated_and_deleted(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    import_notes(&mut ui);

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
    ui.wait_for_text("Version: v1.0.1");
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

#[gpui_kit::test]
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
async fn creating_a_content_type_with_the_prefilled_schema_works(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    ui.go("Content types");
    ui.click("Create…");
    ui.fill("API ID", "starter");
    ui.fill("Display name", "Starter");
    // The schema is left as the plugin pre-filled it, which has one field to start from.
    ui.click("Run");
    ui.wait_for_text("Run succeeded");
}

#[gpui_kit::test]
async fn a_schema_with_no_fields_is_refused_and_the_details_are_kept(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    ui.go("Content types");
    ui.click("Create…");
    ui.fill("API ID", "empty");
    ui.fill("Display name", "Empty");
    ui.click("Fields schema");
    ui.press("secondary-a");
    ui.type_text(r#"{"fields":[]}"#);
    ui.click("Run");
    ui.wait_for_text("Run failed");
    ui.wait_for_text(
        "Details: schema error (status 400): https://open-workflow-specification.org/spec/1.0.0/errors/validation: [] has less than 1 item",
    );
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
    confirm_install(&mut ui);
    // Plugin pages are listed under "Your pages" on the Pages screen.
    ui.go("Pages");
    ui.wait_for_label("Acme workflows");

    ui.click("Acme workflows");
    ui.wait_for_label("Configure view…");
    // One row per named workflow: its run button is the only one on the view.
    let runs = ui.labels().iter().filter(|label| *label == "Run…").count();
    assert_eq!(runs, 1, "only the named workflow should be listed: {:?}", ui.labels());
}

/// A plugin with three menu entries: one to a screen of the app, one to a web address, and one to a
/// path the app has no screen for.
pub const MENU_PLUGIN: &str = r#"{"plugin":{"id":"acme.menu","name":"Menu plugin","version":"1.0.0"},"menuItems":[{"label":"Menu board","path":"/plugins/acme.menu"},{"label":"Menu docs","path":"https://example.com/docs"},{"label":"Menu nowhere","path":"/no/such/screen"}]}"#;

#[gpui_kit::test]
async fn a_plugins_menu_entries_join_the_navigation_and_leave_with_it(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    assert!(!ui.has("Menu board"), "no entry before the plugin is installed");

    ui.go("Plugins");
    ui.click("Import plugin…");
    ui.fill("Plugin package JSON", MENU_PLUGIN);
    ui.click("Import");
    confirm_install(&mut ui);

    // The entries that lead somewhere are in the rail; the one with no screen is left out.
    ui.wait_for_label("Menu board");
    assert!(ui.has("Menu docs"), "a web address is an entry too: {:?}", ui.labels());
    assert!(!ui.has("Menu nowhere"), "an entry with no screen is not shown as a dead button");

    // An entry opens its screen and is highlighted while that screen is open.
    ui.go("Home");
    ui.click("Menu board");
    ui.wait_for_label("Export");
    assert!(ui.has_role(Role::TreeItem, "Menu board"));

    // Removing the plugin takes its entries away at once.
    ui.go("Plugins");
    ui.click("Remove Menu plugin");
    ui.click_role(Role::Button, "Remove");
    ui.wait_until_gone("Menu board");
    assert!(!ui.has("Menu docs"));
}

#[gpui_kit::test]
async fn a_plugin_is_made_public_and_private_after_a_confirmation(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    import_notes(&mut ui);
    ui.wait_for_text("Can view: Signed-in people");

    ui.click("Make public…");
    ui.click_role(Role::Button, "Cancel");
    ui.wait_until_gone("Cancel");
    assert!(ui.shows_text("Can view: Signed-in people"), "cancelling must not change who can view it");

    ui.click("Make public…");
    ui.click_role(Role::Button, "Make public");
    ui.wait_for_text("Can view: Anyone");
    ui.click("Make private…");
    ui.click_role(Role::Button, "Make private");
    ui.wait_for_text("Can view: Signed-in people");
}

#[gpui_kit::test]
async fn a_built_in_plugin_cannot_be_made_public(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    ui.go("Plugins");
    ui.click("Open");
    ui.wait_for_label("Export");
    assert!(ui.disabled("Make public…"));
}

#[gpui_kit::test]
async fn the_import_says_when_a_plugin_is_public_from_the_start(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    ui.go("Plugins");
    ui.click("Import plugin…");
    ui.fill(
        "Plugin package JSON",
        r#"{"plugin":{"id":"acme.open","name":"Open","version":"1.0.0"},"visibility":"public"}"#,
    );
    ui.click("Import");
    ui.wait_for_text("It is public: anyone can view its pages without signing in.");
    confirm_install(&mut ui);
    ui.wait_for_text("Can view: Anyone");
}

#[gpui_kit::test]
async fn the_novels_plugin_lists_only_novels_in_the_navigation(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    ui.go("Plugins");
    ui.click("Import plugin…");
    // Typing the whole bundled package takes many minutes, so take only what its screens come from.
    let bundled: serde_json::Value =
        serde_json::from_str(include_str!("../../../ferrisflow-server/plugins/local.novels.json")).unwrap();
    let mut package = serde_json::json!({ "plugin": { "id": bundled["id"], "name": bundled["name"], "version": bundled["version"] } });
    for part in ["menuItems", "pages", "views"] {
        package[part] = bundled[part].clone();
    }
    ui.fill("Plugin package JSON", &package.to_string());
    ui.click("Import");
    confirm_install(&mut ui);

    ui.wait_until("the Novels menu entry", |ui| ui.has_role(Role::TreeItem, "Novels"));
    assert!(!ui.has_role(Role::TreeItem, "Chapters"), "chapters are reached through their novel: {:?}", ui.labels());

    // Its page says nothing about which plugin the rows come from.
    ui.click_role(Role::TreeItem, "Novels");
    ui.wait_for_label("Refresh");
    assert!(!ui.shows_text("Data from Novels."));
}

#[gpui_kit::test]
async fn pressing_enter_on_a_removal_cancels_it(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    import_notes(&mut ui);
    ui.click("Delete…");
    ui.wait_for_label("Cancel");
    ui.press("enter");
    ui.wait_until_gone("Cancel");
    assert!(ui.has("Delete…"), "Enter must not confirm a removal: {:?}", ui.labels());
}
