//! Credentials and variables, in Settings: what a person sees, and what never shows.

use crate::harness::Ui;
use gpui_kit::{Role, TestAppContext};

fn open_tab(ui: &mut Ui, tab: &str) {
    ui.go("Settings");
    ui.click(tab);
}

#[gpui_kit::test]
async fn a_secret_variable_is_saved_without_its_value_ever_being_shown(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    open_tab(&mut ui, "Variables");
    ui.wait_for_text("No variables defined");
    ui.click("Add variable…");
    ui.fill("Name", "api_token");
    ui.fill("Value", "tok-9f8e7d6c");
    ui.click("Secret: store encrypted and never show the value");
    ui.click("Save");
    ui.wait_for_text("api_token");
    assert!(ui.shows_text("Hidden"), "a secret's value is replaced by a mask: {:?}", ui.labels());
    assert!(ui.shows_text("Secret"));
    assert!(!ui.shows_text("tok-9f8e7d6c"), "the secret must not be on screen");

    // Editing offers no copy of the secret to read back.
    ui.click("Edit api_token");
    ui.wait_for_label("Value");
    assert!(ui.value_of("Value").is_none_or(|value| !value.contains("tok-9f8e7d6c")));
    ui.click("Cancel");
}

#[gpui_kit::test]
async fn a_plain_variable_shows_its_value_and_can_be_deleted(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    open_tab(&mut ui, "Variables");
    ui.click("Add variable…");
    ui.fill("Name", "region");
    ui.fill("Value", "eu-west-1");
    ui.click("Save");
    ui.wait_for_text("region");
    assert!(ui.shows_text("eu-west-1"));
    assert!(ui.shows_text("Plain"));

    ui.row_menu("region", "Delete…");
    ui.click_role(Role::Button, "Delete");
    ui.wait_for_text("No variables defined");
}

#[gpui_kit::test]
async fn a_variable_form_says_what_is_wrong_and_stays_open(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    open_tab(&mut ui, "Variables");
    ui.click("Add variable…");
    ui.fill("Name", "has space");
    ui.click("Save");
    ui.wait_for_text(
        "Names start with a letter and use only letters, digits and underscores, up to 64 characters, so a workflow can write `$secrets.name`.",
    );
    assert!(ui.has("Name"), "the form must stay open so the name can be corrected");

    // A secret needs a value; an empty one is refused instead of saving nothing.
    ui.press("secondary-a");
    ui.type_text("fine_name");
    ui.click("Secret: store encrypted and never show the value");
    ui.click("Save");
    ui.wait_for_text("Enter the secret value.");
}

#[gpui_kit::test]
async fn names_are_shared_between_variables_and_credentials(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    open_tab(&mut ui, "Credentials");
    ui.wait_for_text("No credentials configured yet");
    ui.click("Add credential…");
    ui.fill("Name", "shared");
    ui.fill("Key", "abc");
    ui.click("Save");
    ui.wait_for_text("shared");

    ui.click("Variables");
    ui.click("Add variable…");
    ui.fill("Name", "shared");
    ui.fill("Value", "x");
    ui.click("Save");
    ui.wait_for_text("A credential or variable named `shared` already exists. Names are shared, so pick another.");
}

#[gpui_kit::test]
async fn a_credential_is_saved_with_its_secret_hidden_and_kept_when_edited(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    open_tab(&mut ui, "Credentials");
    ui.wait_for_text("No credentials configured yet");
    ui.click("Add credential…");

    // The key is required; a form without it says so and stays open.
    ui.fill("Name", "github");
    ui.click("Save");
    ui.wait_for_text("Key is required.");

    ui.fill("Key", "ghp_supersecret");
    ui.click("Save");
    ui.wait_for_text("github");
    ui.wait_for_text("API key");
    assert!(ui.shows_text("X-API-Key · header · key saved"), "the row names the saved secret, not its value");
    assert!(!ui.shows_text("ghp_supersecret"));
    assert!(ui.shows_text("Whole workspace"), "a new credential is usable everywhere until it is limited");

    // Editing: the saved key is not shown, and leaving it empty keeps it.
    ui.click("Edit github");
    ui.wait_for_label("Key");
    assert!(ui.value_of("Key").is_none_or(|value| value.is_empty()), "the saved key must not be read back");
    ui.fill("Description", "CI token");
    ui.click("Save");
    ui.wait_until_gone("Description");
    assert!(ui.shows_text("X-API-Key · header · key saved"), "the key survived an edit that left it empty");
}

#[gpui_kit::test]
async fn deleting_a_credential_asks_first_and_empties_the_list(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    open_tab(&mut ui, "Credentials");
    ui.click("Add credential…");
    ui.fill("Name", "temp");
    ui.fill("Key", "k");
    ui.click("Save");
    ui.wait_for_text("temp");

    ui.row_menu("temp", "Delete…");
    ui.click_role(Role::Button, "Cancel");
    assert!(ui.shows_text("temp"), "cancelling must keep it");
    ui.row_menu("temp", "Delete…");
    ui.click_role(Role::Button, "Delete");
    ui.wait_for_text("No credentials configured yet");
}

#[gpui_kit::test]
async fn the_old_keys_links_open_the_settings_tabs(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    open_tab(&mut ui, "Credentials");
    ui.wait_for_text("No credentials configured yet");
    open_tab(&mut ui, "Variables");
    ui.wait_for_text("No variables defined");
}

#[gpui_kit::test]
async fn the_screens_name_the_key_in_use_and_replacing_it_changes_it(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    open_tab(&mut ui, "Credentials");
    ui.wait_until("the key line", |ui| ui.labels().iter().any(|l| l == "Replace key…"));
    // Adding a credential does nothing until the list has loaded.
    ui.wait_for_text("No credentials configured yet");
    let line = |ui: &mut Ui| {
        ui.with(|window, _| {
            gpui_kit::base::test_support::texts(window)
                .iter()
                .filter(|shown| shown.visible())
                .map(|shown| shown.text().to_owned())
                .find(|text| text.starts_with("Encrypted with key "))
        })
    };
    let before = line(&mut ui).expect("the screen names the key");

    // Cancelling leaves the key alone.
    ui.click("Replace key…");
    ui.click_role(Role::Button, "Cancel");
    assert_eq!(line(&mut ui), Some(before.clone()));

    // A credential saved before the change is still there, with its secret kept, after it.
    ui.click("Add credential…");
    ui.fill("Name", "github");
    ui.fill("Key", "ghp_before_rotation");
    ui.click("Save");
    ui.wait_for_text("X-API-Key · header · key saved");

    ui.click("Replace key…");
    ui.click_role(Role::Button, "Replace key");
    ui.wait_until("a new key id", |ui| line(ui).is_some_and(|now| now != before));
    assert!(ui.shows_text("X-API-Key · header · key saved"), "the credential survived the rotation");

    // The Variables screen shows the same key.
    let after = line(&mut ui).unwrap();
    ui.click("Variables");
    ui.wait_for_text(&after);
}

/// Adds a SQLite connection that is the default for `slots`.
fn add_sqlite(ui: &mut Ui, name: &str, tags: &str, slots: &str) {
    ui.click("Add connection…");
    ui.fill("Name", name);
    // PostgreSQL, MySQL, SQLite: two down from the first.
    ui.click("Engine");
    ui.press("down");
    ui.press("down");
    ui.press("enter");
    ui.fill("Database or file", &format!("/tmp/{name}.sqlite"));
    ui.scroll_sheet(2000.);
    ui.fill("Tags", tags);
    ui.fill("Default for", slots);
    ui.click("Save");
    ui.wait_until_gone("Default for");
}

#[gpui_kit::test]
async fn connections_are_labelled_and_a_default_moves_to_the_latest_one(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    open_tab(&mut ui, "Connections");
    ui.wait_for_text("No connections configured yet");
    add_sqlite(&mut ui, "reports", "finance", "sqlite, database");
    ui.wait_for_text("Default for: sqlite, database · Tags: finance");
    add_sqlite(&mut ui, "scratch", "", "sqlite");
    ui.wait_for_text("Default for: sqlite");
    assert!(ui.shows_text("Default for: database · Tags: finance"), "{:?}", ui.labels());

    // A connection is not listed with the other credentials.
    ui.click("Credentials");
    ui.wait_for_text("No credentials configured yet");
}

#[gpui_kit::test]
async fn a_default_the_connection_cannot_fill_is_refused(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    open_tab(&mut ui, "Connections");
    ui.click("Add connection…");
    ui.fill("Name", "cache");
    ui.fill("Host", "localhost");
    ui.fill("Database or file", "app");
    ui.scroll_sheet(2000.);
    ui.fill("Default for", "redis");
    ui.click("Save");
    ui.wait_for_text("This can be the default for database, postgres, not for `redis`.");
}
