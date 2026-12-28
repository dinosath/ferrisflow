//! A workflow's history: what changed when, what an earlier revision looked like, and putting one back.

use crate::parts;
use ferrisflow_client::{Backend, Remote, WorkflowRevision, format, history};
use gpui_kit::base::TestTextExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AppContext as _, Context, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    Styled as _, Window, div,
    component::{
        ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _,
        button::{Button, ButtonVariants as _},
        h_flex,
        input::{Textarea, TextareaState},
        notification::NotificationType,
        spinner::Spinner,
        v_flex,
    },
};
use std::rc::Rc;

/// An earlier revision was put back, so what the page around this list shows is out of date.
pub struct Restored;

pub struct WorkflowHistory {
    backend: Rc<dyn Backend>,
    id: i32,
    revisions: Remote<Vec<WorkflowRevision>>,
    /// Whether a restore is under way, so that a second one cannot start.
    restoring: bool,
}

impl EventEmitter<Restored> for WorkflowHistory {}

impl WorkflowHistory {
    pub fn new(backend: Rc<dyn Backend>, id: i32, cx: &mut Context<Self>) -> Self {
        let mut this = Self { backend, id, revisions: Remote::default(), restoring: false };
        this.load(cx);
        this
    }

    pub fn load(&mut self, cx: &mut Context<Self>) {
        let request = self.revisions.begin();
        let (backend, id) = (self.backend.clone(), self.id);
        cx.spawn(async move |this, cx| {
            let result = backend.workflow_revisions(id).await;
            this.update(cx, |this, cx| {
                this.revisions.finish(request, result);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Show the definition a revision holds.
    fn view(&mut self, revision: i32, window: &mut Window, cx: &mut Context<Self>) {
        let (backend, id) = (self.backend.clone(), self.id);
        cx.spawn_in(window, async move |this, cx| {
            let loaded = backend.workflow_revision(id, revision).await;
            this.update_in(cx, |_, window, cx| match loaded {
                Ok(loaded) => {
                    let text = format::pretty_json(loaded.definition_json.as_deref().unwrap_or_default());
                    let definition = cx.new(|cx| {
                        let mut state = TextareaState::new(window, cx).rows(20);
                        state.set_value(text, window, cx);
                        state
                    });
                    let name = loaded.name;
                    window.open_dialog(cx, move |dialog, _, cx| {
                        dialog
                            .title(format!("Revision {revision}"))
                            .w(gpui_kit::px(640.))
                            .child(
                                v_flex()
                                    .gap_2()
                                    .child(div().text_color(cx.theme().muted_foreground).child(name.clone()))
                                    .child(Textarea::new(&definition).readonly(true).aria_label("Revision definition")),
                            )
                            .footer(div())
                    });
                }
                Err(error) => window.push_notification((NotificationType::Error, error.message().to_owned()), cx),
            })
            .ok();
        })
        .detach();
    }

    fn confirm_restore(&mut self, revision: i32, window: &mut Window, cx: &mut Context<Self>) {
        let history = cx.entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let history = history.clone();
            alert
                .title(format!("Restore revision {revision}?"))
                .description(
                    "The workflow’s name, description and definition go back to this revision. What it is now \
                     stays in the history, and whether it runs by itself doesn’t change.",
                )
                .confirm()
                .ok_text("Restore")
                .show_cancel(true)
                .on_ok(move |_, window, cx| {
                    history.update(cx, |history, cx| history.restore(revision, window, cx));
                    true
                })
        });
    }

    fn restore(&mut self, revision: i32, window: &mut Window, cx: &mut Context<Self>) {
        if self.restoring {
            return;
        }
        self.restoring = true;
        cx.notify();
        let (backend, id) = (self.backend.clone(), self.id);
        cx.spawn_in(window, async move |this, cx| {
            let result = backend.restore_workflow_revision(id, revision).await;
            this.update_in(cx, |this, window, cx| {
                this.restoring = false;
                match result {
                    Ok(_) => {
                        window.push_notification((NotificationType::Success, format!("Restored revision {revision}.")), cx);
                        cx.emit(Restored);
                        this.load(cx);
                    }
                    Err(error) => window.push_notification(
                        (NotificationType::Error, format!("Couldn’t restore. {}", error.message())),
                        cx,
                    ),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn render_row(&self, entry: &WorkflowRevision, current: bool, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let revision = entry.revision;
        let title = format!("Revision {revision}");
        let label = history::change_label(entry);
        h_flex()
            .id(("revision", revision as usize))
            .justify_between()
            .gap_4()
            .p_3()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .child(
                v_flex()
                    .child(
                        h_flex()
                            .gap_2()
                            .child(div().child(title.clone()).test_text(title))
                            .child(div().text_sm().text_color(muted).child(label.clone()).test_text(label)),
                    )
                    .when_some(history::changed_summary(entry), |column, summary| {
                        column.child(div().text_sm().text_color(muted).child(summary.clone()).test_text(summary))
                    })
                    .child(div().text_sm().text_color(muted).child(format::timestamp(&entry.recorded_at))),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new(("view-revision", revision as usize))
                            .small()
                            .ghost()
                            .label("View")
                            .on_click(cx.listener(move |this, _, window, cx| this.view(revision, window, cx))),
                    )
                    .when(!current, |row| {
                        row.child(
                            Button::new(("restore-revision", revision as usize))
                                .small()
                                .outline()
                                .label("Restore…")
                                .disabled(self.restoring)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.confirm_restore(revision, window, cx)
                                })),
                        )
                    })
                    .when(current, |row| {
                        row.child(div().text_sm().text_color(muted).child("Current").test_text("Current"))
                    }),
            )
            .into_any_element()
    }
}

impl Render for WorkflowHistory {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let (Some(message), None) = (self.revisions.error(), self.revisions.value()) {
            return parts::load_error("history-error", message.to_owned().into(), cx.listener(|this, _, _, cx| this.load(cx)))
                .into_any_element();
        }
        let Some(revisions) = self.revisions.value() else {
            return Spinner::new().into_any_element();
        };
        v_flex()
            .gap_2()
            .children(revisions.iter().enumerate().map(|(index, entry)| self.render_row(entry, index == 0, cx)))
            .into_any_element()
    }
}
