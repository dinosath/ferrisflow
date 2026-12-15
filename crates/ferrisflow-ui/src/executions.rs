//! Execution history, with step details in a sheet.

use crate::parts;
use ferrisflow_client::{Remote, format};
use ferrisflow_client::{Backend, Execution};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AppContext as _, Context, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    Styled as _, Task, Window, div,
    component::{
        ActiveTheme as _, Sizable as _, WindowExt as _,
        alert::Alert,
        button::Button,
        empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle},
        h_flex,
        input::{Textarea, TextareaState},
        scroll::ScrollableElement as _,
        skeleton::Skeleton,
        table::{Table, TableBody, TableCell, TableHead, TableHeader, TableRow},
        v_flex,
    },
};
use std::rc::Rc;

pub struct ExecutionList {
    backend: Rc<dyn Backend>,
    executions: Remote<Vec<Execution>>,
    _load: Option<Task<()>>,
}

impl ExecutionList {
    pub fn new(backend: Rc<dyn Backend>, _: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self { backend, executions: Remote::default(), _load: None };
        this.reload(cx);
        this
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let revision = self.executions.begin();
        let backend = self.backend.clone();
        self._load = Some(cx.spawn(async move |this, cx| {
            let result = backend.executions().await;
            this.update(cx, |this, cx| {
                this.executions.finish(revision, result);
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn show_details(&mut self, execution: &Execution, window: &mut Window, cx: &mut Context<Self>) {
        let read_only = |text: String, rows: usize, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| {
                let mut state = TextareaState::new(window, cx).rows(rows);
                state.set_value(text, window, cx);
                state
            })
        };
        let input = read_only(format::pretty_json(&execution.input_json), 6, window, cx);
        let output = execution
            .output_json
            .as_deref()
            .map(|text| read_only(format::pretty_json(text), 10, window, cx));
        let execution = execution.clone();
        window.open_sheet(cx, move |sheet, _, cx| {
            let muted = cx.theme().muted_foreground;
            let execution = execution.clone();
            sheet.title(execution.workflow_name.clone()).size(gpui_kit::px(520.)).child(
                v_flex()
                    .id("execution-details")
                    .overflow_y_scrollbar()
                    .gap_4()
                    .child(
                        h_flex()
                            .gap_2()
                            .child(status_icon(&execution.status))
                            .child(status_label(&execution.status))
                            .child(
                                div().text_color(muted).child(format::timestamp(&execution.started_at)),
                            ),
                    )
                    .when_some(execution.error.clone(), |column, error| {
                        column.child(Alert::error("execution-error", error).title("It failed with"))
                    })
                    .child(section("Steps", muted, steps(&execution)))
                    .child(section("Input", muted, Textarea::new(&input).readonly(true).aria_label("Input")))
                    .when_some(output.clone(), |column, output| {
                        column.child(section("Output", muted, Textarea::new(&output).readonly(true).aria_label("Output")))
                    }),
            )
        });
    }

    fn render_table(&self, executions: &[Execution], cx: &mut Context<Self>) -> impl IntoElement {
        Table::new()
            .child(
                TableHeader::new().child(
                    TableRow::new()
                        .child(TableHead::new().child("Workflow"))
                        .child(TableHead::new().w_32().child("Status"))
                        .child(TableHead::new().w_48().child("Started"))
                        .child(TableHead::new().w_32().text_right().child("Duration"))
                        .child(TableHead::new().w_32().child("")),
                ),
            )
            .child(TableBody::new().children(executions.iter().map(|execution| {
                let shown = execution.clone();
                TableRow::new()
                    .id(("execution", execution.id as usize))
                    .child(TableCell::new().child(execution.workflow_name.clone()))
                    .child(
                        TableCell::new()
                            .w_32()
                            .child(h_flex().gap_2().child(status_icon(&execution.status)).child(status_label(&execution.status))),
                    )
                    .child(
                        TableCell::new()
                            .w_48()
                            .text_color(cx.theme().muted_foreground)
                            .child(format::timestamp(&execution.started_at)),
                    )
                    .child(
                        TableCell::new()
                            .w_32()
                            .text_right()
                            .child(execution.duration_ms.map(format::duration).unwrap_or_default()),
                    )
                    .child(
                        TableCell::new().w_32().child(
                            Button::new(("execution-details-button", execution.id as usize))
                                .small()
                                .label("Details")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.show_details(&shown, window, cx)
                                })),
                        ),
                    )
            })))
    }
}

fn status_label(status: &str) -> &'static str {
    match status {
        "succeeded" => "Succeeded",
        "failed" => "Failed",
        "running" => "Running",
        _ => "Unknown",
    }
}

/// Status is shown by icon and word, never by color alone.
fn status_icon(status: &str) -> IconName {
    match status {
        "succeeded" => IconName::CircleCheck,
        "failed" => IconName::CircleX,
        _ => IconName::Clock,
    }
}

fn section(title: &'static str, muted: gpui_kit::Hsla, content: impl IntoElement) -> impl IntoElement {
    v_flex().gap_1().child(div().text_sm().text_color(muted).child(title)).child(content)
}

fn steps(execution: &Execution) -> impl IntoElement {
    if execution.logs.is_empty() {
        return div().child("No steps were recorded.").into_any_element();
    }
    v_flex()
        .gap_1()
        .children(execution.logs.iter().enumerate().map(|(index, step)| {
            h_flex()
                .id(("step", index))
                .gap_2()
                .child(status_icon(&step.status))
                .child(step.name.clone())
        }))
        .into_any_element()
}

impl Render for ExecutionList {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = if self.executions.is_first_load() {
            v_flex()
                .gap_2()
                .children((0..5usize).map(|_| Skeleton::new().h_8().w_full()))
                .into_any_element()
        } else if let (Some(message), None) = (self.executions.error(), self.executions.value()) {
            parts::load_error("executions-error", message.to_owned().into(), cx.listener(|this, _, _, cx| this.reload(cx)))
                .into_any_element()
        } else if let Some(executions) = self.executions.value() {
            if executions.is_empty() {
                Empty::new()
                    .header(
                        EmptyHeader::new()
                            .title(EmptyTitle::new().child("No executions yet"))
                            .description(EmptyDescription::new().child("Run a workflow and its history appears here.")),
                    )
                    .into_any_element()
            } else {
                self.render_table(executions, cx).into_any_element()
            }
        } else {
            div().into_any_element()
        };
        v_flex()
            .size_full()
            .child(parts::page_header(
                "Executions",
                Button::new("refresh-executions")
                    .outline()
                    .icon(IconName::RefreshCw)
                    .label("Refresh")
                    .loading(self.executions.is_loading() && self.executions.value().is_some())
                    .on_click(cx.listener(|this, _, _, cx| this.reload(cx))),
                cx,
            ))
            .child(v_flex().id("executions-body").flex_1().min_h_0().overflow_y_scrollbar().p_6().child(body))
    }
}
