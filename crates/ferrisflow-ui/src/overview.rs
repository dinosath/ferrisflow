//! The landing page: how many workflows there are, and what changed last.

use crate::{
    nav::{Navigate, Route},
    parts,
};
use ferrisflow_client::{Backend, ListQuery, Page, Remote, Workflow, format};
use gpui_kit::assets::IconName;
use gpui_kit::{
    Context, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    Styled as _, Task, Window, div,
    component::{
        ActiveTheme as _,
        button::{Button, ButtonVariants as _},
        empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyTitle},
        h_flex,
        scroll::ScrollableElement as _,
        skeleton::Skeleton,
        v_flex,
    },
};
use std::rc::Rc;

/// The most recent workflows shown, and the most counted for the metrics.
const RECENT: usize = 5;
const COUNTED: u64 = 100;

pub struct Overview {
    backend: Rc<dyn Backend>,
    workflows: Remote<Page<Workflow>>,
    _load: Option<Task<()>>,
}

impl EventEmitter<Navigate> for Overview {}

impl Overview {
    pub fn new(backend: Rc<dyn Backend>, _: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self { backend, workflows: Remote::default(), _load: None };
        this.reload(cx);
        this
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let revision = self.workflows.begin();
        let backend = self.backend.clone();
        self._load = Some(cx.spawn(async move |this, cx| {
            let query = ListQuery {
                page_size: COUNTED,
                sort: Some("last_updated".into()),
                order: Some("desc".into()),
                ..ListQuery::default()
            };
            let result = backend.list_workflows(&query).await;
            this.update(cx, |this, cx| {
                this.workflows.finish(revision, result);
                cx.notify();
            })
            .ok();
        }));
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
            .child(div().text_2xl().font_weight(gpui_kit::FontWeight::SEMIBOLD).child(value))
            .child(div().text_sm().text_color(theme.muted_foreground).child(detail))
    }

    fn content(&self, page: &Page<Workflow>, cx: &mut Context<Self>) -> impl IntoElement {
        let counted = &page.items;
        let active = counted.iter().filter(|workflow| workflow.active).count();
        // Totals come from the server; active/paused come from the newest workflows it returned.
        let total = page.total as usize;
        let paused = counted.len().saturating_sub(active);
        let recent: Vec<_> = counted.iter().take(RECENT).collect();
        let theme = cx.theme();
        v_flex()
            .gap_6()
            .child(
                h_flex()
                    .gap_4()
                    .child(self.metric("Total workflows", total.to_string(), "Saved in this workspace", IconName::Workflow, cx))
                    .child(self.metric("Active", active.to_string(), "Ready to run", IconName::CircleCheck, cx))
                    .child(self.metric("Paused", paused.to_string(), "Currently disabled", IconName::Clock, cx)),
            )
            .child(
                v_flex()
                    .gap_3()
                    .child(
                        h_flex()
                            .justify_between()
                            .child(
                                v_flex()
                                    .child(div().font_weight(gpui_kit::FontWeight::SEMIBOLD).child("Recent workflows"))
                                    .child(div().text_sm().text_color(theme.muted_foreground).child("The latest changes in your workspace.")),
                            )
                            .child(
                                Button::new("view-all-workflows")
                                    .ghost()
                                    .label("View all")
                                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Navigate(Route::Workflows)))),
                            ),
                    )
                    .child(if recent.is_empty() {
                        Empty::new()
                            .header(
                                EmptyHeader::new()
                                    .title(EmptyTitle::new().child("No workflows yet"))
                                    .description(EmptyDescription::new().child("Create your first workflow to start building your workspace.")),
                            )
                            .content(
                                EmptyContent::new().child(
                                    Button::new("create-first-workflow")
                                        .primary()
                                        .label("Create workflow")
                                        .on_click(cx.listener(|_, _, _, cx| cx.emit(Navigate(Route::NewWorkflow)))),
                                ),
                            )
                            .into_any_element()
                    } else {
                        v_flex()
                            .rounded(theme.radius)
                            .border_1()
                            .border_color(theme.border)
                            .children(recent.into_iter().map(|workflow| {
                                let id = workflow.id;
                                h_flex()
                                    .id(("recent-workflow", id as usize))
                                    .gap_4()
                                    .px_4()
                                    .py_3()
                                    .justify_between()
                                    .border_b_1()
                                    .border_color(theme.border)
                                    .child(
                                        v_flex()
                                            .child(workflow.name.clone())
                                            .child(div().text_sm().text_color(theme.muted_foreground).child(format!(
                                                "#{id} · v{} · {}",
                                                workflow.version,
                                                if workflow.active { "Active" } else { "Inactive" }
                                            ))),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_3()
                                            .child(div().text_sm().text_color(theme.muted_foreground).child(format::timestamp(&workflow.last_updated)))
                                            .child(
                                                Button::new(("open-recent-workflow", id as usize))
                                                    .label("Open")
                                                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(Navigate(Route::WorkflowDetail(id))))),
                                            ),
                                    )
                            }))
                            .into_any_element()
                    }),
            )
    }
}

impl Render for Overview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = if self.workflows.is_first_load() {
            v_flex().gap_2().children((0..4usize).map(|_| Skeleton::new().h_8().w_full())).into_any_element()
        } else if let (Some(message), None) = (self.workflows.error(), self.workflows.value()) {
            parts::load_error("overview-error", message.to_owned().into(), cx.listener(|this, _, _, cx| this.reload(cx)))
                .into_any_element()
        } else if let Some(page) = self.workflows.value() {
            let page = page.clone();
            self.content(&page, cx).into_any_element()
        } else {
            div().into_any_element()
        };
        v_flex()
            .size_full()
            .child(parts::page_header(
                "Overview",
                Button::new("overview-new-workflow")
                    .primary()
                    .icon(IconName::Plus)
                    .label("New workflow…")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Navigate(Route::NewWorkflow)))),
                cx,
            ))
            .child(v_flex().id("overview-body").flex_1().min_h_0().overflow_y_scrollbar().p_6().child(body))
    }
}
