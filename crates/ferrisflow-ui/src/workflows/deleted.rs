//! Deleted workflows: bring one back, or erase it for good.

use crate::{
    nav::{Navigate, Route},
    parts,
};
use ferrisflow_client::{Backend, DeletedWorkflow, Remote, format, runs};
use gpui_kit::assets::IconName;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::{
    AnyElement, Context, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _, Render, Styled as _, Window, div,
    component::{
        ActiveTheme as _, Sizable as _, WindowExt as _,
        button::{Button, ButtonVariant, ButtonVariants as _},
        empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle},
        h_flex,
        notification::NotificationType,
        scroll::ScrollableElement as _,
        spinner::Spinner,
        v_flex,
    },
};
use std::rc::Rc;

pub struct DeletedWorkflows {
    backend: Rc<dyn Backend>,
    workflows: Remote<Vec<DeletedWorkflow>>,
}

impl EventEmitter<Navigate> for DeletedWorkflows {}

impl DeletedWorkflows {
    pub fn new(backend: Rc<dyn Backend>, cx: &mut Context<Self>) -> Self {
        let mut this = Self { backend, workflows: Remote::default() };
        this.load(cx);
        this
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let request = self.workflows.begin();
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let result = backend.deleted_workflows().await;
            this.update(cx, |this, cx| {
                this.workflows.finish(request, result);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn recover(&mut self, id: i32, window: &mut Window, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = backend.recover_workflow(id).await;
            this.update_in(cx, |this, window, cx| match result {
                Ok(workflow) => {
                    window.push_notification(
                        (NotificationType::Success, format!("Recovered {}. It is switched off.", workflow.name)),
                        cx,
                    );
                    cx.emit(Navigate(Route::WorkflowDetail(id)));
                }
                Err(error) => {
                    window.push_notification(
                        (NotificationType::Error, format!("Couldn’t recover. {}", error.message())),
                        cx,
                    );
                    this.load(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn confirm_purge(&mut self, id: i32, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let page = cx.entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let page = page.clone();
            alert
                .title(format!("Delete “{name}” permanently?"))
                .description("Its history is erased too, and it can’t be recovered. Its runs stay.")
                .confirm()
                .ok_text("Delete permanently")
                .ok_variant(ButtonVariant::Danger)
                .show_cancel(true)
                .on_ok(move |_, window, cx| {
                    page.update(cx, |page, cx| page.purge(id, window, cx));
                    true
                })
        });
    }

    fn purge(&mut self, id: i32, window: &mut Window, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = backend.purge_workflow(id).await;
            this.update_in(cx, |this, window, cx| {
                if let Err(error) = result {
                    window.push_notification((NotificationType::Error, error.message().to_owned()), cx);
                }
                this.load(cx);
            })
            .ok();
        })
        .detach();
    }

    fn render_row(&self, workflow: &DeletedWorkflow, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let id = workflow.id;
        let name = runs::display_name(&workflow.definition_json, &workflow.name);
        let shown = name.clone();
        h_flex()
            .id(("deleted-workflow", id as usize))
            .justify_between()
            .gap_4()
            .p_3()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .child(
                v_flex().child(div().child(shown.clone()).test_text(shown)).child(
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(format!("Deleted {}", format::timestamp(&workflow.deleted_at))),
                ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new(("recover-workflow", id as usize))
                            .small()
                            .outline()
                            .label("Recover")
                            .on_click(cx.listener(move |this, _, window, cx| this.recover(id, window, cx))),
                    )
                    .child(
                        Button::new(("purge-workflow", id as usize))
                            .small()
                            .ghost()
                            .icon(IconName::Trash)
                            .tooltip(format!("Delete {name} permanently…"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.confirm_purge(id, name.clone(), window, cx)
                            })),
                    ),
            )
            .into_any_element()
    }
}

impl Render for DeletedWorkflows {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = if let (Some(message), None) = (self.workflows.error(), self.workflows.value()) {
            parts::load_error("deleted-error", message.to_owned().into(), cx.listener(|this, _, _, cx| this.load(cx)))
                .into_any_element()
        } else if let Some(workflows) = self.workflows.value() {
            if workflows.is_empty() {
                Empty::new()
                    .header(
                        EmptyHeader::new()
                            .title(EmptyTitle::new().child(div().child("No deleted workflows").test_text("No deleted workflows")))
                            .description(EmptyDescription::new().child("A workflow you delete can be recovered from here.")),
                    )
                    .into_any_element()
            } else {
                v_flex()
                    .gap_2()
                    .children(workflows.iter().map(|workflow| self.render_row(workflow, cx)))
                    .into_any_element()
            }
        } else {
            Spinner::new().into_any_element()
        };
        let back = Button::new("back-to-workflows")
            .ghost()
            .icon(IconName::ArrowLeft)
            .label("All workflows")
            .on_click(cx.listener(|_, _, _, cx| cx.emit(Navigate(Route::Workflows))));
        v_flex()
            .size_full()
            .child(parts::page_header("Deleted workflows", back, cx))
            .child(v_flex().id("deleted-workflows-body").flex_1().min_h_0().overflow_y_scrollbar().p_6().child(body))
    }
}
