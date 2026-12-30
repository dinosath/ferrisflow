use crate::harness::Ui;
use gpui_kit::TestAppContext;

#[gpui_kit::test]
async fn account_shows_identity_and_refuses_bad_user_input(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    ui.go("Settings");
    ui.click("Account");
    ui.wait_for_label("New user…");
    ui.assert_no_load_error("Account");

    ui.click("New user…");
    ui.wait_for_label("Username");
    ui.click("Create user");
    assert!(ui.has("Username"), "a blank username must keep the dialog open");

    ui.fill("Username", "ada");
    ui.fill("Display name", "Ada Lovelace");
    ui.fill("Password", "short");
    ui.click("Create user");
    assert!(ui.has("Username"), "a short password must keep the dialog open");

    ui.click("Cancel");
    ui.wait_until_gone("Password");
}

#[gpui_kit::test]
async fn a_user_can_be_created_edited_and_deleted(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    ui.go("Settings");
    ui.click("Account");
    ui.wait_for_label("New user…");

    ui.click("New user…");
    ui.fill("Username", "ada");
    ui.fill("Display name", "Ada Lovelace");
    ui.fill("Email", "ada@example.com");
    ui.fill("Password", "a long enough password");
    ui.click("Create user");
    ui.wait_until_gone("Password");
    ui.wait_for_label("Edit ada");

    ui.click("Edit ada");
    ui.wait_for_label("Password");
    ui.click_field("Display name");
    ui.press("secondary-a");
    ui.type_text("Ada King");
    ui.click("Save");
    ui.wait_until_gone("Password");
    // Names in the table are plain text, so the change is read back from the form.
    ui.click("Edit ada");
    ui.wait_for_label("Password");
    assert_eq!(ui.value_of("Display name").as_deref(), Some("Ada King"));
    ui.click("Cancel");
    ui.wait_until_gone("Password");

    ui.row_menu("ada", "Delete…");
    ui.wait_for_label("Delete");
    ui.click("Delete");
    ui.wait_until_gone("Edit ada");
}

#[gpui_kit::test]
async fn duplicate_usernames_are_refused(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    ui.go("Settings");
    ui.click("Account");
    ui.wait_for_label("New user…");

    ui.click("New user…");
    ui.fill("Username", "grace");
    ui.fill("Display name", "Grace Hopper");
    ui.click("Create user");
    ui.wait_until_gone("Password");
    ui.wait_for_label("Edit grace");

    ui.click("New user…");
    ui.fill("Username", "grace");
    ui.fill("Display name", "Another Grace");
    ui.click("Create user");
    assert!(ui.has("Password"), "a duplicate username must keep the dialog open");
}
