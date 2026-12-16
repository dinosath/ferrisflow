//! Execution history, with step details in a sheet.

use crate::{
    nav::{Navigate, Route},
    parts,
};
use ferrisflow_client::{Remote, format};
use ferrisflow_client::{Backend, Execution, ListQuery};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AppContext as _, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Subscription, Task, Window, div,
    component::{
        ActiveTheme as _, IndexPath, Sizable as _, WindowExt as _,
        alert::Alert,
        button::{Button, ButtonVariants as _},
        empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle},
        h_flex,
        input::{Input, InputEvent, InputState, Textarea, TextareaState},
        select::{Select, SelectEvent, SelectItem, SelectState},
        scroll::ScrollableElement as _,
        skeleton::Skeleton,
        table::{Table, TableBody, TableCell, TableHead, TableHeader, TableRow},
        v_flex,
    },
};
use std::rc::Rc;

/// One entry of a filter drop-down. `value` is "" for "all".
#[derive(Clone)]
struct Choice {
    value: SharedString,
    title: SharedString,
}

impl Choice {
    fn new(value: impl Into<SharedString>, title: impl Into<SharedString>) -> Self {
        Self { value: value.into(), title: title.into() }
    }
}

impl SelectItem for Choice {
    type Value = SharedString;

    fn title(&self) -> SharedString {
        self.title.clone()
    }

    fn value(&self) -> &Self::Value {
        &self.value
    }
}

type ChoiceState = Entity<SelectState<Vec<Choice>>>;

pub struct ExecutionList {
    backend: Rc<dyn Backend>,
    executions: Remote<Vec<Execution>>,
    search: Entity<InputState>,
    started_after: Entity<InputState>,
    status: ChoiceState,
    workflow: ChoiceState,
    /// An execution to open as soon as the list has loaded (from a link).
    open_on_load: Option<String>,
    _load: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<Navigate> for ExecutionList {}

impl ExecutionList {
    pub fn new(
        backend: Rc<dyn Backend>, open_on_load: Option<String>, window: &mut Window, cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search executions"));
        let started_after = cx.new(|cx| InputState::new(window, cx).placeholder("Started after, e.g. 2026-12-01"));
        let status = cx.new(|cx| {
            SelectState::new(
                vec![
                    Choice::new("", "All statuses"),
                    Choice::new("succeeded", "Succeeded"),
                    Choice::new("failed", "Failed"),
                    Choice::new("running", "Running"),
                ],
                Some(IndexPath::default()),
                window,
                cx,
            )
        });
        let workflow = cx.new(|cx| {
            SelectState::new(vec![Choice::new("", "All workflows")], Some(IndexPath::default()), window, cx)
        });
        let refilter = |cx: &mut Context<Self>| cx.notify();
        let subscriptions = vec![
            cx.subscribe_in(&search, window, move |_, _, _: &InputEvent, _, cx| refilter(cx)),
            cx.subscribe_in(&started_after, window, move |_, _, _: &InputEvent, _, cx| refilter(cx)),
            cx.subscribe_in(&status, window, move |_, _, _: &SelectEvent<Vec<Choice>>, _, cx| refilter(cx)),
            cx.subscribe_in(&workflow, window, move |_, _, _: &SelectEvent<Vec<Choice>>, _, cx| refilter(cx)),
        ];
        let mut this = Self {
            backend,
            executions: Remote::default(),
            search,
            started_after,
            status,
            workflow,
            open_on_load,
            _load: None,
            _subscriptions: subscriptions,
        };
        this.reload(window, cx);
        this
    }

    /// Executions that match every filter.
    fn visible<'a>(&self, executions: &'a [Execution], cx: &Context<Self>) -> Vec<&'a Execution> {
        let needle = self.search.read(cx).value().trim().to_lowercase();
        let status = self.status.read(cx).selected_value().cloned().unwrap_or_default();
        let workflow = self.workflow.read(cx).selected_value().cloned().unwrap_or_default();
        let after = self.started_after.read(cx).value().trim().to_owned();
        executions
            .iter()
            .filter(|execution| {
                (needle.is_empty()
                    || execution.execution_id.to_lowercase().contains(&needle)
                    || execution.workflow_name.to_lowercase().contains(&needle)
                    || execution.error.as_deref().is_some_and(|error| error.to_lowercase().contains(&needle)))
                    && (status.is_empty() || execution.status == status.as_ref())
                    && (workflow.is_empty()
                        || execution.workflow_id.is_some_and(|id| id.to_string() == workflow.as_ref()))
                    && (after.is_empty() || execution.started_at.get(..10).is_some_and(|date| date >= after.as_str()))
            })
            .collect()
    }

    fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let revision = self.executions.begin();
        let backend = self.backend.clone();
        self._load = Some(cx.spawn_in(window, async move |this, cx| {
            let result = backend.executions().await;
            let workflows = backend
                .list_workflows(&ListQuery { page_size: 100, sort: Some("name".into()), ..ListQuery::default() })
                .await
                .map(|page| page.items)
                .unwrap_or_default();
            this.update_in(cx, |this, window, cx| {
                this.workflow.update(cx, |state, cx| {
                    let mut choices = vec![Choice::new("", "All workflows")];
                    choices.extend(workflows.iter().map(|workflow| Choice::new(workflow.id.to_string(), workflow.name.clone())));
                    state.set_items(choices, window, cx);
                });
                if let (Some(wanted), Ok(executions)) = (this.open_on_load.take(), &result) {
                    if let Some(execution) = executions.iter().find(|execution| execution.execution_id == wanted).cloned() {
                        this.show_details(&execution, window, cx);
                    }
                }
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
                        .child(TableHead::new().w_32().child("Execution"))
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
                    .child(TableCell::new().w_32().text_color(cx.theme().muted_foreground).child(format!("#{}", execution.execution_id)))
                    .child(TableCell::new().child(match execution.workflow_id {
                        Some(workflow_id) => Button::new(("execution-workflow", execution.id as usize))
                            .link()
                            .label(execution.workflow_name.clone())
                            .on_click(cx.listener(move |_, _, _, cx| cx.emit(Navigate(Route::WorkflowEdit(workflow_id)))))
                            .into_any_element(),
                        None => div().child(execution.workflow_name.clone()).into_any_element(),
                    }))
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
            parts::load_error("executions-error", message.to_owned().into(), cx.listener(|this, _, window, cx| this.reload(window, cx)))
                .into_any_element()
        } else if let Some(all) = self.executions.value() {
            let executions = self.visible(all, cx);
            if all.is_empty() {
                Empty::new()
                    .header(
                        EmptyHeader::new()
                            .title(EmptyTitle::new().child("No executions yet"))
                            .description(EmptyDescription::new().child("Run a workflow and its history appears here.")),
                    )
                    .into_any_element()
            } else {
                if executions.is_empty() {
                    Empty::new()
                        .header(
                            EmptyHeader::new()
                                .title(EmptyTitle::new().child("No matching executions"))
                                .description(EmptyDescription::new().child("Change or clear the filters to see more.")),
                        )
                        .into_any_element()
                } else {
                    let owned: Vec<Execution> = executions.into_iter().cloned().collect();
                    self.render_table(&owned, cx).into_any_element()
                }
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
                    .on_click(cx.listener(|this, _, window, cx| this.reload(window, cx))),
                cx,
            ))
            .child(
                h_flex()
                    .gap_2()
                    .px_6()
                    .pt_4()
                    .child(div().flex_1().child(Input::new(&self.search)))
                    .child(div().w_56().child(Select::new(&self.workflow).menu_width(gpui_kit::rems(24.))))
                    .child(div().w_40().child(Select::new(&self.status)))
                    .child(div().w_64().child(Input::new(&self.started_after))),
            )
            .child(v_flex().id("executions-body").flex_1().min_h_0().overflow_y_scrollbar().p_6().child(body))
    }
}
