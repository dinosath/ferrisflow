use crate::harness::Ui;
use gpui_kit::TestAppContext;
use gpui_kit::component::Theme;

fn is_dark(ui: &mut Ui) -> bool {
    ui.with(|_, cx| Theme::global(cx).mode.is_dark())
}

#[gpui_kit::test]
async fn the_chosen_theme_applies_and_is_remembered(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    ui.go("Settings");
    ui.click("Appearance");
    ui.wait_for_text("Theme: System");

    ui.click("Dark");
    ui.wait_for_text("Theme: Dark");
    assert!(is_dark(&mut ui), "choosing Dark should switch the app to the dark mode");

    // The choice is stored, so it still applies after leaving and returning to the page.
    ui.go("Home");
    ui.go("Settings");
    ui.click("Appearance");
    ui.wait_for_text("Theme: Dark");

    ui.click("Light");
    ui.wait_for_text("Theme: Light");
    assert!(!is_dark(&mut ui), "choosing Light should switch the app back to the light mode");
}
