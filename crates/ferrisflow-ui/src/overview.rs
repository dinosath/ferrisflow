//! Home: what ran today, failures first, and where a first workflow comes from.

use crate::{
    executions::{NextRun, PreviousRun},
    nav::{Navigate, Route, inspector_beside},
    parts,
    run_view::{failure_block, landing_block, timeline_block},
    status_bead::status_bead,
};
use ferrisflow_client::{Backend, Execution, ListQuery, Remote, format, runs};
use gpui_kit::assets::IconName;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, Context, EventEmitter, FocusHandle, InteractiveElement as _, IntoElement, ParentElement as _, Render, Role,
    StatefulInteractiveElement as _, Styled as _, Task, TestSupportExt as _, Window, div, px,
    component::{
        ActiveTheme as _,
        Sizable as _,
        button::Button,
        h_flex,
        scroll::ScrollableElement as _,
        skeleton::Skeleton,
        v_flex,
    },
};
use std::{collections::HashMap, rc::Rc};

/// Everything Home shows, loaded together so the counts and the runs agree.
#[derive(Clone)]
struct Snapshot {
    /// How many workflows the workspace holds, bundled ones included.
    workflows: u64,
    names: HashMap<i32, String>,
    /// The tables each workflow writes to, for the inspector's "Lands in".
    lands: HashMap<i32, Vec<String>>,
    runs: Vec<Execution>,
}

pub struct Overview {
    backend: Rc<dyn Backend>,
    snapshot: Remote<Snapshot>,
    selected: Option<i32>,
    _load: Option<Task<()>>,
    _acknowledge: Option<Task<()>>,
    /// Holds focus while today's runs are in use, so `j` and `k` move through them.
    list_focus: FocusHandle,
}

impl EventEmitter<Navigate> for Overview {}

impl Overview {
    pub fn new(backend: Rc<dyn Backend>, _: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self { backend, snapshot: Remote::default(), selected: None, _load: None, _acknowledge: None, list_focus: cx.focus_handle() };
        this.reload(cx);
        this
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let revision = self.snapshot.begin();
        let backend = self.backend.clone();
        self._load = Some(cx.spawn(async move |this, cx| {
            let workflows = backend
                .list_workflows(&ListQuery {
                    page_size: 500,
                    sort: Some("last_updated".into()),
                    order: Some("desc".into()),
                    ..ListQuery::default()
                })
                .await;
            let runs = backend.executions().await;
            let result = match (workflows, runs) {
                (Ok(page), Ok(runs)) => Ok(Snapshot {
                    workflows: page.total,
                    names: page
                        .items
                        .iter()
                        .map(|workflow| (workflow.id, runs::display_name(&workflow.definition_json, &workflow.name)))
                        .collect(),
                    lands: page
                        .items
                        .iter()
                        .map(|workflow| (workflow.id, runs::lands_in(&workflow.definition_json)))
                        .collect(),
                    runs,
                }),
                (Err(error), _) | (_, Err(error)) => Err(error),
            };
            this.update(cx, |this, cx| {
                this.snapshot.finish(revision, result);
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Moves the selection `delta` runs down today's list, as `j` and `k` do in Runs. The first
    /// run counts as selected until another is picked, because that is the one shown.
    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(snapshot) = self.snapshot.value() else { return };
        let ids: Vec<i32> = runs::home_order(&snapshot.runs, &runs::today_utc()).iter().map(|run| run.id).collect();
        let current = self.selected.and_then(|id| ids.iter().position(|&shown| shown == id)).or(Some(0));
        if let Some(next) = runs::step_selection(ids.len(), current, delta) {
            self.select(ids[next], cx);
        }
    }

    /// Selects a run, and acknowledges it when it is a failure nobody has opened yet.
    fn select(&mut self, id: i32, cx: &mut Context<Self>) {
        self.selected = Some(id);
        let needs_acknowledgement = self
            .snapshot
            .value()
            .and_then(|snapshot| snapshot.runs.iter().find(|run| run.id == id))
            .is_some_and(|run| runs::bead(&run.status) == runs::Bead::Failed && run.acknowledged_at.is_none());
        if needs_acknowledgement {
            let backend = self.backend.clone();
            self._acknowledge = Some(cx.spawn(async move |this, cx| {
                // A refused acknowledgement leaves the run pinned, so the error is not shown here.
                backend.acknowledge_execution(id).await.ok();
                this.update(cx, |this, cx| this.reload(cx)).ok();
            }));
        }
        cx.notify();
    }

    fn metric(&self, label: &'static str, value: String, detail: &'static str, icon: IconName, cx: &Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        v_flex()
            .flex_1()
            .gap_1()
            .p_4()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .justify_between()
                    .child(div().text_sm().text_color(theme.muted_foreground).child(label))
                    .child(div().text_color(theme.muted_foreground).child(icon)),
            )
            .child(div().text_2xl().font_weight(gpui_kit::FontWeight::SEMIBOLD).child(value).test_text(label))
            .child(div().text_sm().text_color(theme.muted_foreground).child(detail))
    }

    fn run_row(&self, run: &Execution, snapshot: &Snapshot, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let id = run.id;
        let name = run
            .workflow_id
            .and_then(|workflow| snapshot.names.get(&workflow).cloned())
            .unwrap_or_else(|| runs::humanize(&run.workflow_name));
        let selected = self.selected == Some(id);
        h_flex()
            .id(("home-run", id as usize))
            .test_support()
            .role(Role::Button)
            .aria_label(name.clone())
            .aria_selected(selected)
            .w_full()
            .justify_between()
            .gap_4()
            .p_3()
            .rounded(theme.radius)
            .when(selected, |row| row.bg(theme.secondary))
            .on_click(cx.listener(move |this, _, window, cx| {
                window.focus(&this.list_focus, cx);
                this.select(id, cx)
            }))
            .child(
                h_flex()
                    .gap_3()
                    .min_w_0()
                    .child(status_bead(&run.status, cx))
                    .child(div().font_weight(gpui_kit::FontWeight::MEDIUM).child(name).test_text(run.workflow_name.clone())),
            )
            .child(div().text_sm().text_color(theme.muted_foreground).child(format::timestamp(&run.started_at)))
    }

    fn inspector(&self, run: &Execution, snapshot: &Snapshot, beside: bool, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let name = run
            .workflow_id
            .and_then(|workflow| snapshot.names.get(&workflow).cloned())
            .unwrap_or_else(|| runs::humanize(&run.workflow_name));
        let shown = run.clone();
        v_flex()
            .id("home-inspector")
            .when(beside, |column| column.w(px(380.)).flex_shrink_0())
            .when(!beside, |column| column.w_full())
            .gap_4()
            .overflow_y_scrollbar()
            .child(div().text_lg().font_weight(gpui_kit::FontWeight::SEMIBOLD).child(name.clone()).test_text(format!("Selected run: {name}")))
            .child(
                h_flex()
                    .gap_3()
                    .child(status_bead(&run.status, cx))
                    .child(div().text_sm().text_color(muted).child(format::timestamp(&run.started_at))),
            )
            .when_some(runs::failure(&shown), |column, failure| column.child(failure_block(&failure, cx)))
            .child(timeline_block(&run.logs, cx))
            .when_some(run.workflow_id.and_then(|id| snapshot.lands.get(&id)), |column, tables| {
                column
                    .child(div().text_sm().font_weight(gpui_kit::FontWeight::SEMIBOLD).child("Lands in"))
                    .child(landing_block(tables, muted))
            })
            .child(
                Button::new("home-open-run")
                    .outline()
                    .small()
                    .label("Open in Runs")
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(Navigate(Route::Run(shown.execution_id.clone())))
                    })),
            )
            .into_any_element()
    }

    /// The first thing a new workspace shows: three ways to start.
    fn first_run(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let starts = [
            ("Install a plugin", "Novels and content types ship with Ferrisflow. Add more from Plugins.", "start-plugin", "Browse plugins", Route::Plugins),
            ("Import a workflow", "Paste a workflow or fetch one from an HTTPS address.", "start-import", "Import", Route::Workflows),
            ("Start from blank", "Begin with an empty workflow and add steps as you go.", "start-blank", "New workflow", Route::NewWorkflow),
        ];
        v_flex()
            .gap_4()
            .child(div().text_xl().font_weight(gpui_kit::FontWeight::SEMIBOLD).child("Start with one of these"))
            .child(h_flex().gap_4().children(starts.into_iter().map(|(title, copy, id, action, route)| {
                v_flex()
                    .flex_1()
                    .gap_2()
                    .p_4()
                    .rounded(theme.radius)
                    .border_1()
                    .border_color(theme.border)
                    .child(div().font_weight(gpui_kit::FontWeight::SEMIBOLD).child(title))
                    .child(div().text_sm().text_color(theme.muted_foreground).child(copy))
                    .child(
                        Button::new(id)
                            .outline()
                            .small()
                            .label(action)
                            .on_click(cx.listener(move |_, _, _, cx| cx.emit(Navigate(route.clone())))),
                    )
            })))
            .into_any_element()
    }

    fn content(&self, snapshot: &Snapshot, beside: bool, cx: &mut Context<Self>) -> AnyElement {
        if snapshot.workflows == 0 {
            return self.first_run(cx);
        }
        let day = runs::today_utc();
        let counts = runs::today(&snapshot.runs, &day);
        let todays: Vec<Execution> = runs::home_order(&snapshot.runs, &day).into_iter().cloned().collect();
        let selected = self
            .selected
            .and_then(|id| todays.iter().find(|run| run.id == id).cloned())
            .or_else(|| todays.first().cloned());
        let list = if todays.is_empty() {
            div().text_sm().text_color(cx.theme().muted_foreground).child("Runs appear here as workflows execute.").into_any_element()
        } else {
            let mut rows = v_flex().gap_1();
            for run in &todays {
                rows = rows.child(self.run_row(run, snapshot, cx));
            }
            rows.into_any_element()
        };
        let inspector = match &selected {
            Some(run) => self.inspector(run, snapshot, beside, cx),
            None => div().text_sm().child("Pick a run to see its steps.").into_any_element(),
        };
        v_flex()
            .gap_6()
            .child(
                div()
                    .text_2xl()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child(runs::status_sentence(counts))
                    .test_text(runs::status_sentence(counts)),
            )
            .child(
                h_flex()
                    .gap_4()
                    .child(self.metric("Failed today", counts.failed.to_string(), "Open them to see why", IconName::CircleX, cx))
                    .child(self.metric("OK today", counts.succeeded.to_string(), "Finished without errors", IconName::CircleCheck, cx))
                    .child(self.metric("Workflows", snapshot.workflows.to_string(), "Saved in this workspace", IconName::Workflow, cx)),
            )
            .child(
                div()
                    .flex()
                    .when(!beside, |row| row.flex_col())
                    .gap_6()
                    .items_start()
                    .child(
                        v_flex()
                            .id("home-runs")
                            .key_context("RunList")
                            .track_focus(&self.list_focus)
                            .on_action(cx.listener(|this, _: &NextRun, _, cx| this.step(1, cx)))
                            .on_action(cx.listener(|this, _: &PreviousRun, _, cx| this.step(-1, cx)))
                            .flex_1()
                            .min_w_0()
                            .when(!beside, |column| column.w_full())
                            .gap_3()
                            .child(div().font_weight(gpui_kit::FontWeight::SEMIBOLD).child("Today's runs"))
                            .child(list),
                    )
                    .child(inspector),
            )
            .into_any_element()
    }
}

impl Render for Overview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let beside = inspector_beside(f32::from(window.viewport_size().width));
        let body = if self.snapshot.is_first_load() {
            v_flex().gap_3().children((0..3usize).map(|_| Skeleton::new().h_16().w_full())).into_any_element()
        } else if let (Some(message), None) = (self.snapshot.error(), self.snapshot.value()) {
            parts::load_error("home-error", message.to_owned().into(), cx.listener(|this, _, _, cx| this.reload(cx)))
                .into_any_element()
        } else if let Some(snapshot) = self.snapshot.value().cloned() {
            self.content(&snapshot, beside, cx)
        } else {
            div().into_any_element()
        };
        v_flex()
            .size_full()
            .child(parts::page_header(
                "Home",
                Button::new("refresh-home")
                    .outline()
                    .icon(IconName::RefreshCw)
                    .label("Refresh")
                    .loading(self.snapshot.is_loading() && self.snapshot.value().is_some())
                    .on_click(cx.listener(|this, _, _, cx| this.reload(cx))),
                cx,
            ))
            .child(v_flex().id("home-body").flex_1().min_h_0().overflow_y_scrollbar().p_6().gap_6().child(body))
    }
}
