//! Opens a page in the editor that fits it: a standalone page in the builder, a view of a content type
//! in the view editor.

use super::{PageBuilder, Resources, UseSource};
use crate::nav::Navigate;
use crate::page_editor::{BlankPage, PageEditor};
use crate::parts;
use ferrisflow_client::page_document as pd;
use ferrisflow_client::{Backend, page_inspector, page_migration};
use gpui_kit::component::{skeleton::Skeleton, v_flex};
use gpui_kit::{
    AppContext as _, Context, Entity, EventEmitter, IntoElement, ParentElement as _, Render, SharedString, Styled as _,
    Subscription, Window, div,
};
use gpui_kit_json::PageDocument;
use serde_json::Value;
use std::rc::Rc;

enum Body {
    Loading,
    Failed(SharedString),
    Build(Entity<PageBuilder>),
    View(Entity<PageEditor>),
}

pub struct PageEditing {
    backend: Rc<dyn Backend>,
    record_id: Option<i32>,
    /// Loads beside the page, and stays when the other editor opens.
    resources: Entity<Resources>,
    body: Body,
    subscriptions: Vec<Subscription>,
}

impl EventEmitter<Navigate> for PageEditing {}

/// What a stored document opens in.
enum Opened {
    Page(PageDocument),
    View,
}

fn open(doc: Value) -> Result<Opened, String> {
    if PageDocument::is_page(&doc) {
        // Whatever does not fit together is shown in the builder, where it can be put right.
        return PageDocument::draft(doc).map(Opened::Page).map_err(|error| error.to_string());
    }
    Ok(page_migration::read_page(doc).map_or(Opened::View, Opened::Page))
}

impl PageEditing {
    pub fn new(backend: Rc<dyn Backend>, record_id: Option<i32>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let resources = cx.new(|cx| Resources::new(backend.clone(), cx));
        let mut this = Self { backend, record_id, resources, body: Body::Loading, subscriptions: Vec::new() };
        match record_id {
            Some(id) => this.load(id, window, cx),
            None => this.build(page_inspector::blank_page(), window, cx),
        }
        this
    }

    fn load(&mut self, id: i32, window: &mut Window, cx: &mut Context<Self>) {
        self.body = Body::Loading;
        cx.notify();
        let backend = self.backend.clone();
        cx.spawn_in(window, async move |this, cx| {
            let doc = backend.content_view_document(id).await.map_err(|error| error.message().to_owned());
            this.update_in(cx, |this, window, cx| match doc.and_then(open) {
                Ok(Opened::Page(page)) => this.build(page, window, cx),
                Ok(Opened::View) => this.edit_view(None, window, cx),
                Err(message) => {
                    this.body = Body::Failed(message.into());
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn build(&mut self, page: PageDocument, window: &mut Window, cx: &mut Context<Self>) {
        let stored = self.record_id.map(|_| {
            let source = page.host.get("source").and_then(Value::as_str).unwrap_or(pd::PAGE_TYPE);
            (source.to_owned(), page.id.to_string())
        });
        let (backend, resources) = (self.backend.clone(), self.resources.clone());
        let builder = cx.new(|cx| PageBuilder::new(backend, page, stored, resources, window, cx));
        self.subscriptions = vec![
            cx.subscribe(&builder, |_, _, event: &Navigate, cx| cx.emit(Navigate(event.0.clone()))),
            cx.subscribe_in(&builder, window, |this, _, event: &UseSource, window, cx| {
                let types = &this.resources.read(cx).content_types;
                let view = types.iter().find(|kind| kind["uid"].as_str() == Some(event.0.as_str())).map(pd::default_view);
                if view.is_some() {
                    this.edit_view(view, window, cx);
                }
            }),
        ];
        self.body = Body::Build(builder);
        cx.notify();
    }

    fn edit_view(&mut self, new: Option<Value>, window: &mut Window, cx: &mut Context<Self>) {
        let (backend, id) = (self.backend.clone(), self.record_id);
        let editor = cx.new(|cx| match new {
            Some(doc) => PageEditor::starting_with(backend, doc, window, cx),
            None => PageEditor::new(backend, id, window, cx),
        });
        self.subscriptions = vec![
            cx.subscribe(&editor, |_, _, event: &Navigate, cx| cx.emit(Navigate(event.0.clone()))),
            cx.subscribe_in(&editor, window, |this, _, _: &BlankPage, window, cx| {
                this.build(page_inspector::blank_page(), window, cx);
            }),
        ];
        self.body = Body::View(editor);
        cx.notify();
    }
}

impl Render for PageEditing {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let placeholder = |body| v_flex().size_full().child(parts::page_header("Edit page", div(), cx)).child(body);
        match &self.body {
            Body::Build(builder) => builder.clone().into_any_element(),
            Body::View(editor) => editor.clone().into_any_element(),
            Body::Loading => placeholder(
                v_flex().p_6().gap_2().child(Skeleton::new().h_16().w_full()).child(Skeleton::new().h_64().w_full()),
            )
            .into_any_element(),
            Body::Failed(message) => {
                let retry = cx.listener(|this, _, window, cx| {
                    if let Some(id) = this.record_id {
                        this.load(id, window, cx);
                    }
                });
                let error = parts::load_error("page-error", message.clone(), retry);
                v_flex()
                    .size_full()
                    .child(parts::page_header("Edit page", div(), cx))
                    .child(v_flex().p_6().child(error))
                    .into_any_element()
            }
        }
    }
}
