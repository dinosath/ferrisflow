use crate::harness::Ui;
use gpui_kit::TestAppContext;

/// Saves a one-step workflow and runs it from its editor, so a run exists.
fn run_once(ui: &mut Ui, name: &str) {
    crate::workflows::create(ui, name);
    ui.wait_for_label("Edit start");
    ui.click("Run");
    ui.wait_for_label("start");
}

#[gpui_kit::test]
async fn home_says_nothing_has_run_before_the_first_run(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    ui.wait_for_text("Nothing has run today.");
}

#[gpui_kit::test]
async fn a_run_is_listed_with_its_state_and_its_steps(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    run_once(&mut ui, "Daily report");

    ui.go("Runs");
    ui.wait_for_text("Done");
    ui.click("Details");
    ui.wait_for_label("Run again");
    ui.wait_for_label("Open workflow");
    assert!(ui.shows_text("start"), "the run's steps should be on the inspector: {:?}", ui.labels());
}

#[gpui_kit::test]
async fn home_counts_todays_run_and_opens_it_in_runs(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    run_once(&mut ui, "Daily report");

    ui.go("Home");
    ui.wait_for_text("All 1 runs today finished.");
    ui.click("Daily report");
    ui.wait_for_label("Open in Runs");
    ui.click("Open in Runs");
    ui.wait_for_label("Run again");
}

#[gpui_kit::test]
async fn the_run_input_can_be_shown_and_hidden(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    run_once(&mut ui, "Daily report");

    ui.go("Runs");
    ui.click("Details");
    ui.wait_for_label("Run again");
    ui.click("Show");
    assert!(ui.labels().iter().any(|label| label == "Hide"), "showing the input should offer to hide it: {:?}", ui.labels());
    ui.click("Hide");
    assert!(!ui.has("Hide"), "hiding the input should close it again");
}
