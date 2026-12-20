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

fn primary(ui: &mut Ui) -> gpui_kit::Hsla {
    ui.with(|_, cx| Theme::global(cx).colors.primary)
}

fn radius(ui: &mut Ui) -> f32 {
    ui.with(|_, cx| f32::from(Theme::global(cx).radius))
}

#[gpui_kit::test]
async fn the_chosen_design_restyles_the_app_and_is_remembered(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    ui.go("Settings");
    ui.click("Appearance");
    ui.wait_for_text("Design: Sea glass");
    let sea_glass = primary(&mut ui);

    ui.click("Canon");
    ui.wait_for_text("Design: Canon");
    let canon = primary(&mut ui);
    assert_ne!(sea_glass, canon, "Canon has its own accent");

    ui.click("Gate board");
    ui.wait_for_text("Design: Gate board");
    assert_ne!(canon, primary(&mut ui), "Gate board has its own accent");
    assert!(radius(&mut ui) < 6.0, "Gate board has square corners");

    // The design is stored, so it still applies after leaving and returning to the page.
    ui.go("Home");
    ui.go("Settings");
    ui.click("Appearance");
    ui.wait_for_text("Design: Gate board");

    // Light and dark still work inside a design.
    ui.click("Dark");
    ui.wait_for_text("Theme: Dark");
    assert!(is_dark(&mut ui));
    ui.wait_for_text("Design: Gate board");

    ui.click("Sea glass");
    ui.wait_for_text("Design: Sea glass");
    assert_eq!(radius(&mut ui), 6.0);
}
