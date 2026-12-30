//! The page as it is being built: every node can be selected, dragged and dropped on.

use super::Resources;
use super::drag::{Dragged, DropTarget, Side};
use super::store::{DocumentStore, StoreEvent};
use crate::nav::Route;
use crate::page_host::BackendHost;
use ferrisflow_client::Backend;
use ferrisflow_client::page_inspector::Subject;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{ActiveTheme as _, scroll::ScrollableElement as _, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Task,
    Window, div, rems,
};
use gpui_kit_json::render::{Decorator, PageView};
use gpui_kit_json::{Accepts, Breakpoint, Node};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

/// How long to wait for more typing before data is loaded with changed settings.
const SETTLE: Duration = Duration::from_millis(400);

pub struct CanvasView {
    store: Entity<DocumentStore>,
    resources: Entity<Resources>,
    page: Entity<PageView>,
    target: Entity<DropTarget>,
    focus: FocusHandle,
    building: bool,
    size: Breakpoint,
    settling: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

/// Draws what the editor adds around a node: its outline, and where a drop would land.
fn decorate(
    store: &Entity<DocumentStore>, target: &Entity<DropTarget>, focus: &FocusHandle, node: &Arc<Node>, element: AnyElement,
    cx: &App,
) -> AnyElement {
    let state = store.read(cx);
    // What a widget draws is part of the widget.
    if !state.has(&node.id) {
        return element;
    }
    let selected = matches!(state.selected(), Subject::Node(id) if *id == node.id);
    let hint = target.read(cx).hint().filter(|hint| hint.node == node.id).map(|hint| hint.side);
    let title = SharedString::from(node.title().to_shared());
    let id = node.id.clone();
    let leaf = node.spec().accepts == Accepts::Nothing;
    let top = state.page().roots().any(|root| root.id == node.id);
    let (primary, hover) = (cx.theme().primary, cx.theme().ring);
    let cover = div().absolute().inset_0().rounded_sm();
    let click = {
        let (store, focus, id) = (store.clone(), focus.clone(), id.clone());
        move |_: &gpui_kit::ClickEvent, window: &mut Window, cx: &mut App| {
            cx.stop_propagation();
            window.focus(&focus, cx);
            store.update(cx, |store, cx| store.select(Subject::Node(id.clone()), cx));
        }
    };
    let over = {
        let (store, target, id) = (store.clone(), target.clone(), id.clone());
        move |event: &gpui_kit::DragMoveEvent<Dragged>, _: &mut Window, cx: &mut App| {
            DropTarget::over(&target, &store, &id, false, event, cx);
        }
    };
    let dropped = {
        let (store, target) = (store.clone(), target.clone());
        move |dragged: &Dragged, _: &mut Window, cx: &mut App| DropTarget::drop(&target, &store, dragged, cx)
    };
    div()
        .id(SharedString::from(format!("canvas-{id}")))
        .role(Role::Group)
        .aria_label(format!("{title} on the canvas"))
        .test_support()
        .relative()
        .w_full()
        .min_w_0()
        // As tall as its neighbours, and the component in it too, as it is without a frame.
        .flex_grow_1()
        .grid()
        .grid_cols(1)
        .on_click(click)
        .on_drag_move(over)
        .on_drop(dropped)
        .when(!top, |frame| frame.on_drag(Dragged::Node(id, title), Dragged::chip))
        .when(node.hidden, |frame| frame.opacity(0.4))
        .child(element)
        // The controls on the canvas are pictures of themselves: a click selects them.
        .when(leaf, |frame| {
            frame.child(
                cover
                    .id(SharedString::from(format!("cover-{}", node.id)))
                    .border_1()
                    .border_color(gpui_kit::transparent_black())
                    .hover(|cover| cover.border_color(hover)),
            )
        })
        .when(selected, |frame| frame.child(div().absolute().inset_0().rounded_sm().border_2().border_color(primary)))
        .when_some(hint, |frame, side| {
            let line = div().absolute().bg(primary);
            frame.child(match side {
                Side::Inside => div().absolute().inset_0().rounded_sm().border_2().border_dashed().border_color(primary),
                Side::Before => line.top_0().left_0().w_full().h_0p5(),
                Side::After => line.bottom_0().left_0().w_full().h_0p5(),
            })
        })
        .into_any_element()
}

impl CanvasView {
    pub fn new(
        backend: Rc<dyn Backend>, store: Entity<DocumentStore>, resources: Entity<Resources>, target: Entity<DropTarget>,
        focus: FocusHandle, go: Rc<dyn Fn(Route, &mut App)>, window: &mut Window, cx: &mut Context<Self>,
    ) -> Self {
        let workflows = resources.read(cx).catalogue.clone();
        let host = BackendHost { backend, address: None, workflows, can_run: true, go };
        let drawn = store.read(cx).drawn(&resources.read(cx).widgets);
        let params = drawn.route_params(&[]);
        let page = cx.new(|cx| {
            let mut page = PageView::new(Rc::new(host), drawn, params, window, cx);
            page.set_breakpoint(Some(Breakpoint::Expanded), cx);
            page
        });
        let subscriptions = vec![
            cx.subscribe_in(&store, window, |this, _, event: &StoreEvent, window, cx| match event {
                StoreEvent::Page => this.page_changed(window, cx),
                StoreEvent::Selected => this.selection_changed(cx),
            }),
            cx.observe_in(&resources, window, |this, _, window, cx| this.draw(window, cx)),
            cx.observe(&target, |this, _, cx| this.page.update(cx, |_, cx| cx.notify())),
        ];
        let mut this = Self {
            store,
            resources,
            page,
            target,
            focus,
            building: false,
            size: Breakpoint::Expanded,
            settling: None,
            _subscriptions: subscriptions,
        };
        this.set_building(true, cx);
        this
    }

    /// The page as it is drawn, with the data it has loaded.
    pub fn page(&self) -> &Entity<PageView> {
        &self.page
    }

    pub fn size(&self) -> Breakpoint {
        self.size
    }

    pub fn set_size(&mut self, size: Breakpoint, cx: &mut Context<Self>) {
        self.size = size;
        self.page.update(cx, |page, cx| page.set_breakpoint(Some(size), cx));
        cx.notify();
    }

    /// Switches between building the page and using it.
    pub fn set_building(&mut self, building: bool, cx: &mut Context<Self>) {
        if self.building == building {
            return;
        }
        self.building = building;
        let decorator = building.then(|| {
            let (store, target, focus) = (self.store.clone(), self.target.clone(), self.focus.clone());
            let decorator: Decorator = Rc::new(move |node, element, _, cx| decorate(&store, &target, &focus, node, element, cx));
            decorator
        });
        self.page.update(cx, |page, cx| page.set_decorator(decorator, cx));
        self.selection_changed(cx);
        cx.notify();
    }

    fn page_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A changed data source loads again, which waits until the typing stops.
        if self.store.read(cx).page().data != self.page.read(cx).page().data {
            self.settling = Some(cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(SETTLE).await;
                this.update_in(cx, |this, window, cx| this.draw(window, cx)).ok();
            }));
            return;
        }
        self.draw(window, cx);
    }

    fn draw(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settling = None;
        let drawn = self.store.read(cx).drawn(&self.resources.read(cx).widgets);
        self.page.update(cx, |page, cx| page.set_page(drawn, window, cx));
    }

    fn selection_changed(&mut self, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        let shown = if self.building { store.shown_overlay() } else { None };
        let selected = store.selected().clone();
        self.page.update(cx, |page, cx| {
            page.set_shown(shown, cx);
            match selected {
                Subject::Node(id) => page.reveal(&id, cx),
                Subject::Page => cx.notify(),
            }
        });
    }
}

/// How wide the page is drawn for a size. The widest one takes the room there is.
fn width_of(size: Breakpoint) -> Option<f32> {
    match size {
        Breakpoint::Compact => Some(24.),
        Breakpoint::Medium => Some(48.),
        Breakpoint::Expanded => None,
    }
}

impl Render for CanvasView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let store = self.store.clone();
        div()
            .id("page-canvas")
            .size_full()
            .min_h_0()
            .track_focus(&self.focus)
            .on_click(move |_, _, cx| store.update(cx, |store, cx| store.select(Subject::Page, cx)))
            .child(
                div().id("page-canvas-scroll").size_full().overflow_y_scrollbar().child(
                    v_flex().w_full().min_h_full().p_4().items_center().child(
                        v_flex()
                            .w_full()
                            .when_some(width_of(self.size), |page, width| page.max_w(rems(width)))
                            .p_4()
                            .rounded(cx.theme().radius_lg)
                            .border_1()
                            .border_color(cx.theme().border)
                            .bg(cx.theme().background)
                            .child(self.page.clone()),
                    ),
                ),
        )
    }
}
