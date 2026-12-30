//! The left panel: the layers of the page, and the components to add to it.

use super::Resources;
use super::drag::{Dragged, DropTarget, Side};
use super::store::{DocumentStore, StoreEvent};
use ferrisflow_client::page_inspector::Subject;
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    list::ListItem,
    menu::{PopupMenu, PopupMenuItem},
    scroll::ScrollableElement as _,
    tab::{Tab, TabBar},
    tree::{TreeEvent, TreeItem, TreeState, tree},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    ScrollStrategy, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, rems,
};

use gpui_kit_json::{COMPONENTS, Category, ComponentSpec, Node, NodeId, OverlayKind, PageDocument};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// The layer that stands for the page's own settings. Node ids cannot look like this.
const PAGE_LAYER: &str = "@page";

/// One row of the layers.
#[derive(Clone, PartialEq)]
struct Layer {
    id: SharedString,
    label: SharedString,
    icon: &'static str,
    hidden: bool,
    /// Whether it can be moved, copied and removed. The top nodes cannot.
    movable: bool,
    children: Vec<Layer>,
}

impl Layer {
    fn of(node: &Node, movable: bool) -> Self {
        Self {
            id: node.id.to_shared().into(),
            label: node.title().to_shared().into(),
            icon: node.spec().icon,
            hidden: node.hidden,
            movable,
            children: node.children.iter().map(|child| Self::of(child, true)).collect(),
        }
    }

    fn item(&self, closed: &HashSet<SharedString>) -> TreeItem {
        TreeItem::new(self.id.clone(), self.label.clone())
            .expanded(!closed.contains(&self.id))
            .children(self.children.iter().map(|child| child.item(closed)))
    }

    fn note(&self, rows: &mut HashMap<SharedString, LayerRow>) {
        rows.insert(self.id.clone(), LayerRow { icon: self.icon, hidden: self.hidden, movable: self.movable });
        self.children.iter().for_each(|child| child.note(rows));
    }
}

/// What a row shows besides its label.
#[derive(Clone, Copy)]
struct LayerRow {
    icon: &'static str,
    hidden: bool,
    movable: bool,
}

fn layers(page: &PageDocument) -> Vec<Layer> {
    let settings = Layer {
        id: PAGE_LAYER.into(),
        label: "Page settings".into(),
        icon: "settings",
        hidden: false,
        movable: false,
        children: Vec::new(),
    };
    let content = Layer { label: "Page content".into(), ..Layer::of(&page.root, false) };
    let overlays = page.overlays.iter().map(|overlay| Layer {
        label: SharedString::from(format!("{}: {}", if overlay.kind == OverlayKind::Sheet { "Sheet" } else { "Dialog" }, overlay.id)),
        icon: "app-window",
        ..Layer::of(&overlay.root, false)
    });
    [settings, content].into_iter().chain(overlays).collect()
}

fn subject_of(id: &SharedString) -> Subject {
    if id == PAGE_LAYER { Subject::Page } else { Subject::Node(NodeId::from(id.as_ref())) }
}

fn layer_of(subject: &Subject) -> SharedString {
    match subject {
        Subject::Page => PAGE_LAYER.into(),
        Subject::Node(id) => id.to_shared().into(),
    }
}

pub(super) fn icon(name: &str) -> Icon {
    Icon::empty().path(format!("icons/{name}.svg"))
}

/// The commands for a node, for the menus and the inspector.
pub(super) fn node_menu(menu: PopupMenu, store: &Entity<DocumentStore>, id: &NodeId, cx: &App) -> PopupMenu {
    let state = store.read(cx);
    let movable = state.page().place_of(id).is_some();
    let hidden = state.page().node(id).is_some_and(|node| node.hidden);
    let item = |label: &'static str, run: fn(&mut DocumentStore, &NodeId, &mut Context<DocumentStore>)| {
        let (store, id) = (store.clone(), id.clone());
        PopupMenuItem::new(label).on_click(move |_, _, cx| store.update(cx, |store, cx| run(store, &id, cx)))
    };
    let shift = |label: &'static str, down: bool| {
        let place = state.neighbour_place(id, down);
        let (store, id) = (store.clone(), id.clone());
        PopupMenuItem::new(label).disabled(place.is_none()).on_click(move |_, _, cx| {
            if let Some(place) = &place {
                store.update(cx, |store, cx| store.move_node(&id, place, cx));
            }
        })
    };
    menu.item(item("Copy", |store, id, cx| store.copy(id, false, cx)).disabled(!movable))
        .item(item("Copy style", |store, id, cx| store.copy(id, true, cx)))
        .item(item("Paste", |store, id, cx| store.paste(id, cx)))
        .item(item("Duplicate", |store, id, cx| store.duplicate(id, cx)).disabled(!movable))
        .separator()
        .item(shift("Move up", false))
        .item(shift("Move down", true))
        .item(item(if hidden { "Show" } else { "Hide" }, |store, id, cx| store.toggle_hidden(id, cx)))
        .separator()
        .item(item("Remove", |store, id, cx| store.remove(id, cx)).disabled(!movable))
}

pub struct NavigatorPanel {
    store: Entity<DocumentStore>,
    resources: Entity<Resources>,
    target: Entity<DropTarget>,
    tree: Entity<TreeState>,
    /// The layer that was last selected in the tree, to tell when the arrow keys choose another.
    shown: SharedString,
    layers: Vec<Layer>,
    rows: Rc<HashMap<SharedString, LayerRow>>,
    closed: HashSet<SharedString>,
    adding: bool,
    search: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

impl NavigatorPanel {
    pub fn new(
        store: Entity<DocumentStore>, resources: Entity<Resources>, target: Entity<DropTarget>, window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let tree = cx.new(|cx| TreeState::new(cx));
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Find a component"));
        let subscriptions = vec![
            cx.subscribe(&store, |this, _, event: &StoreEvent, cx| match event {
                StoreEvent::Page => this.show_layers(cx),
                StoreEvent::Selected => this.show_selection(cx),
            }),
            // The arrow keys move the selection in the tree, and the page follows.
            cx.observe(&tree, |this, tree, cx| {
                let chosen = tree.read(cx).selected_item().map(|item| item.id.clone());
                if let Some(id) = chosen.filter(|id| *id != this.shown) {
                    let subject = subject_of(&id);
                    this.shown = id;
                    this.store.update(cx, |store, cx| store.select(subject, cx));
                }
            }),
            cx.subscribe(&tree, |this, _, event: &TreeEvent, _| match event {
                TreeEvent::Expanded(id) => {
                    this.closed.remove(id);
                }
                TreeEvent::Collapsed(id) => {
                    this.closed.insert(id.clone());
                }
            }),
            cx.observe(&target, |_, _, cx| cx.notify()),
            cx.observe(&resources, |_, _, cx| cx.notify()),
            cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
        ];
        let mut this = Self {
            store,
            resources,
            target,
            tree,
            shown: SharedString::default(),
            layers: Vec::new(),
            rows: Rc::default(),
            closed: HashSet::new(),
            adding: false,
            search,
            _subscriptions: subscriptions,
        };
        this.show_layers(cx);
        this
    }

    /// Shows the page's nodes. Edits that change none of the rows leave the tree as it is.
    fn show_layers(&mut self, cx: &mut Context<Self>) {
        let layers = layers(self.store.read(cx).page());
        if layers == self.layers {
            return;
        }
        self.layers = layers;
        self.fill_tree(cx);
    }

    fn fill_tree(&mut self, cx: &mut Context<Self>) {
        let mut rows = HashMap::new();
        self.layers.iter().for_each(|layer| layer.note(&mut rows));
        self.rows = Rc::new(rows);
        let items: Vec<TreeItem> = self.layers.iter().map(|layer| layer.item(&self.closed)).collect();
        let selected = layer_of(self.store.read(cx).selected());
        self.shown = selected.clone();
        self.tree.update(cx, |tree, cx| {
            tree.set_items(items, cx);
            let index = tree.index_of(&selected);
            tree.set_selected_index(index, cx);
        });
        cx.notify();
    }

    fn show_selection(&mut self, cx: &mut Context<Self>) {
        let selected = layer_of(self.store.read(cx).selected());
        self.shown = selected.clone();
        self.tree.update(cx, |tree, cx| {
            if tree.selected_item().is_some_and(|item| item.id == selected) {
                return;
            }
            tree.reveal_item(&selected, ScrollStrategy::Nearest, cx);
            let index = tree.index_of(&selected);
            tree.set_selected_index(index, cx);
        });
        cx.notify();
    }

    fn toggle_layer(&mut self, id: &SharedString, cx: &mut Context<Self>) {
        if !self.closed.remove(id) {
            self.closed.insert(id.clone());
        }
        self.fill_tree(cx);
    }

    fn layer_tree(&self, cx: &mut Context<Self>) -> AnyElement {
        let (rows, panel) = (self.rows.clone(), cx.weak_entity());
        let (store, target) = (self.store.clone(), self.target.clone());
        let menu_store = store.clone();
        let rows_in_tree = tree(&self.tree, move |index, entry, selected, _, cx| {
            let id = entry.item().id.clone();
            let label = entry.item().label.clone();
            let row = rows.get(&id).copied().unwrap_or(LayerRow { icon: "square", hidden: false, movable: false });
            let node = NodeId::from(id.as_ref());
            let hint = target.read(cx).hint().filter(|hint| hint.node == node).map(|hint| hint.side);
            let chevron = entry.is_folder().then(|| {
                let (panel, id) = (panel.clone(), id.clone());
                let (name, tooltip) =
                    if entry.is_expanded() { (IconName::ChevronDown, "Close") } else { (IconName::ChevronRight, "Open") };
                Button::new("fold").ghost().xsmall().icon(name).tooltip(format!("{tooltip} {label}")).on_click(
                    move |_, _, cx| {
                        cx.stop_propagation();
                        panel.update(cx, |panel, cx| panel.toggle_layer(&id, cx)).ok();
                    },
                )
            });
            let content = h_flex()
                .id("layer")
                .w_full()
                .min_w_0()
                .gap_1()
                .pl(rems(0.75 * entry.depth() as f32))
                .child(div().w_5().flex_none().children(chevron))
                .child(icon(row.icon).small().text_color(cx.theme().muted_foreground))
                .child(div().flex_1().min_w_0().truncate().text_sm().child(label.clone()))
                .when(row.hidden, |content| content.text_color(cx.theme().muted_foreground))
                .map(|content| match hint {
                    Some(Side::Before) => content.border_t_2().border_color(cx.theme().primary),
                    Some(Side::After) => content.border_b_2().border_color(cx.theme().primary),
                    Some(Side::Inside) => content.rounded_sm().bg(cx.theme().drop_target),
                    None => content,
                })
                .when(id != PAGE_LAYER, |content| {
                    let (over_store, over_target, over) = (store.clone(), target.clone(), node.clone());
                    let (drop_store, drop_target) = (store.clone(), target.clone());
                    content
                        .on_drag_move(move |event: &gpui_kit::DragMoveEvent<Dragged>, _, cx| {
                            DropTarget::over(&over_target, &over_store, &over, true, event, cx);
                        })
                        .on_drop(move |dragged: &Dragged, _, cx| {
                            DropTarget::drop(&drop_target, &drop_store, dragged, cx);
                        })
                })
                .when(row.movable, |content| content.on_drag(Dragged::Node(node.clone(), label.clone()), Dragged::chip));
            let eye = (row.movable || row.hidden).then(|| {
                let (name, verb) = if row.hidden { (IconName::EyeOff, "Show") } else { (IconName::Eye, "Hide") };
                let (store, node) = (store.clone(), node.clone());
                let button = Button::new("visible").ghost().xsmall().icon(name).tooltip(format!("{verb} {label}")).on_click(
                    move |_, _, cx| {
                        cx.stop_propagation();
                        store.update(cx, |store, cx| store.toggle_hidden(&node, cx));
                    },
                );
                // A column of the same button says nothing, so it shows on the row that is pointed at.
                div()
                    .flex_none()
                    .when(!row.hidden && !selected, |eye| eye.opacity(0.).group_hover("layer", |eye| eye.opacity(1.)))
                    .child(button)
            });
            let (select_store, subject) = (store.clone(), subject_of(&id));
            ListItem::new(index)
                .px_1()
                .py_0p5()
                .child(h_flex().group("layer").w_full().min_w_0().child(content).children(eye))
                // Choosing a layer does not close it, which a click on a tree's folder would do.
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    select_store.update(cx, |store, cx| store.select(subject.clone(), cx));
                })
        })
        .context_menu(move |_, entry, menu, _, cx| match subject_of(&entry.item().id) {
            Subject::Node(id) => {
                menu_store.update(cx, |store, cx| store.select(Subject::Node(id.clone()), cx));
                node_menu(menu, &menu_store, &id, cx)
            }
            Subject::Page => menu,
        });
        div().size_full().p_2().child(rows_in_tree).into_any_element()
    }

    /// Whether a component that only goes in another one can be added now.
    fn fits(&self, spec: &ComponentSpec, cx: &App) -> bool {
        let store = self.store.read(cx);
        let (Some(inside), Subject::Node(id)) = (spec.inside, store.selected()) else { return spec.inside.is_none() };
        let page = store.page();
        page.ancestors(id).iter().chain([id]).any(|id| page.node(id).is_some_and(|node| node.kind.component() == inside))
    }

    fn palette(&self, cx: &mut Context<Self>) -> AnyElement {
        let query = self.search.read(cx).value().trim().to_lowercase();
        let wanted = |label: &str| query.is_empty() || label.to_lowercase().contains(&query);
        let entry = |key: String, name: &str, label: SharedString, dragged: Dragged| {
            let store = self.store.clone();
            let adds = dragged.clone();
            div()
                .id(SharedString::from(format!("drag-{key}")))
                .min_w_0()
                .on_drag(dragged, Dragged::chip)
                .child(
                    Button::new(SharedString::from(key))
                        .outline()
                        .small()
                        .w_full()
                        .accessibility_label(label.clone())
                        .tooltip(label.clone())
                        .child(
                            h_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_1p5()
                                .child(icon(name).small())
                                .child(div().min_w_0().truncate().child(label)),
                        )
                        .on_click(move |_, _, cx| {
                            store.update(cx, |store, cx| match &adds {
                                Dragged::Component(name, _) => store.insert_component(name, None, cx),
                                Dragged::Widget(name, _) => store.insert_widget(name, None, cx),
                                Dragged::Node(..) => {}
                            });
                        }),
                )
                .into_any_element()
        };
        let mut groups: Vec<(SharedString, Vec<AnyElement>)> = Category::ALL
            .iter()
            .map(|category| {
                let entries = COMPONENTS
                    .iter()
                    .filter(|spec| spec.category == *category && !matches!(spec.name, "Widget" | "Slot"))
                    .filter(|spec| wanted(spec.label) && self.fits(spec, cx))
                    .map(|spec| {
                        let label = SharedString::from(spec.label);
                        entry(format!("add-{}", spec.name), spec.icon, label.clone(), Dragged::Component(spec.name, label))
                    })
                    .collect();
                (SharedString::from(category.name()), entries)
            })
            .collect();
        let widgets = self.resources.read(cx).widgets.clone();
        let entries = widgets
            .iter()
            .filter(|(_, widget)| wanted(widget.title().as_str()))
            .map(|(name, widget)| {
                let label = SharedString::from(widget.title().to_shared());
                let symbol = if widget.icon.is_empty() { "puzzle" } else { widget.icon.as_str() };
                entry(format!("add-{name}"), symbol, label.clone(), Dragged::Widget(name.as_str().into(), label))
            })
            .collect();
        groups.push(("Plugin widgets".into(), entries));
        groups.retain(|(_, entries)| !entries.is_empty());
        let nothing = groups.is_empty();
        let muted = cx.theme().muted_foreground;
        v_flex()
            .size_full()
            .child(div().p_3().child(Input::new(&self.search).small().aria_label("Find a component")))
            .child(
                v_flex()
                    .id("component-palette")
                    .flex_1()
                    .min_h_0()
                    .px_3()
                    .pb_3()
                    .gap_4()
                    .overflow_y_scrollbar()
                    .children(groups.into_iter().map(|(title, entries)| {
                        v_flex()
                            .gap_1()
                            .child(div().text_xs().text_color(muted).child(title))
                            .child(div().grid().grid_cols(2).gap_1().children(entries))
                    }))
                    .when(nothing, |list| {
                        list.child(div().text_sm().text_color(muted).child("No component has that name."))
                    }),
            )
            .into_any_element()
    }
}

impl Render for NavigatorPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = if self.adding { self.palette(cx) } else { self.layer_tree(cx) };
        v_flex()
            .size_full()
            .min_w_0()
            .child(
                TabBar::new("navigator-tabs")
                    .w_full()
                    .px_3()
                    .underline()
                    .selected_index(usize::from(self.adding))
                    .children([Tab::new().label("Layers"), Tab::new().label("Components")])
                    .on_click(cx.listener(|this, index: &usize, _, cx| {
                        this.adding = *index == 1;
                        cx.notify();
                    })),
            )
            .child(div().flex_1().min_h_0().child(body))
    }
}
