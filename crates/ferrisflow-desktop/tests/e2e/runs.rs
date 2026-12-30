use crate::harness::Ui;
use gpui_kit::TestAppContext;

/// Saves a one-step workflow and runs it from its editor, so a finished run exists. Ends on Runs.
fn run_once(ui: &mut Ui, name: &str) {
    ui.go("Runs");
    ui.wait_for_label("Search runs");
    let before = finished_runs(ui);
    crate::workflows::create(ui, name);
    ui.wait_for_label("Run workflow");
    ui.click("Run workflow");
    // Runs and Home read the runs once when they open, so one that is still going stays "Running".
    // Refresh only now and then, because refreshing before the first load answers restarts it.
    ui.go("Runs");
    let mut checks = 0;
    ui.wait_until("the run to finish", |ui| {
        checks += 1;
        if checks % 10 == 0 {
            ui.click("Refresh");
        }
        finished_runs(ui) > before
    });
}

/// How many of the listed runs are done.
fn finished_runs(ui: &mut Ui) -> usize {
    ui.settle();
    ui.with(|window, _| {
        gpui_kit::base::test_support::texts(window).iter().filter(|shown| shown.visible() && shown.text() == "Done").count()
    })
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
    ui.click("Details run #1");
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
    ui.click("Details run #1");
    ui.wait_for_label("Run again");
    ui.click("Show");
    assert!(ui.labels().iter().any(|label| label == "Hide"), "showing the input should offer to hide it: {:?}", ui.labels());
    ui.click("Hide");
    assert!(!ui.has("Hide"), "hiding the input should close it again");
}

/// The name of the run the inspector shows, if one is open.
fn open_run(ui: &mut Ui) -> Option<&'static str> {
    // Every run is named in the table, and the open one beside it as well.
    ui.settle();
    ui.with(|window, _| {
        let texts = gpui_kit::base::test_support::texts(window);
        let count = |name: &&str| texts.iter().filter(|shown| shown.visible() && shown.text() == *name).count();
        ["Daily report", "Weekly report"].into_iter().find(|name| count(name) > 1)
    })
}

#[gpui_kit::test]
async fn j_and_k_move_through_the_runs_while_the_table_has_focus(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    run_once(&mut ui, "Daily report");
    run_once(&mut ui, "Weekly report");

    ui.go("Runs");
    ui.wait_for_text("Done");
    ui.click("Details run #1");
    assert!(open_run(&mut ui).is_some(), "a run should be open after Details");
    // Selecting a run moves focus to the table, so the keys reach it. Two presses of k reach the
    // top whatever run Details opened, so the next steps start from a known place.
    ui.press("k");
    ui.press("k");
    let top = open_run(&mut ui).expect("k should keep a run open");
    ui.press("j");
    let below = open_run(&mut ui).expect("j should keep a run open");
    assert_ne!(top, below, "j should move to the run below");
    ui.press("k");
    assert_eq!(open_run(&mut ui), Some(top), "k should move back up");
    ui.press("k");
    assert_eq!(open_run(&mut ui), Some(top), "k at the top should stay on the first run");
}

#[gpui_kit::test]
async fn typing_j_and_k_in_the_search_box_is_not_navigation(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    run_once(&mut ui, "Daily report");
    ui.go("Runs");
    ui.wait_for_text("Done");
    ui.click("Search runs");
    ui.type_text("jk");
    assert_eq!(ui.value_of("Search runs").as_deref(), Some("jk"), "j and k belong in the search box");
}

/// The run Home's inspector shows, if it names one of the test runs.
fn open_on_home(ui: &mut Ui) -> Option<&'static str> {
    ["Daily report", "Weekly report"].into_iter().find(|name| ui.shows_text(&format!("Selected run: {name}")))
}

#[gpui_kit::test]
async fn j_and_k_move_through_todays_runs_on_home(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    run_once(&mut ui, "Daily report");
    run_once(&mut ui, "Weekly report");

    ui.go("Home");
    ui.wait_for_label("Daily report");
    // Picking a row gives the list focus; two presses of k reach the top whatever was picked.
    ui.click("Daily report");
    ui.press("k");
    ui.press("k");
    let top = open_on_home(&mut ui).expect("a run should be open on Home");
    ui.press("j");
    let below = open_on_home(&mut ui).expect("j should keep a run open");
    assert_ne!(top, below, "j should move to the run below");
    ui.press("k");
    assert_eq!(open_on_home(&mut ui), Some(top), "k should move back up");
}
