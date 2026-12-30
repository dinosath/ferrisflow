//! A page someone opened to use it: a stored one, or one a plugin brings.

use crate::{
    nav::{Navigate, Route},
    page_editor::PageEditor,
    page_host::{BackendHost, Catalogue},
    parts,
    plugins::view::back_to_plugins,
    visitor,
};
use ferrisflow_client::{Backend, PageAddress, page_migration};
use gpui_kit::assets::IconName;
use gpui_kit::{
    AppContext as _, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Window, div,
    component::{
        button::{Button, ButtonVariants as _},
        h_flex,
        scroll::ScrollableElement as _,
        skeleton::Skeleton,
        v_flex,
    },
};
use gpui_kit_json::{NodeKind, PageDocument, WidgetRegistry, render::PageView};
use serde_json::Value;
use std::rc::Rc;
use std::sync::Arc;

enum Body {
    Loading,
    Failed(SharedString),
    Typed(Entity<PageView>),
    /// A page in the old format that could not be converted.
    Old(Entity<PageEditor>),
}

pub struct PageScreen {
    backend: Rc<dyn Backend>,
    address: PageAddress,
    /// The values of the page's parameters, from its address.
    params: Vec<String>,
    /// The document of a plugin's page, which came with the plugin.
    given: Option<Value>,
    title: SharedString,
    body: Body,
}

impl EventEmitter<Navigate> for PageScreen {}

/// Whether a page uses a widget that a plugin has to supply.
fn uses_widgets(page: &PageDocument) -> bool {
    let mut found = false;
    page.walk(&mut |node| found |= matches!(node.kind, NodeKind::Widget(_)));
    found
}

/// The widgets of every enabled plugin.
pub async fn widgets(backend: &dyn Backend) -> WidgetRegistry {
    let mut registry = WidgetRegistry::default();
    for plugin in backend.plugins().await.unwrap_or_default().iter().filter(|plugin| plugin.enabled) {
        registry.insert_all(&plugin.uid, &plugin.manifest["widgets"]);
    }
    registry
}

impl PageScreen {
    /// A stored page.
    pub fn new(
        backend: Rc<dyn Backend>, record_id: i32, params: Vec<String>, window: &mut Window, cx: &mut Context<Self>,
    ) -> Self {
        Self::open(backend, PageAddress::Stored(record_id), params, None, window, cx)
    }

    /// A page of an installed plugin.
    pub fn of_plugin(
        backend: Rc<dyn Backend>, uid: String, page: String, params: Vec<String>, doc: Value, window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::open(backend, PageAddress::Plugin { uid, page }, params, Some(doc), window, cx)
    }

    fn open(
        backend: Rc<dyn Backend>, address: PageAddress, params: Vec<String>, given: Option<Value>, window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self { backend, address, params, given, title: "Page".into(), body: Body::Loading };
        this.load(window, cx);
        this
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.body = Body::Loading;
        cx.notify();
        let (backend, address, given) = (self.backend.clone(), self.address.clone(), self.given.clone());
        let visiting = visitor::is_visiting(cx);
        cx.spawn_in(window, async move |this, cx| {
            let doc = match (given, &address) {
                (Some(doc), _) => Ok(doc),
                (None, PageAddress::Stored(id)) => backend.content_view_document(*id).await,
                (None, PageAddress::Plugin { .. }) => Ok(Value::Null),
            };
            let doc = match doc {
                Ok(doc) => doc,
                Err(error) => {
                    let message = SharedString::from(error.message().to_owned());
                    return this
                        .update(cx, |this, cx| {
                            this.body = Body::Failed(message);
                            cx.notify();
                        })
                        .unwrap_or_default();
                }
            };
            // A visitor's data comes from the server, which knows the stored page and not a converted one.
            let typed = PageDocument::is_page(&doc);
            let page = if visiting && !typed { None } else { page_migration::read_page(doc.clone()).ok() };
            let page = match page {
                Some(page) if uses_widgets(&page) && !visiting => Some(page.expanded(&widgets(&*backend).await)),
                page => page,
            };
            this.update_in(cx, |this, window, cx| match page {
                Some(page) => this.show(page, typed.then_some(address), visiting, window, cx),
                None => this.show_old(doc, window, cx),
            })
            .ok();
        })
        .detach();
    }

    fn show(
        &mut self, page: PageDocument, address: Option<PageAddress>, visiting: bool, window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.title = page.name.to_shared().into();
        let parts: Vec<&str> = self.params.iter().map(String::as_str).collect();
        let params = page.route_params(&parts);
        let screen = cx.weak_entity();
        let host = BackendHost {
            backend: self.backend.clone(),
            address,
            workflows: Catalogue::new(self.backend.clone()),
            can_run: !visiting,
            go: Rc::new(move |route, cx| {
                screen.update(cx, |_, cx| cx.emit(Navigate(route))).ok();
            }),
        };
        self.body = Body::Typed(cx.new(|cx| PageView::new(Rc::new(host), Arc::new(page), params, window, cx)));
        cx.notify();
    }

    /// Pages in the old format that cannot be converted keep the viewer they were made for.
    fn show_old(&mut self, doc: Value, window: &mut Window, cx: &mut Context<Self>) {
        let PageAddress::Stored(record_id) = self.address else {
            let problem = page_migration::read_page(doc).err().map(|error| error.to_string()).unwrap_or_default();
            self.body = Body::Failed(format!("This page can’t be shown. {problem}").into());
            return cx.notify();
        };
        let backend = self.backend.clone();
        self.body = Body::Old(cx.new(|cx| PageEditor::viewer(backend, record_id, window, cx)));
        cx.notify();
    }
}

impl Render for PageScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match &self.body {
            Body::Old(viewer) => return viewer.clone().into_any_element(),
            Body::Typed(page) => page.clone().into_any_element(),
            Body::Loading => {
                v_flex().gap_2().children((0..4usize).map(|_| Skeleton::new().h_8().w_full())).into_any_element()
            }
            Body::Failed(message) => {
                let retry = cx.listener(|this, _, window, cx| this.load(window, cx));
                parts::load_error("page-error", message.clone(), retry).into_any_element()
            }
        };
        let mut actions = h_flex().gap_2();
        if let PageAddress::Plugin { .. } = &self.address {
            actions = actions.children(back_to_plugins(cx));
        }
        if let Body::Typed(page) = &self.body {
            let page = page.clone();
            actions = actions.child(
                Button::new("refresh-page")
                    .ghost()
                    .icon(IconName::RefreshCw)
                    .label("Refresh")
                    .on_click(move |_, _, cx| page.update(cx, |page, cx| page.refresh(cx))),
            );
        }
        if let (PageAddress::Stored(id), false) = (&self.address, visitor::is_visiting(cx)) {
            let id = *id;
            actions = actions.child(
                Button::new("edit-this-page")
                    .outline()
                    .icon(IconName::SquarePen)
                    .label("Edit page")
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(Navigate(Route::PageEdit(id))))),
            );
        }
        v_flex()
            .size_full()
            .child(parts::page_header(self.title.clone(), actions, cx))
            .child(div().id("page-body").flex_1().min_h_0().p_6().overflow_y_scrollbar().child(content))
            .into_any_element()
    }
}
