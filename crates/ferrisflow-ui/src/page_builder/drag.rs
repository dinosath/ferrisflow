//! Dragging components: onto the canvas, and up and down the layers.

use super::store::DocumentStore;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    App, Bounds, Context, DragMoveEvent, Entity, IntoElement, ParentElement as _, Pixels, Point, Render, SharedString,
    Styled as _, Window, div,
};
use gpui_kit_json::{NodeId, NodeKind, PageDocument, Place};
use std::rc::Rc;

/// What is being dragged.
#[derive(Clone)]
pub enum Dragged {
    Node(NodeId, SharedString),
    Component(&'static str, SharedString),
    Widget(Rc<str>, SharedString),
}

impl Dragged {
    /// The component it is, for asking whether a place takes it.
    fn component(&self, page: &PageDocument) -> Option<&'static str> {
        match self {
            Self::Node(id, _) => page.node(id).map(|node| node.kind.component()),
            Self::Component(name, _) => Some(name),
            Self::Widget(..) => Some("Widget"),
        }
    }

    /// The chip that follows the pointer.
    pub fn chip(&self, _: Point<Pixels>, _: &mut Window, cx: &mut App) -> Entity<Chip> {
        let (Self::Node(_, title) | Self::Component(_, title) | Self::Widget(_, title)) = self;
        let title = title.clone();
        gpui_kit::AppContext::new(cx, |_| Chip(title))
    }
}

pub struct Chip(SharedString);

impl Render for Chip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_3()
            .py_1()
            .rounded_md()
            .bg(cx.theme().background)
            .border_1()
            .border_color(cx.theme().border)
            .text_sm()
            .child(self.0.clone())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Before,
    Inside,
    After,
}

/// Where something lands when it is dropped now.
#[derive(Clone, Debug, PartialEq)]
pub struct Hint {
    pub node: NodeId,
    pub side: Side,
    place: Place,
}

/// Follows a drag. The smallest element under the pointer is the one that is meant.
#[derive(Default)]
pub struct DropTarget {
    hint: Option<Hint>,
    at: Option<Point<Pixels>>,
    area: f32,
}

/// The place beside or in a node, when it takes `component`.
fn place_at(page: &PageDocument, node: &NodeId, side: Side, component: &str) -> Option<Place> {
    let place = match side {
        Side::Inside => Place { parent: node.clone(), index: page.node(node)?.children.len() },
        Side::Before => page.place_of(node)?,
        Side::After => {
            let place = page.place_of(node)?;
            Place { index: place.index + 1, ..place }
        }
    };
    page.accepts(&place.parent, component).then_some(place)
}

/// Which side of a node the pointer is on. The middle of a node that can hold something is its inside.
fn side_of(page: &PageDocument, node: &NodeId, component: &str, bounds: Bounds<Pixels>, at: Point<Pixels>, rows: bool) -> Side {
    let parent = page.place_of(node).and_then(|place| page.node(&place.parent));
    // Layers are always below each other; on the canvas a row puts its children side by side.
    let across = !rows && parent.is_some_and(|parent| matches!(parent.kind, NodeKind::HFlex(_)));
    let share = if across {
        (at.x - bounds.left()) / bounds.size.width.max(gpui_kit::px(1.))
    } else {
        (at.y - bounds.top()) / bounds.size.height.max(gpui_kit::px(1.))
    };
    let holds = page.accepts(node, component);
    match share {
        _ if holds && (parent.is_none() || page.node(node).is_some_and(|node| node.children.is_empty() && !rows)) => Side::Inside,
        share if holds && (0.25..=0.75).contains(&share) => Side::Inside,
        share if share <= 0.5 => Side::Before,
        _ => Side::After,
    }
}

impl DropTarget {
    pub fn hint(&self) -> Option<&Hint> {
        self.hint.as_ref()
    }

    /// Called for every node a drag may be over.
    pub fn over(
        target: &Entity<Self>, store: &Entity<DocumentStore>, node: &NodeId, rows: bool, event: &DragMoveEvent<Dragged>, cx: &mut App,
    ) {
        let (bounds, at) = (event.bounds, event.event.position);
        let area = f32::from(bounds.size.width) * f32::from(bounds.size.height);
        let inside = bounds.contains(&at);
        let state = target.read(cx);
        let moved = state.at != Some(at);
        // A component that fills what it is in is as big, and is the one that is meant.
        let within = state.hint.as_ref().is_some_and(|hint| store.read(cx).page().ancestors(node).contains(&hint.node));
        let closer = area < state.area * 0.999 || within && area <= state.area * 1.001;
        if !moved && !(inside && closer) || moved && !inside && state.hint.is_none() {
            return;
        }
        let hint = inside
            .then(|| {
                let dragged = event.drag(cx);
                let page = store.read(cx).page();
                let component = dragged.component(page)?;
                let side = side_of(page, node, component, bounds, at, rows);
                let place = place_at(page, node, side, component)?;
                // A node cannot go into itself.
                let own = matches!(dragged, Dragged::Node(id, _) if *id == place.parent || page.ancestors(&place.parent).contains(id));
                (!own).then(|| Hint { node: node.clone(), side, place })
            })
            .flatten();
        target.update(cx, |target, cx| {
            // A new position starts over: whatever was under the old one does not matter any more.
            if moved {
                target.at = Some(at);
                target.area = f32::MAX;
            }
            let better = inside && hint.is_some();
            if better {
                target.area = area;
            }
            if (better || moved) && target.hint != hint {
                target.hint = hint;
                cx.notify();
            }
        });
    }

    /// Puts what was dragged where the hint was.
    pub fn drop(target: &Entity<Self>, store: &Entity<DocumentStore>, dragged: &Dragged, cx: &mut App) {
        let hint = target.update(cx, |target, cx| {
            cx.notify();
            std::mem::take(target).hint
        });
        let Some(hint) = hint else { return };
        store.update(cx, |store, cx| match dragged {
            Dragged::Node(id, _) => store.move_node(id, &hint.place, cx),
            Dragged::Component(name, _) => store.insert_component(name, Some(hint.place), cx),
            Dragged::Widget(name, _) => store.insert_widget(name, Some(hint.place), cx),
        });
    }
}
