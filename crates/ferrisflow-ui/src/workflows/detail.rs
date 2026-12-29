//! A saved workflow: when it runs, what it does, its recent runs, and its definition as stored.

use crate::{
    nav::{Navigate, Route},
    parts,
    run_view::bead_colour,
    status_bead::status_bead,
};
use super::history::{Restored, WorkflowHistory};
use ferrisflow_client::{Backend, Execution, NextRuns, Remote, Workflow, format, runs};
use gpui_kit::assets::IconName;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Styled as _, Subscription, Window, div, px,
    component::{
        ActiveTheme as _, Sizable as _, WindowExt as _,
        button::{Button, ButtonVariant, ButtonVariants as _},
        h_flex,
        input::{Textarea, TextareaState},
        notification::NotificationType,
        scroll::ScrollableElement as _,
        spinner::Spinner,
        v_flex,
    },
};
use std::rc::Rc;

/// The tabs of a workflow, in the order they are shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tab {
    Overview,
    Steps,
    Runs,
    History,
    Definition,
}

const TABS: [(Tab, &str); 5] = [
    (Tab::Overview, "Overview"),
    (Tab::Steps, "Steps"),
    (Tab::Runs, "Runs"),
    (Tab::History, "History"),
    (Tab::Definition, "Definition"),
];

/// How many recent runs the strip on Overview shows.
const STRIP: usize = 14;

pub struct WorkflowDetail {
    backend: Rc<dyn Backend>,
    id: i32,
    workflow: Remote<Workflow>,
    next: Remote<NextRuns>,
    runs: Remote<Vec<Execution>>,
    definition: Entity<TextareaState>,
    deleting: bool,
    tab: Tab,
    history: Entity<WorkflowHistory>,
    _restored: Subscription,
}

impl EventEmitter<Navigate> for WorkflowDetail {}

impl WorkflowDetail {
    pub fn new(backend: Rc<dyn Backend>, id: i32, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let definition = cx.new(|cx| TextareaState::new(window, cx).rows(20));
        let history = cx.new(|cx| WorkflowHistory::new(backend.clone(), id, cx));
        // A restore changes everything on this page, the schedule included.
        let restored = cx.subscribe_in(&history, window, |this, _, _: &Restored, window, cx| this.load(window, cx));
        let mut this = Self {
            backend,
            id,
            workflow: Remote::default(),
            next: Remote::default(),
            runs: Remote::default(),
            definition,
            deleting: false,
            tab: Tab::Overview,
            history,
            _restored: restored,
        };
        this.load(window, cx);
        this
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let revision = self.workflow.begin();
        let next_revision = self.next.begin();
        let runs_revision = self.runs.begin();
        let (backend, id) = (self.backend.clone(), self.id);
        cx.spawn_in(window, async move |this, cx| {
            let workflow = backend.workflow(id).await;
            let next = backend.next_runs(id, 5).await;
            let runs = backend
                .executions()
                .await
                .map(|all| all.into_iter().filter(|run| run.workflow_id == Some(id)).collect::<Vec<_>>());
            this.update_in(cx, |this, window, cx| {
                if let Ok(workflow) = &workflow {
                    let text = format::pretty_json(&workflow.definition_json);
                    this.definition.update(cx, |state, cx| state.set_value(text, window, cx));
                }
                this.workflow.finish(revision, workflow);
                this.next.finish(next_revision, next);
                this.runs.finish(runs_revision, runs);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn confirm_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(workflow) = self.workflow.value() else { return };
        let name = runs::display_name(&workflow.definition_json, &workflow.name);
        let detail = cx.entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let detail = detail.clone();
            alert
                .title(format!("Delete “{name}”?"))
                .description("You can recover it later from Deleted workflows. Its runs stay.")
                .confirm()
                .ok_text("Delete")
                .ok_variant(ButtonVariant::Danger)
                .show_cancel(true)
                .on_ok(move |_, window, cx| {
                    detail.update(cx, |detail, cx| detail.delete(window, cx));
                    true
                })
        });
    }

    fn delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.deleting = true;
        cx.notify();
        let (backend, id) = (self.backend.clone(), self.id);
        cx.spawn_in(window, async move |this, cx| {
            let result = backend.delete_workflow(id).await;
            this.update_in(cx, |this, window, cx| {
                this.deleting = false;
                match result {
                    Ok(()) => cx.emit(Navigate(Route::Workflows)),
                    Err(error) => {
                        window.push_notification((NotificationType::Error, error.message().to_owned()), cx)
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn tab_row(&self, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex().gap_1().children(TABS.iter().map(|(tab, label)| {
            let tab = *tab;
            let button = Button::new(*label)
                .small()
                .label(*label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.tab = tab;
                    cx.notify();
                }));
            if self.tab == tab { button.outline() } else { button.ghost() }
        }))
    }

    fn overview(&self, workflow: &Workflow, cx: &App) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let steps = runs::steps_of(&workflow.definition_json);
        let when = match self.next.value() {
            Some(next) => trigger_sentence(next),
            None => "Checking the schedule…".to_owned(),
        };
        let upcoming: Vec<String> = self
            .next
            .value()
            .map(|next| next.at.iter().map(|at| format::timestamp(at)).collect())
            .unwrap_or_default();
        let mut when_column = v_flex().gap_1().child(div().child(when.clone()).test_text(when));
        for time in upcoming {
            when_column = when_column.child(div().text_sm().text_color(muted).child(time.clone()).test_text(time));
        }
        let mut step_column = v_flex().gap_1();
        if steps.is_empty() {
            step_column = step_column.child(div().text_sm().text_color(muted).child("This workflow has no steps yet."));
        }
        for step in steps {
            step_column = step_column.child(
                h_flex()
                    .gap_2()
                    .child(div().child(step.name.clone()).test_text(step.name.clone()))
                    .child(tag(&step.kind, cx)),
            );
        }
        let recent: &[Execution] = self.runs.value().map(Vec::as_slice).unwrap_or(&[]);
        v_flex()
            .gap_6()
            .child(section("When it runs", muted, when_column))
            .child(section("What it does", muted, step_column))
            .child(section("Where results land", muted, crate::run_view::landing_block(&runs::lands_in(&workflow.definition_json), muted)))
            .child(section("Last runs", muted, strip(recent, cx)))
            .into_any_element()
    }

    fn steps(&self, workflow: &Workflow, cx: &App) -> AnyElement {
        let steps = runs::steps_of(&workflow.definition_json);
        let muted = cx.theme().muted_foreground;
        if steps.is_empty() {
            return div()
                .text_sm()
                .text_color(muted)
                .child("This workflow has no steps yet.")
                .test_text("This workflow has no steps yet.")
                .into_any_element();
        }
        v_flex()
            .gap_2()
            .children(steps.into_iter().enumerate().map(|(index, step)| {
                h_flex()
                    .id(("step", index))
                    .justify_between()
                    .p_3()
                    .rounded(cx.theme().radius)
                    .border_1()
                    .border_color(cx.theme().border)
                    .child(div().child(format!("{}. {}", index + 1, step.name)).test_text(step.name.clone()))
                    .child(tag(&step.kind, cx))
            }))
            .into_any_element()
    }

    fn runs_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(recent) = self.runs.value() else {
            return div().into_any_element();
        };
        if recent.is_empty() {
            return div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child("This workflow has not run yet.")
                .test_text("This workflow has not run yet.")
                .into_any_element();
        }
        v_flex()
            .gap_2()
            .children(recent.iter().map(|run| {
                let execution_id = run.execution_id.clone();
                h_flex()
                    .id(("run", run.id as usize))
                    .justify_between()
                    .gap_4()
                    .p_3()
                    .rounded(cx.theme().radius)
                    .border_1()
                    .border_color(cx.theme().border)
                    .child(status_bead(&run.status, cx))
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(format::timestamp(&run.started_at)),
                    )
                    .child(
                        Button::new(("open-run", run.id as usize))
                            .small()
                            .ghost()
                            .label("Open")
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(Navigate(Route::Run(execution_id.clone())))
                            })),
                    )
            }))
            .into_any_element()
    }
}

fn section(title: &'static str, muted: Hsla, content: impl IntoElement) -> impl IntoElement {
    v_flex().gap_2().child(div().text_sm().text_color(muted).child(title)).child(content)
}

/// A small tag that names a step's task kind.
fn tag(text: &str, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    div()
        .px_2()
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.border)
        .text_xs()
        .text_color(theme.muted_foreground)
        .child(text.to_owned())
}

/// The last runs as bars on one fixed scale: the longest run in the strip is full height.
fn strip(recent: &[Execution], cx: &App) -> AnyElement {
    let theme = cx.theme();
    if recent.is_empty() {
        return div().text_sm().text_color(theme.muted_foreground).child("No runs yet.").into_any_element();
    }
    let shown: Vec<&Execution> = recent.iter().take(STRIP).rev().collect();
    let longest = shown.iter().filter_map(|run| run.duration_ms).max().unwrap_or(1).max(1) as f32;
    h_flex()
        .gap_1()
        .items_end()
        .h(px(56.))
        .children(shown.into_iter().map(|run| {
            let fraction = run.duration_ms.map(|ms| (ms as f32 / longest).clamp(0.1, 1.0)).unwrap_or(0.1);
            div()
                .w(px(12.))
                .h(px(56. * fraction))
                .rounded(theme.radius)
                .bg(bead_colour(&run.status, cx))
        }))
        .into_any_element()
}

/// The workflow's schedule in plain words.
fn trigger_sentence(next: &NextRuns) -> String {
    match next.trigger.as_deref() {
        None => "Only when you run it.".to_owned(),
        Some("every") => "On a fixed interval.".to_owned(),
        Some("after") => "Again after each run finishes.".to_owned(),
        Some("cron") => "On a cron schedule.".to_owned(),
        Some(_) => "On a schedule.".to_owned(),
    }
}

impl Render for WorkflowDetail {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let id = self.id;
        let back = Button::new("back-to-workflows")
            .ghost()
            .icon(IconName::ArrowLeft)
            .label("Workflows")
            .on_click(cx.listener(|_, _, _, cx| cx.emit(Navigate(Route::Workflows))));
        let (title, plugin, actions) = match self.workflow.value() {
            Some(workflow) => (
                runs::display_name(&workflow.definition_json, &workflow.name),
                runs::plugin_of(&workflow.definition_json),
                h_flex()
                    .gap_2()
                    .child(back)
                    .child(
                        Button::new("edit-workflow")
                            .outline()
                            .icon(IconName::SquarePen)
                            .label("Edit workflow")
                            .on_click(cx.listener(move |_, _, _, cx| cx.emit(Navigate(Route::WorkflowEdit(id))))),
                    )
                    .child(
                        Button::new("delete-workflow")
                            .outline()
                            .icon(IconName::Trash)
                            .label("Delete…")
                            .loading(self.deleting)
                            .on_click(cx.listener(|this, _, window, cx| this.confirm_delete(window, cx))),
                    ),
            ),
            None => ("Workflow".to_owned(), None, h_flex().child(back)),
        };
        let body = if self.workflow.is_first_load() {
            v_flex().child(Spinner::new()).into_any_element()
        } else if let (Some(message), None) = (self.workflow.error(), self.workflow.value()) {
            parts::load_error("detail-error", message.to_owned().into(), cx.listener(|this, _, window, cx| this.load(window, cx)))
                .into_any_element()
        } else if let Some(workflow) = self.workflow.value().cloned() {
            let muted = cx.theme().muted_foreground;
            let content = match self.tab {
                Tab::Overview => self.overview(&workflow, cx),
                Tab::Steps => self.steps(&workflow, cx),
                Tab::Runs => self.runs_list(cx),
                Tab::History => self.history.clone().into_any_element(),
                Tab::Definition => v_flex()
                    .gap_2()
                    .child(div().text_sm().text_color(muted).child("The normalized document stored by the REST API."))
                    .child(Textarea::new(&self.definition).readonly(true).aria_label("Workflow definition"))
                    .into_any_element(),
            };
            v_flex()
                .gap_6()
                .when_some(plugin.clone(), |column, plugin| {
                    column.child(div().text_sm().text_color(muted).child(format!("From {plugin}")))
                })
                .when_some(workflow.description.clone(), |column, description| {
                    column.child(div().text_color(muted).child(description))
                })
                .child(self.tab_row(cx))
                .child(content)
                .into_any_element()
        } else {
            div().into_any_element()
        };
        v_flex()
            .size_full()
            .child(parts::page_header(title, actions, cx))
            .child(v_flex().id("workflow-detail-body").flex_1().min_h_0().overflow_y_scrollbar().p_6().child(body))
    }
}
