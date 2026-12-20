//! A saved workflow, read-only: its record and the definition as stored.

use crate::{
    nav::{Navigate, Route},
    parts,
};
use ferrisflow_client::{Backend, Remote, Workflow, format};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AppContext as _, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Styled as _, Window, div,
    component::{
        ActiveTheme as _, WindowExt as _,
        button::{Button, ButtonVariants as _},
        h_flex,
        input::{Textarea, TextareaState},
        notification::NotificationType,
        scroll::ScrollableElement as _,
        spinner::Spinner,
        v_flex,
    },
};
use std::rc::Rc;

pub struct WorkflowDetail {
    backend: Rc<dyn Backend>,
    id: i32,
    workflow: Remote<Workflow>,
    definition: Entity<TextareaState>,
    deleting: bool,
}

impl EventEmitter<Navigate> for WorkflowDetail {}

impl WorkflowDetail {
    pub fn new(backend: Rc<dyn Backend>, id: i32, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let definition = cx.new(|cx| TextareaState::new(window, cx).rows(20));
        let mut this = Self { backend, id, workflow: Remote::default(), definition, deleting: false };
        this.load(window, cx);
        this
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let revision = self.workflow.begin();
        let (backend, id) = (self.backend.clone(), self.id);
        cx.spawn_in(window, async move |this, cx| {
            let result = backend.workflow(id).await;
            this.update_in(cx, |this, window, cx| {
                if let Ok(workflow) = &result {
                    let text = format::pretty_json(&workflow.definition_json);
                    this.definition.update(cx, |state, cx| state.set_value(text, window, cx));
                }
                this.workflow.finish(revision, result);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn confirm_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(workflow) = self.workflow.value() else { return };
        let name = workflow.name.clone();
        let detail = cx.entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let detail = detail.clone();
            alert
                .title(format!("Delete “{name}”?"))
                .description("Its execution history stays, but the workflow can’t be recovered.")
                .confirm()
                .ok_text("Delete")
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
}

impl Render for WorkflowDetail {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let id = self.id;
        let back = Button::new("back-to-workflows")
            .ghost()
            .icon(IconName::ArrowLeft)
            .label("Workflows")
            .on_click(cx.listener(|_, _, _, cx| cx.emit(Navigate(Route::Workflows))));
        let (title, actions) = match self.workflow.value() {
            Some(workflow) => (
                workflow.name.clone(),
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
            None => ("Workflow".to_owned(), h_flex().child(back)),
        };
        let body = if self.workflow.is_first_load() {
            v_flex().child(Spinner::new()).into_any_element()
        } else if let (Some(message), None) = (self.workflow.error(), self.workflow.value()) {
            parts::load_error("detail-error", message.to_owned().into(), cx.listener(|this, _, window, cx| this.load(window, cx)))
                .into_any_element()
        } else if let Some(workflow) = self.workflow.value() {
            let theme = cx.theme();
            let row = |label: &'static str, value: String| {
                h_flex()
                    .justify_between()
                    .gap_4()
                    .child(div().text_color(theme.muted_foreground).child(label))
                    .child(value)
            };
            v_flex()
                .gap_6()
                .when_some(workflow.description.clone(), |column, description| {
                    column.child(div().text_color(theme.muted_foreground).child(description))
                })
                .child(
                    h_flex()
                        .gap_6()
                        .items_start()
                        .child(
                            v_flex()
                                .w_80()
                                .gap_2()
                                .p_4()
                                .rounded(theme.radius)
                                .border_1()
                                .border_color(theme.border)
                                .child(div().font_weight(gpui_kit::FontWeight::SEMIBOLD).child("Registry record"))
                                .child(row("Workflow ID", format!("#{}", workflow.id)))
                                .child(row("Version", format!("v{}", workflow.version)))
                                .child(row("Created", format::timestamp(&workflow.created_at)))
                                .child(row("Last updated", format::timestamp(&workflow.last_updated)))
                                .child(row("Status", if workflow.active { "Active".into() } else { "Inactive".into() })),
                        )
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_2()
                                .child(div().font_weight(gpui_kit::FontWeight::SEMIBOLD).child("OWS definition"))
                                .child(
                                    div()
                                        .text_sm()
                                        .text_color(theme.muted_foreground)
                                        .child("The normalized document stored by the REST API."),
                                )
                                .child(Textarea::new(&self.definition).readonly(true).aria_label("Workflow definition")),
                        ),
                )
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
