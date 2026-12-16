//! The steps of the last run: each one's status and duration, and the input and output of the
//! step picked.

use super::WorkflowEditor;
use ferrisflow_client::{RunOutcome, format};
use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, button::{Button, ButtonVariants as _}, v_flex};
use gpui_kit::{AnyElement, Context, IntoElement, ParentElement as _, SharedString, Styled as _, div};

/// Whether a step's status counts as a success.
pub(super) fn step_succeeded(status: &str) -> bool {
    matches!(status, "succeeded" | "success" | "running")
}

impl WorkflowEditor {
    /// The list of steps, with the chosen step's input and output below it.
    pub(super) fn render_steps(&self, run: &RunOutcome, cx: &Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        if run.logs.is_empty() {
            return div().text_sm().text_color(muted).child("This run recorded no steps.").into_any_element();
        }
        let selected = self.selected_step.filter(|index| *index < run.logs.len());
        let mut list = v_flex().gap_1();
        for (index, step) in run.logs.iter().enumerate() {
            let icon = if step_succeeded(&step.status) { IconName::CircleCheck } else { IconName::CircleX };
            let detail = format!("{} · {}", step.status, format::duration(step.duration_ms.unwrap_or_default()));
            let button = Button::new(SharedString::from(format!("step-{index}")))
                .ghost()
                .icon(icon)
                .label(step.name.clone())
                .tooltip(detail)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.selected_step = Some(index);
                    cx.notify();
                }));
            list = list.child(if selected == Some(index) { button.outline() } else { button });
        }
        let mut column = v_flex().gap_2().child(list);
        if let Some(step) = selected.map(|index| &run.logs[index]) {
            column = column
                .child(step_detail("Input", step.input_json.as_deref(), cx))
                .child(step_detail("Output", step.output_json.as_deref(), cx));
        }
        column.into_any_element()
    }
}

fn step_detail(title: &'static str, text: Option<&str>, cx: &Context<WorkflowEditor>) -> AnyElement {
    v_flex()
        .gap_1()
        .child(div().text_sm().text_color(cx.theme().muted_foreground).child(title))
        .child(
            div()
                .p_2()
                .rounded_md()
                .bg(cx.theme().muted)
                .font_family(cx.theme().mono_font_family.clone())
                .text_sm()
                .child(text.unwrap_or("Nothing recorded.").to_owned()),
        )
        .into_any_element()
}
