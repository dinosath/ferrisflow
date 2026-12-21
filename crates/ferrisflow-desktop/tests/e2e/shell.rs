use crate::harness::Ui;
use gpui_kit::{Role, TestAppContext};

#[gpui_kit::test]
async fn every_screen_opens_without_a_load_error(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    for screen in ["Home", "Data", "Pages", "Workflows", "Runs", "Plugins", "Settings"] {
        ui.go(screen);
        ui.assert_no_load_error(screen);
    }
}

#[gpui_kit::test]
async fn the_rail_lists_every_destination_with_its_label(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    for label in ["Home", "Runs", "Workflows", "Data", "Pages", "Plugins", "Settings"] {
        assert!(ui.has_role(Role::TreeItem, label), "the rail should offer {label:?}: {:?}", ui.labels());
    }
    // The old sidebar sections are gone, so their names are not in the rail.
    assert!(!ui.has_role(Role::TreeItem, "Overview"));
    assert!(!ui.has_role(Role::TreeItem, "Executions"));
    // Credentials and variables are tabs of Settings now, not a rail item of their own.
    assert!(!ui.has_role(Role::TreeItem, "Keys"));
}

#[gpui_kit::test]
async fn the_tenant_switcher_changes_the_workspace_label(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    ui.go("Settings");
    ui.click("Ferrisflow");
    ui.wait_for_label("Platform · Engineering team");
    ui.click("Platform · Engineering team");
    ui.wait_for_label("Platform");
    ui.wait_until_gone("Platform · Engineering team");
    assert!(!ui.has("Ferrisflow"), "the old workspace name should be gone: {:?}", ui.labels());
}

#[gpui_kit::test]
async fn credentials_and_variables_keep_their_content_after_a_redraw(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    ui.go("Settings");
    ui.click("Credentials");
    ui.wait_for_text("No credentials configured yet");
    // A redraw of the shell used to leave these pages blank.
    ui.with(|window, _| window.refresh());
    ui.wait_for_text("No credentials configured yet");

    ui.click("Variables");
    ui.wait_for_text("No variables defined");
    ui.with(|window, _| window.refresh());
    ui.wait_for_text("No variables defined");
}

#[gpui_kit::test]
async fn the_command_palette_opens_from_the_keyboard_and_goes_where_asked(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    // The same keystroke the app binds: Cmd+K on macOS, Ctrl+K elsewhere.
    ui.press(if cfg!(target_os = "macos") { "cmd-k" } else { "ctrl-k" });
    ui.wait_for_label("Command palette");
    ui.type_text("Plugins");
    ui.press("enter");
    ui.wait_for_label("Import plugin…");
    assert!(!ui.has("Command palette"), "choosing an entry closes the palette");
}

#[gpui_kit::test]
async fn escape_closes_the_command_palette_without_navigating(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    ui.go("Plugins");
    ui.press(if cfg!(target_os = "macos") { "cmd-k" } else { "ctrl-k" });
    ui.wait_for_label("Command palette");
    ui.press("escape");
    ui.wait_until_gone("Command palette");
    assert!(ui.has("Import plugin…"), "Esc should leave the Plugins screen where it was");
}

#[gpui_kit::test]
async fn a_narrow_window_swaps_the_rail_for_labelled_bottom_tabs(cx: &mut TestAppContext) {
    let mut ui = Ui::start_with_width(cx, 600.).await;
    for label in ["Home", "Runs", "Build", "Plugins", "More"] {
        assert!(ui.shows_text(label), "the bottom tabs should name {label:?}: {:?}", ui.labels());
    }
    assert!(!ui.has_role(Role::TreeItem, "Data"), "the rail is gone on a narrow window: {:?}", ui.labels());

    // Keyboard navigation still works without the rail.
    ui.press(if cfg!(target_os = "macos") { "cmd-k" } else { "ctrl-k" });
    ui.wait_for_label("Command palette");
    ui.type_text("Plugins");
    ui.press("enter");
    ui.wait_for_label("Import plugin…");
}

#[gpui_kit::test]
async fn a_narrow_window_lists_a_plugins_menu_entries_after_the_fixed_tabs(cx: &mut TestAppContext) {
    let mut ui = Ui::start_with_width(cx, 600.).await;
    ui.press(if cfg!(target_os = "macos") { "cmd-k" } else { "ctrl-k" });
    ui.wait_for_label("Command palette");
    ui.type_text("Plugins");
    ui.press("enter");
    ui.wait_for_label("Import plugin…");
    ui.click("Import plugin…");
    ui.fill("Plugin package JSON", crate::plugins::MENU_PLUGIN);
    ui.click("Import");
    crate::plugins::confirm_install(&mut ui);

    // The entry that leads somewhere is a tab; the one with no screen is left out.
    ui.wait_for_label("Menu board");
    assert!(!ui.has("Menu nowhere"), "{:?}", ui.labels());

    // It opens its screen from the tab bar: go to another plugin's screen first, then come back.
    ui.click("Content types");
    ui.wait_for_label("Create…");
    assert!(!ui.has("Export"), "now on the Content types screen: {:?}", ui.labels());
    ui.click("Menu board");
    ui.wait_for_label("Export");
}
