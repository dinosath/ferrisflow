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

fn font(ui: &mut Ui) -> String {
    ui.with(|_, cx| Theme::global(cx).font_family.to_string())
}

#[gpui_kit::test]
async fn a_design_stored_before_the_app_starts_is_kept(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let mut ui = Ui::start_prepared(cx, 1300., async |backend| {
        backend.set_preference("ui.design", "sea-glass").await.unwrap();
    })
    .await;
    ui.go("Settings");
    ui.click("Appearance");
    ui.wait_for_text("Design: Sea glass");
    assert_eq!(radius(&mut ui), 6.0, "the whole app wears it, not only the picker");
}

#[gpui_kit::test]
async fn the_chosen_design_restyles_the_app_and_is_remembered(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    ui.go("Settings");
    ui.click("Appearance");
    // A fresh database starts on the default.
    ui.wait_for_text("Design: shadcn");
    let shadcn = primary(&mut ui);
    assert_eq!(font(&mut ui), "Geist");

    ui.click("Canon");
    ui.wait_for_text("Design: Canon");
    let canon = primary(&mut ui);
    assert_eq!(font(&mut ui), "Bricolage Grotesque", "a design without a font keeps the usual one");
    assert_ne!(shadcn, canon, "Canon has its own accent");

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

/// A plugin that brings two designs: Harbour, which is fine, and Round, whose corners are too wide.
const OCEAN: &str = r##"{"plugin":{"id":"acme.ocean","name":"Ocean pack","version":"1.0.0"},"themes":[{"id":"harbour","name":"Harbour","summary":"Deep blue.","light":{"backdrop":["#EAF0F6","#EAF0F6","#EAF0F6","#EAF0F6"],"glass":"#FFFFFF","glass_strong":"#FFFFFF","edge":"#D9E2EC","hair":"rgba(16, 42, 67, 0.12)","ink":"#102A43","ink_2":"#486581","ink_3":"#9FB3C8","accent":"#0B6E99","accent_ink":"#FFFFFF","crab":"#E2683C","fail":"#B42318","fail_glass":"#FDECEA","ok":"#15803D","warn":"#92400E"},"dark":{"backdrop":["#0B1A28","#0B1A28","#0B1A28","#0B1A28"],"glass":"#12263A","glass_strong":"#12263A","edge":"rgba(255, 255, 255, 0.10)","hair":"rgba(255, 255, 255, 0.10)","ink":"#E6EEF5","ink_2":"#9FB3C8","ink_3":"#627D98","accent":"#4DB6E8","accent_ink":"#06202E","crab":"#F07A4C","fail":"#FF8A73","fail_glass":"rgba(255, 138, 115, 0.14)","ok":"#5ED3A0","warn":"#F5C26B"}},{"id":"round","name":"Round","summary":"Deep blue.","light":{"backdrop":["#EAF0F6","#EAF0F6","#EAF0F6","#EAF0F6"],"glass":"#FFFFFF","glass_strong":"#FFFFFF","edge":"#D9E2EC","hair":"rgba(16, 42, 67, 0.12)","ink":"#102A43","ink_2":"#486581","ink_3":"#9FB3C8","accent":"#0B6E99","accent_ink":"#FFFFFF","crab":"#E2683C","fail":"#B42318","fail_glass":"#FDECEA","ok":"#15803D","warn":"#92400E"},"dark":{"backdrop":["#0B1A28","#0B1A28","#0B1A28","#0B1A28"],"glass":"#12263A","glass_strong":"#12263A","edge":"rgba(255, 255, 255, 0.10)","hair":"rgba(255, 255, 255, 0.10)","ink":"#E6EEF5","ink_2":"#9FB3C8","ink_3":"#627D98","accent":"#4DB6E8","accent_ink":"#06202E","crab":"#F07A4C","fail":"#FF8A73","fail_glass":"rgba(255, 138, 115, 0.14)","ok":"#5ED3A0","warn":"#F5C26B"},"radius":80}]}"##;

fn install_ocean(ui: &mut Ui) {
    ui.go("Plugins");
    ui.click("Import plugin…");
    ui.fill("Plugin package JSON", OCEAN);
    ui.click("Import");
    crate::plugins::confirm_install(ui);
}

#[gpui_kit::test]
async fn a_plugin_can_bring_designs_that_follow_it_being_removed_and_installed_again(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    install_ocean(&mut ui);
    // The plugin screen counts the designs it brings.
    assert!(ui.shows_text("This plugin adds 2 themes."), "{:?}", ui.labels());

    ui.go("Settings");
    ui.click("Appearance");
    ui.wait_for_text("Design: shadcn");
    assert!(ui.has("Harbour"), "the plugin's design is offered: {:?}", ui.labels());
    assert!(!ui.has("Round"), "a design with corners outside the range is left out");
    assert!(
        ui.shows_text("Left out: Ocean pack: the design “Round” was left out because radius 80 is outside 0 to 24"),
        "the reason is shown"
    );

    let before = primary(&mut ui);
    ui.click("Harbour");
    ui.wait_for_text("Design: Harbour");
    assert_ne!(before, primary(&mut ui), "the plugin's design restyles the app");

    // Removing the plugin takes its design away and the app falls back to the default.
    ui.go("Plugins");
    ui.click("Remove Ocean pack");
    ui.click_role(gpui_kit::Role::Button, "Remove");
    ui.wait_until_gone("Remove Ocean pack");
    ui.go("Settings");
    ui.click("Appearance");
    ui.wait_for_text("Design: shadcn");
    assert!(!ui.has("Harbour"), "a disabled plugin offers no designs");
    assert_eq!(before, primary(&mut ui));

    // The choice was kept, so installing the plugin again brings the design back.
    install_ocean(&mut ui);
    ui.go("Settings");
    ui.click("Appearance");
    ui.wait_for_text("Design: Harbour");
}
