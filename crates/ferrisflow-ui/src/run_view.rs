//! The parts of a run's inspector that Home and Runs both show: the failure in three parts, and
//! the step timeline on one fixed time scale.

use crate::status_bead::status_bead;
use ferrisflow_client::{
    ExecutionStep, format,
    runs::{Bead, Failure, TimelineBar, bead, timeline},
};
use gpui_kit::base::TestTextExt as _;
use gpui_kit::{
    App, AnyElement, Hsla, IntoElement, ParentElement as _, Styled as _, div, relative,
    component::{ActiveTheme as _, h_flex, v_flex},
    prelude::FluentBuilder as _,
};

/// What went wrong, where, and what to do next, in that order.
pub fn failure_block(failure: &Failure, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    v_flex()
        .gap_1()
        .p_3()
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.danger)
        .child(div().font_weight(gpui_kit::FontWeight::SEMIBOLD).child(failure.what.clone()).test_text(failure.what.clone()))
        .when_some(failure.place.clone(), |column, place| {
            column.child(div().text_sm().child(place.clone()).test_text(place))
        })
        .child(div().text_sm().text_color(theme.muted_foreground).child(failure.next.clone()).test_text(failure.next.clone()))
}

/// Each step as a bar on one scale: its start and width are shares of the whole run.
pub fn timeline_block(steps: &[ExecutionStep], cx: &App) -> AnyElement {
    let theme = cx.theme();
    if steps.is_empty() {
        return div().text_sm().text_color(theme.muted_foreground).child("No steps were recorded.").into_any_element();
    }
    v_flex()
        .gap_3()
        .children(timeline(steps).iter().map(|bar| step_row(bar, cx)))
        .into_any_element()
}

/// The colour of a run's state, used by its bars. The state is also named in text, so colour is
/// never the only cue.
pub fn bead_colour(status: &str, cx: &App) -> Hsla {
    let theme = cx.theme();
    match bead(status) {
        Bead::Done => theme.success,
        Bead::Failed => theme.danger,
        Bead::Running => theme.accent,
        _ => theme.muted_foreground,
    }
}

fn step_row(bar: &TimelineBar, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    let colour = bead_colour(&bar.status, cx);
    let duration = bar.duration_ms.map(format::duration).unwrap_or_default();
    v_flex()
        .gap_1()
        .child(
            h_flex()
                .justify_between()
                .gap_2()
                .child(div().text_sm().child(bar.name.clone()).test_text(bar.name.clone()))
                .child(
                    h_flex()
                        .gap_3()
                        .child(status_bead(&bar.status, cx))
                        .child(div().text_sm().text_color(theme.muted_foreground).child(duration)),
                ),
        )
        .child(
            div()
                .relative()
                .h_2()
                .w_full()
                .rounded(theme.radius)
                .bg(theme.secondary)
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left(relative(bar.start))
                        .w(relative(bar.width))
                        .h_full()
                        .rounded(theme.radius)
                        .bg(colour),
                ),
        )
}

/// Where a workflow's results go: the tables it writes to, or the plain fact that runs keep
/// their own output.
pub fn landing_block(tables: &[String], muted: gpui_kit::Hsla) -> AnyElement {
    if tables.is_empty() {
        let text = "Each run keeps its output. Open a run in Runs to read it.";
        return div().text_sm().text_color(muted).child(text).test_text(text).into_any_element();
    }
    v_flex()
        .gap_1()
        .children(tables.iter().map(|table| div().child(table.clone()).test_text(format!("Lands in {table}"))))
        .into_any_element()
}
