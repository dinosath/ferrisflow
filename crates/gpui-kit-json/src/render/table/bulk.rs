//! Doing something with one row or with the selected ones: asking first, going through the rows, and
//! saying how it went.

use super::rows::{Record, Records};
use super::{BulkAction, BulkRun, RowAction, RowRun};
use crate::table::Wording;
use gpui_kit::component::{
    WindowExt as _, button::ButtonVariant, notification::NotificationType, table::TableState, v_flex,
};
use gpui_kit::{App, Entity, ParentElement as _, SharedString, Styled as _, Window, div};
use gpui_kit::base::TestTextExt as _;
use std::rc::Rc;

type Table<T> = Entity<TableState<Records<T>>>;

pub(super) fn run_row<T: 'static>(
    table: &Table<T>, action: &RowAction<T>, row: &Rc<Record<T>>, window: &mut Window, cx: &mut App,
) {
    match &action.run {
        RowRun::Do(run) => run(&row.data, window, cx),
        RowRun::Bulk(action) => start(table, action, vec![row.clone()], true, window, cx),
    }
}

/// The selected rows the action is for.
pub(super) fn rows_for<T: 'static>(action: &BulkAction<T>, selected: &[Rc<Record<T>>], cx: &App) -> Vec<Rc<Record<T>>> {
    let applies = |row: &&Rc<Record<T>>| action.applies.as_ref().is_none_or(|applies| applies(&row.data, cx));
    selected.iter().filter(applies).cloned().collect()
}

/// Asks when the action wants that, then does it. `alone` is a row whose own menu was used, which has
/// nothing to do with the selection.
pub(super) fn start<T: 'static>(
    table: &Table<T>, action: &BulkAction<T>, rows: Vec<Rc<Record<T>>>, alone: bool, window: &mut Window, cx: &mut App,
) {
    if rows.is_empty() {
        return;
    }
    let (Some(note), BulkRun::Each { wording, .. }) = (action.confirm.clone(), &action.run) else {
        return perform(table, action, rows, alone, window, cx);
    };
    let names: Vec<SharedString> = rows.iter().map(|row| row.name.clone()).collect();
    let title = SharedString::from(wording.question(&names));
    let list = wording.list(&names).map(SharedString::from);
    let variant = if action.danger { ButtonVariant::Danger } else { ButtonVariant::Primary };
    let (table, action, label) = (table.clone(), action.clone(), (action.label)(cx));
    window.open_alert_dialog(cx, move |alert, _, _| {
        let (table, action, rows) = (table.clone(), action.clone(), rows.clone());
        let said = |text: SharedString| div().child(text.clone()).test_text(text);
        alert
            .title(title.clone())
            .description(v_flex().gap_2().children(list.clone().map(said)).child(said(note.clone())))
            .confirm()
            .ok_text(label.clone())
            .ok_variant(variant)
            .show_cancel(true)
            .on_ok(move |_, window, cx| {
                perform(&table, &action, rows.clone(), alone, window, cx);
                true
            })
    });
}

fn perform<T: 'static>(
    table: &Table<T>, action: &BulkAction<T>, rows: Vec<Rc<Record<T>>>, alone: bool, window: &mut Window, cx: &mut App,
) {
    let (wording, run, done) = match &action.run {
        BulkRun::All(run) => return run(rows.iter().map(|row| row.data.clone()).collect(), window, cx),
        BulkRun::Each { wording, run, done } => (*wording, run.clone(), done.clone()),
    };
    let total = rows.len();
    let label = (action.label)(cx);
    let step = move |table: &Table<T>, at: Option<usize>, cx: &mut App| {
        let working = at.map(|at| (label.clone(), at, total));
        table.update(cx, |table, cx| {
            table.delegate_mut().working = working;
            cx.notify();
        });
    };
    if !alone {
        step(table, Some(0), cx);
    }
    // The table may be left while this runs. The rows are still done, one after the other.
    let table = table.downgrade();
    window
        .spawn(cx, async move |cx| {
            let mut failed: Vec<(Rc<Record<T>>, String)> = Vec::new();
            for (at, row) in rows.iter().enumerate() {
                if let Err(reason) = run(row.data.clone()).await {
                    failed.push((row.clone(), reason));
                }
                if !alone && let Some(table) = table.upgrade() {
                    cx.update(|_, cx| step(&table, Some(at + 1), cx)).ok();
                }
            }
            cx.update(|window, cx| {
                if let Some(table) = table.upgrade().filter(|_| !alone) {
                    step(&table, None, cx);
                    table.update(cx, |table, cx| {
                        table.delegate_mut().keep_failed(failed.iter().map(|(row, _)| row.key.clone()).collect());
                        cx.notify();
                    });
                }
                window.push_notification(report(&wording, &rows, &failed, alone), cx);
                done(window, cx);
            })
            .ok();
        })
        .detach();
}

fn report<T>(
    wording: &Wording, rows: &[Rc<Record<T>>], failed: &[(Rc<Record<T>>, String)], alone: bool,
) -> (NotificationType, String) {
    let reasons: Vec<&String> = failed.iter().map(|(_, reason)| reason).collect();
    match (failed, rows) {
        ([(row, reason)], _) if alone => (NotificationType::Error, wording.refused(&row.name, reason)),
        ([], [row]) => (NotificationType::Success, wording.succeeded(&row.name)),
        ([], _) => (NotificationType::Success, wording.outcome(rows.len(), &reasons)),
        _ => (NotificationType::Error, wording.outcome(rows.len() - failed.len(), &reasons)),
    }
}
