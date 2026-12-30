//! Runs: every execution, filtered, with the selected run's steps beside the table.

use crate::{
    nav::{Navigate, Route},
    parts::{self, Choice, ChoiceState},
    records,
    run_view::{failure_block, timeline_block},
    status_bead::status_bead,
};
use ferrisflow_client::{Backend, Execution, ListQuery, Remote, format, runs};
use gpui_kit::assets::IconName;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::StatefulInteractiveElement as _;
use gpui_kit::{
    Action, AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, InteractiveElement as _,
    IntoElement, KeyBinding, ParentElement as _, Render, Styled as _, Subscription, Task, TextAlign, WeakEntity, Window, div, px,
    component::{
        ActiveTheme as _, IndexPath, Sizable as _,
        button::{Button, ButtonVariants as _},
        h_flex,
        input::{Input, InputEvent, InputState},
        scroll::ScrollableElement as _,
        select::{Select, SelectEvent, SelectState},
        v_flex,
    },
};
use gpui_kit_json::render::table::{RecordColumn, RecordTableSpec, RecordTableState, RowAction};
use gpui_kit_json::table::{SortValue, Wording};
use std::{collections::HashMap, rc::Rc};

/// Moves to the next run in the list (`j`).
#[derive(Clone, PartialEq, Eq, Action)]
pub struct NextRun;

/// Moves to the previous run in the list (`k`).
#[derive(Clone, PartialEq, Eq, Action)]
pub struct PreviousRun;

/// The key context of the runs table. Its keys are bound only while the table has focus.
const LIST_CONTEXT: &str = "RunList";

/// Binds `j` and `k` to move through the runs, while the runs table has focus.
pub fn bind_keys(cx: &mut gpui_kit::App) {
    cx.bind_keys([
        KeyBinding::new("j", NextRun, Some(LIST_CONTEXT)),
        KeyBinding::new("k", PreviousRun, Some(LIST_CONTEXT)),
    ]);
}

/// A run as its row shows it.
struct Run {
    execution: Execution,
    workflow: String,
}

impl Run {
    /// Whether the run failed and nobody has opened it yet, so it is pinned on Home.
    fn unseen(&self) -> bool {
        needs_acknowledgement(&self.execution)
    }
}

fn needs_acknowledgement(execution: &Execution) -> bool {
    runs::bead(&execution.status) == runs::Bead::Failed && execution.acknowledged_at.is_none()
}

pub struct ExecutionList {
    backend: Rc<dyn Backend>,
    executions: Remote<Vec<Execution>>,
    table: Entity<RecordTableState<Run>>,
    /// Display names by workflow id, so every row names a workflow the same way.
    names: HashMap<i32, String>,
    search: Entity<InputState>,
    started_after: Entity<InputState>,
    status: ChoiceState,
    workflow: ChoiceState,
    /// The selected execution's id.
    selected: Option<i32>,
    show_input: bool,
    show_output: bool,
    /// A run to select as soon as the list has loaded (from a link), by its shown id.
    open_on_load: Option<String>,
    /// The table's focus. `j` and `k` act only while it has focus, so typing in a search box
    /// is never taken for navigation.
    list_focus: FocusHandle,
    _load: Option<Task<()>>,
    _acknowledge: Option<Task<()>>,
    _run: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<Navigate> for ExecutionList {}

impl ExecutionList {
    pub fn new(
        backend: Rc<dyn Backend>, open_on_load: Option<String>, window: &mut Window, cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search runs"));
        let started_after = cx.new(|cx| InputState::new(window, cx).placeholder("Started after, e.g. 2026-12-01"));
        let status = cx.new(|cx| {
            SelectState::new(
                vec![
                    Choice::new("", "All statuses"),
                    Choice::new("succeeded", "Done"),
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
        let subscriptions = vec![
            cx.subscribe_in(&search, window, |this, _, _: &InputEvent, _, cx| this.refilter(cx)),
            cx.subscribe_in(&started_after, window, |this, _, _: &InputEvent, _, cx| this.refilter(cx)),
            cx.subscribe_in(&status, window, |this, _, _: &SelectEvent<Vec<Choice>>, _, cx| this.refilter(cx)),
            cx.subscribe_in(&workflow, window, |this, _, _: &SelectEvent<Vec<Choice>>, _, cx| this.refilter(cx)),
        ];
        let spec = table_spec(&backend, cx.weak_entity());
        let table = cx.new(|cx| RecordTableState::new(spec, window, cx));
        let mut this = Self {
            backend,
            executions: Remote::default(),
            table,
            names: HashMap::new(),
            search,
            started_after,
            status,
            workflow,
            selected: None,
            show_input: false,
            show_output: false,
            open_on_load,
            list_focus: cx.focus_handle(),
            _load: None,
            _acknowledge: None,
            _run: None,
            _subscriptions: subscriptions,
        };
        this.reload(window, cx);
        this
    }

    /// Shows the runs that match every filter.
    fn refilter(&mut self, cx: &mut Context<Self>) {
        let needle = self.search.read(cx).value().trim().to_lowercase();
        let status = self.status.read(cx).selected_value().cloned().unwrap_or_default();
        let workflow = self.workflow.read(cx).selected_value().cloned().unwrap_or_default();
        let after = self.started_after.read(cx).value().trim().to_owned();
        let matches = move |run: &Run| {
            let execution = &run.execution;
            (needle.is_empty()
                || execution.execution_id.to_lowercase().contains(&needle)
                || run.workflow.to_lowercase().contains(&needle)
                || execution.error.as_deref().is_some_and(|error| error.to_lowercase().contains(&needle)))
                && (status.is_empty() || execution.status == status.as_ref())
                && (workflow.is_empty() || execution.workflow_id.is_some_and(|id| id.to_string() == workflow.as_ref()))
                && (after.is_empty() || execution.started_at.get(..10).is_some_and(|date| date >= after.as_str()))
        };
        self.table.update(cx, |table, cx| table.set_filter(matches, cx));
        self.mark_selected(cx);
        cx.notify();
    }

    fn show_rows(&mut self, cx: &mut Context<Self>) {
        let Some(executions) = self.executions.value() else { return };
        let rows: Vec<Run> =
            executions.iter().map(|execution| Run { execution: execution.clone(), workflow: self.name_of(execution) }).collect();
        self.table.update(cx, |table, cx| table.set_rows(rows, cx));
        self.mark_selected(cx);
    }

    /// Marks the row of the run beside the table.
    fn mark_selected(&mut self, cx: &mut Context<Self>) {
        let selected = self.selected.map(|id| id.to_string());
        self.table.update(cx, |table, cx| table.set_active(selected.as_deref(), cx));
    }

    fn name_of(&self, execution: &Execution) -> String {
        execution
            .workflow_id
            .and_then(|id| self.names.get(&id).cloned())
            .unwrap_or_else(|| runs::humanize(&execution.workflow_name))
    }

    fn find(&self, id: i32) -> Option<Execution> {
        self.executions.value()?.iter().find(|execution| execution.id == id).cloned()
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
                this.names = workflows
                    .iter()
                    .map(|workflow| (workflow.id, runs::display_name(&workflow.definition_json, &workflow.name)))
                    .collect();
                this.workflow.update(cx, |state, cx| {
                    let mut choices = vec![Choice::new("", "All workflows")];
                    choices.extend(workflows.iter().map(|workflow| {
                        Choice::new(workflow.id.to_string(), runs::display_name(&workflow.definition_json, &workflow.name))
                    }));
                    state.set_items(choices, window, cx);
                });
                if let (Some(wanted), Ok(executions)) = (this.open_on_load.take(), &result) {
                    this.selected = executions.iter().find(|execution| execution.execution_id == wanted).map(|e| e.id);
                }
                if this.executions.finish(revision, result) {
                    this.show_rows(cx);
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Selects a run. Opening a failed run that nobody has opened yet acknowledges it, so it
    /// stops being pinned on Home.
    fn select(&mut self, id: i32, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = Some(id);
        self.show_input = false;
        self.show_output = false;
        self.mark_selected(cx);
        window.focus(&self.list_focus, cx);
        let needs_acknowledgement = self.find(id).is_some_and(|execution| needs_acknowledgement(&execution));
        if needs_acknowledgement {
            let backend = self.backend.clone();
            self._acknowledge = Some(cx.spawn_in(window, async move |this, cx| {
                // A refused acknowledgement leaves the run pinned, so the error is not shown here.
                backend.acknowledge_execution(id).await.ok();
                this.update_in(cx, |this, window, cx| this.reload(window, cx)).ok();
            }));
        }
        cx.notify();
    }

    /// Moves the selection `delta` rows down the visible list, stopping at the ends. With nothing
    /// selected, `j` selects the first run and `k` the last.
    fn step(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let ids: Vec<i32> = self.table.read(cx).shown(cx).iter().map(|run| run.execution.id).collect();
        let current = self.selected.and_then(|id| ids.iter().position(|&shown| shown == id));
        let Some(next) = runs::step_selection(ids.len(), current, delta) else { return };
        self.select(ids[next], window, cx);
    }

    /// Runs the workflow of an execution again with the same input, then selects the new run.
    fn run_again(&mut self, execution_id: i32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(execution) = self.find(execution_id) else { return };
        let Some(workflow_id) = execution.workflow_id else { return };
        let input = serde_json::from_str::<serde_json::Value>(&execution.input_json).ok().filter(|v| !v.is_null());
        let backend = self.backend.clone();
        self._run = Some(cx.spawn_in(window, async move |this, cx| {
            let outcome = backend.run_workflow(workflow_id, input).await;
            // A failed run opened straight away counts as opened.
            if let Ok(outcome) = &outcome {
                if runs::bead(&outcome.status) == runs::Bead::Failed {
                    if let Ok(id) = outcome.execution_id.parse::<i32>() {
                        backend.acknowledge_execution(id).await.ok();
                    }
                }
            }
            this.update_in(cx, |this, window, cx| {
                if let Ok(outcome) = &outcome {
                    this.selected = outcome.execution_id.parse::<i32>().ok();
                }
                this.reload(window, cx);
            })
            .ok();
        }));
    }

    fn inspector(&self, execution: &Execution, beside: bool, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let id = execution.id;
        let input = format::pretty_json(&execution.input_json);
        let output = execution.output_json.as_deref().map(format::pretty_json);
        let column = v_flex()
            .id("run-inspector")
            .when(beside, |column| column.w(px(380.)).flex_shrink_0())
            .when(!beside, |column| column.w_full())
            .gap_4()
            .overflow_y_scrollbar()
            .child({
                let name = self.name_of(execution);
                div().text_lg().font_weight(gpui_kit::FontWeight::SEMIBOLD).child(name.clone()).test_text(name)
            })
            .child(
                h_flex()
                    .gap_3()
                    .child(status_bead(&execution.status, cx))
                    .child(div().text_sm().text_color(muted).child(format::timestamp(&execution.started_at)))
                    .when_some(execution.duration_ms, |row, ms| {
                        row.child(div().text_sm().text_color(muted).child(format::duration(ms)))
                    }),
            )
            .when_some(runs::failure(execution), |column, failure| column.child(failure_block(&failure, cx)))
            .child(section("Steps", muted, timeline_block(&execution.logs, cx)))
            .child(self.disclosure("Input", "toggle-input", self.show_input, input, cx))
            .when_some(output, |column, output| {
                column.child(self.disclosure("Output", "toggle-output", self.show_output, output, cx))
            })
            .child(
                h_flex()
                    .gap_2()
                    .when_some(execution.workflow_id, |row, workflow_id| {
                        row.child(
                            Button::new("run-again")
                                .primary()
                                .small()
                                .label("Run again")
                                .on_click(cx.listener(move |this, _, window, cx| this.run_again(id, window, cx))),
                        )
                        .child(
                            Button::new("open-workflow")
                                .outline()
                                .small()
                                .label("Open workflow")
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.emit(Navigate(Route::WorkflowEdit(workflow_id)))
                                })),
                        )
                    }),
            );
        column.into_any_element()
    }

    /// A block that stays closed until asked for, as the plan asks for input and output.
    fn disclosure(&self, title: &'static str, id: &'static str, open: bool, text: String, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let toggle = Button::new(id)
            .ghost()
            .small()
            .label(if open { "Hide" } else { "Show" })
            .on_click(cx.listener(move |this, _, _, cx| {
                if id == "toggle-input" {
                    this.show_input = !this.show_input;
                } else {
                    this.show_output = !this.show_output;
                }
                cx.notify();
            }));
        v_flex()
            .gap_2()
            .child(
                h_flex()
                    .justify_between()
                    .child(div().text_sm().text_color(theme.muted_foreground).child(title))
                    .child(toggle),
            )
            .when(open, |column| {
                column.child(
                    div()
                        .p_3()
                        .rounded(theme.radius)
                        .bg(theme.secondary)
                        .font_family(theme.mono_font_family.clone())
                        .text_xs()
                        .child(text.clone())
                        .test_text(text),
                )
            })
            .into_any_element()
    }

}

fn table_spec(backend: &Rc<dyn Backend>, view: WeakEntity<ExecutionList>) -> RecordTableSpec<Run> {
    let acknowledge = records::each(
        "acknowledge",
        Wording { verb: "Acknowledge", done: "acknowledged", one: "run", many: "runs" },
        backend,
        view.clone(),
        |backend, run: Rc<Run>| async move { backend.acknowledge_execution(run.execution.id).await.map(|_| ()) },
        ExecutionList::reload,
    )
    .icon(IconName::Check)
    .applies(|run, _| run.unseen());
    let columns = vec![
        RecordColumn::new("run", "Run", |run: &Run| format!("#{}", run.execution.execution_id))
            .sort_by(|run| match run.execution.execution_id.parse::<f64>() {
                Ok(number) => SortValue::number(number),
                Err(_) => SortValue::text(&run.execution.execution_id),
            })
            .always_visible()
            .width(6.),
        RecordColumn::new("workflow", "Workflow", |run: &Run| run.workflow.clone()).grow().width(14.),
        RecordColumn::new("status", "Status", |run: &Run| runs::state_word(&run.execution.status))
            .width(9.)
            .cell(|run, _, cx| status_bead(&run.execution.status, cx).into_any_element()),
        RecordColumn::new("started", "Started", |run: &Run| format::timestamp(&run.execution.started_at))
            .sort_by(|run| SortValue::time(&run.execution.started_at))
            .cell(records::quiet(|run: &Run| format::timestamp(&run.execution.started_at))),
        RecordColumn::new("duration", "Duration", |run: &Run| run.execution.duration_ms.map(format::duration).unwrap_or_default())
            .sort_by(|run| run.execution.duration_ms.map_or(SortValue::Empty, |ms| SortValue::number(ms as f64)))
            .align(TextAlign::Right)
            .width(7.),
        RecordColumn::new("error", "Error", |run: &Run| run.execution.error.clone().unwrap_or_default()).width(18.).hidden(),
    ];
    let open = move |run: &Rc<Run>, window: &mut Window, cx: &mut App| {
        view.update(cx, |list, cx| list.select(run.execution.id, window, cx)).ok();
    };
    RecordTableSpec::new(
        "Runs",
        |run: &Run| run.execution.id.to_string(),
        |run| format!("run #{}", run.execution.execution_id),
        columns,
    )
    .layout(records::layout(backend, "runs"))
    .on_open(open.clone())
    .row_action(RowAction::new("details", "Details", open).primary())
    .row_action(RowAction::from_bulk(acknowledge.clone()))
    .bulk_action(acknowledge)
}

fn section(title: &'static str, muted: gpui_kit::Hsla, content: impl IntoElement) -> impl IntoElement {
    v_flex().gap_2().child(div().text_sm().text_color(muted).child(title)).child(content)
}

impl Render for ExecutionList {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let beside = crate::nav::inspector_beside(f32::from(window.viewport_size().width));
        let table =
            records::table(&self.table, &self.executions, "executions-error", cx.listener(|this, _, window, cx| this.reload(window, cx)))
                .empty(records::nothing_yet("No runs yet", "Run a workflow and its history appears here.", None));
        let (shown, all) = (self.table.read(cx).shown(cx).len(), self.table.read(cx).len(cx));
        let count = match (shown == all, all) {
            (true, 1) => "1 run".to_owned(),
            (true, _) => format!("{all} runs"),
            (false, _) => format!("{shown} of {all} runs"),
        };
        let table = if all > 0 { table.filter(records::count(count, cx)) } else { table };
        // Below a short table, the details of a run are still in view.
        let table = if beside || self.selected.is_none() { table } else { table.max_rows(6) };
        let selected = self.selected.and_then(|id| self.find(id));
        let inspector = selected.map(|execution| self.inspector(&execution, beside, cx));
        v_flex()
            .size_full()
            .child(parts::page_header(
                "Runs",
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
                    .flex_wrap()
                    .gap_2()
                    .px_6()
                    .pt_4()
                    .child(div().flex_1().min_w_40().child(Input::new(&self.search)))
                    .child(div().w_56().child(Select::new(&self.workflow).menu_width(gpui_kit::rems(24.))))
                    .child(div().w_40().child(Select::new(&self.status)))
                    .child(div().w_64().child(Input::new(&self.started_after))),
            )
            .child(
                div()
                    .id("executions-body")
                    .flex()
                    .when(!beside, |body| body.flex_col().overflow_y_scroll())
                    .flex_1()
                    .min_h_0()
                    .gap_6()
                    .p_6()
                    .child(
                        v_flex()
                            .id("executions-table")
                            .key_context(LIST_CONTEXT)
                            .track_focus(&self.list_focus)
                            .when(beside, |table| table.flex_1().min_h_0())
                            .min_w_0()
                            .on_action(cx.listener(|this, _: &NextRun, window, cx| this.step(1, window, cx)))
                            .on_action(cx.listener(|this, _: &PreviousRun, window, cx| this.step(-1, window, cx)))
                            .child(table),
                    )
                    .when_some(inspector, |row, inspector| row.child(inspector)),
            )
    }
}
