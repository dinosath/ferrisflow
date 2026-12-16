use crate::harness::Ui;
use gpui_kit::{Role, TestAppContext};

#[gpui_kit::test]
async fn every_screen_opens_without_a_load_error(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    for screen in [
        "Overview",
        "Data tables",
        "Pages",
        "Workflows",
        "Executions",
        "Credentials",
        "Variables",
        "Plugins",
        "AI integration",
    ] {
        ui.go(screen);
        ui.assert_no_load_error(screen);
    }
}

#[gpui_kit::test]
async fn the_sidebar_can_be_resized_within_its_limits(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    let before = ui.width_of(Role::TreeItem, "Overview");
    // The handle sits on the sidebar's right edge.
    let edge = before + 25.0;
    ui.drag((edge, 400.0), (edge + 85.0, 400.0));
    let wider = ui.width_of(Role::TreeItem, "Overview");
    assert!((wider - before - 85.0).abs() < 2.0, "dragging 85px should widen the sidebar: {before} → {wider}");

    ui.drag((edge + 85.0, 400.0), (900.0, 400.0));
    let widest = ui.width_of(Role::TreeItem, "Overview");
    assert!(widest <= 356.0, "the sidebar must stop at its maximum, got {widest}");

    ui.drag((widest + 25.0, 400.0), (20.0, 400.0));
    let narrowest = ui.width_of(Role::TreeItem, "Overview");
    assert!(narrowest >= 184.0, "the sidebar must stop at its minimum, got {narrowest}");
}

#[gpui_kit::test]
async fn the_tenant_switcher_changes_the_header_label(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    ui.click("Ferrisflow");
    ui.wait_for_label("Platform · Engineering team");
    ui.click("Platform · Engineering team");
    ui.wait_for_label("Platform");
    ui.wait_until_gone("Platform · Engineering team");
    assert!(!ui.has("Ferrisflow"), "the old tenant name should be gone: {:?}", ui.labels());
}
