//! An open page: what it knows, and what happens when someone uses it.
//!
//! Everything that is drawn is worked out when it changes: texts from expressions, table rows, chart
//! points. Rendering looks those up. Tables, lists, repeaters and charts are entities of their own, so
//! new data redraws only the parts that show it.

use super::charts::ChartView;
use super::controls::{Control, ControlChoice};
use super::data::{PageDataStore, RunFinished, RunKey, SourceChanged, WorkflowRunner};
use super::rows::{ListView, RepeaterView, TableView};
use super::{PageHost, style::shared};
use crate::binding::{display, number_of, split_path, walk};
use crate::project::{RowsState, rows_of};
use crate::{
    ActionRef, ActionSlot, Breakpoint, Effect, FieldKey, LoadState, Node, NodeId, NodeKind, OverlayKind, PageDocument, Scope,
    ScopeSet, Scopes, Template, Text, Tone, form,
};
use gpui_kit::component::{
    ActiveTheme as _, WindowExt as _,
    button::ButtonVariant,
    dialog::DialogId,
    notification::{Notification, NotificationType},
    scroll::ScrollableElement as _,
    v_flex,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, ImageSource, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Subscription, WeakEntity, Window, canvas, div, rems,
};
use serde_json::{Map, Value, json};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

/// How wide dialogs, sheets and the dialog with a workflow's output are, in rems, so that they grow
/// with their text.
const DIALOG: f32 = 32.5;
const SHEET: f32 = 28.75;
const OUTPUT: f32 = 35.;

/// Wraps each node an editor shows, to select it, drag it or drop something on it.
pub type Decorator = Rc<dyn Fn(&Arc<Node>, AnyElement, &mut Window, &mut App) -> AnyElement>;

/// Where a node is, and what its texts depend on.
pub(crate) struct NodeInfo {
    pub node: Arc<Node>,
    /// The form around it. The empty id stands for the page, which acts as one for loose controls.
    pub form: NodeId,
    overlay: Option<Text>,
    pub repeated: bool,
    scopes: ScopeSet,
}

/// What a node shows, worked out from its expressions.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Drawn {
    texts: HashMap<FieldKey, SharedString>,
    pub number: Option<f64>,
    pub gone: bool,
}

/// One row of a repeater: its place, and what the nodes in it show.
#[derive(Clone)]
pub(crate) struct RowDrawn {
    pub index: usize,
    pub nodes: Rc<HashMap<NodeId, Drawn>>,
}

#[derive(Default)]
pub(crate) struct FormState {
    pub values: Map<String, Value>,
    /// The controls that opened with a value from data, so that emptying them clears it.
    stored: HashSet<String>,
    /// What is wrong, by control. Filled when someone submits.
    pub problems: HashMap<NodeId, SharedString>,
}

struct OpenOverlay {
    id: Text,
    item: Option<Arc<Value>>,
    dialog: Option<DialogId>,
}

enum RowsView {
    Table(Entity<TableView>),
    List(Entity<ListView>),
    Repeater(Entity<RepeaterView>),
    Chart(Entity<ChartView>),
}

/// Something a person did: which node, which of its actions, and on what.
#[derive(Clone)]
pub(crate) struct Origin {
    pub node: NodeId,
    pub slot: ActionSlot,
    pub row: Option<(usize, Arc<Value>)>,
    pub value: Option<Value>,
}

impl Origin {
    pub fn of(node: &NodeId, slot: ActionSlot) -> Self {
        Self { node: node.clone(), slot, row: None, value: None }
    }

    pub fn on_row(node: &NodeId, slot: ActionSlot, index: usize, item: Arc<Value>) -> Self {
        Self { row: Some((index, item)), ..Self::of(node, slot) }
    }

    fn key(&self) -> RunKey {
        RunKey { node: self.node.clone(), slot: self.slot, row: self.row.as_ref().map(|(index, _)| *index) }
    }
}

pub struct PageView {
    host: Rc<dyn PageHost>,
    page: Arc<PageDocument>,
    params: Map<String, Value>,
    state: Map<String, Value>,
    data: Entity<PageDataStore>,
    pub(crate) runner: Entity<WorkflowRunner>,
    pub(crate) index: HashMap<NodeId, NodeInfo>,
    pub(crate) drawn: HashMap<NodeId, Drawn>,
    pub(crate) forms: HashMap<NodeId, FormState>,
    pub(crate) controls: HashMap<NodeId, Control>,
    rows: HashMap<NodeId, RowsView>,
    /// The tab each set of tabs shows, and which sections someone opened or closed.
    pub(crate) tabs: HashMap<NodeId, usize>,
    pub(crate) sections: HashMap<NodeId, bool>,
    overlays: Vec<OpenOverlay>,
    /// What to do when a running workflow is done, and the row it ran on.
    waiting: HashMap<RunKey, (Vec<Effect>, Option<Arc<Value>>)>,
    pub(crate) breakpoint: Breakpoint,
    /// The page size to draw for, whatever room there is.
    fixed_breakpoint: Option<Breakpoint>,
    decorator: Option<Decorator>,
    /// The dialog shown in place of the page while building.
    shown: Option<Text>,
    pictures: RefCell<HashMap<SharedString, Option<ImageSource>>>,
    _subscriptions: Vec<Subscription>,
}

fn build_index(page: &PageDocument) -> HashMap<NodeId, NodeInfo> {
    fn add(node: &Arc<Node>, form: &NodeId, overlay: Option<&Text>, repeated: bool, index: &mut HashMap<NodeId, NodeInfo>) {
        let mut scopes = node.kind.drawn_scopes();
        if let Some(condition) = &node.visible_when {
            scopes.insert(condition.value.scope());
        }
        index.insert(
            node.id.clone(),
            NodeInfo { node: node.clone(), form: form.clone(), overlay: overlay.cloned(), repeated, scopes },
        );
        let form = if matches!(node.kind, NodeKind::Form(_)) { &node.id } else { form };
        let repeated = repeated || matches!(node.kind, NodeKind::Repeater(_));
        for child in &node.children {
            add(child, form, overlay, repeated, index);
        }
    }
    let mut index = HashMap::new();
    let none = NodeId::default();
    add(&page.root, &none, None, false, &mut index);
    for overlay in &page.overlays {
        add(&overlay.root, &none, Some(&overlay.id), false, &mut index);
    }
    index
}

/// Works out what a node shows. `None` when nothing in it depends on data.
pub(crate) fn draw_node(node: &Node, scopes: &Scopes) -> Option<Drawn> {
    let mut drawn = Drawn::default();
    let mut bound = false;
    node.kind.visit_templates(&mut |key, template| {
        if template.is_bound() {
            bound = true;
            drawn.texts.insert(key, shared(&template.text(scopes)));
        }
    });
    if let Some(number) = node.kind.number() {
        bound = true;
        drawn.number = number_of(&number.resolve(scopes));
    }
    if let Some(condition) = &node.visible_when {
        bound = true;
        drawn.gone = !condition.holds(scopes);
    }
    bound.then_some(drawn)
}

impl PageView {
    pub fn new(
        host: Rc<dyn PageHost>, page: Arc<PageDocument>, params: Map<String, Value>, window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let data = cx.new(|_| PageDataStore::new(host.clone()));
        let runner = cx.new(|_| WorkflowRunner::new(host.clone()));
        let subscriptions = vec![
            cx.subscribe_in(&data, window, |this, _, SourceChanged(id): &SourceChanged, window, cx| {
                this.source_changed(id, window, cx);
            }),
            cx.subscribe_in(&runner, window, |this, _, event: &RunFinished, window, cx| {
                this.run_finished(event, window, cx);
            }),
            cx.observe(&runner, |_, _, cx| cx.notify()),
        ];
        let mut this = Self {
            host,
            page: Arc::new(PageDocument::blank("", "")),
            params,
            state: Map::new(),
            data,
            runner,
            index: HashMap::new(),
            drawn: HashMap::new(),
            forms: HashMap::new(),
            controls: HashMap::new(),
            rows: HashMap::new(),
            tabs: HashMap::new(),
            sections: HashMap::new(),
            overlays: Vec::new(),
            waiting: HashMap::new(),
            breakpoint: Breakpoint::Expanded,
            fixed_breakpoint: None,
            decorator: None,
            shown: None,
            pictures: RefCell::default(),
            _subscriptions: subscriptions,
        };
        this.set_page(page, window, cx);
        this
    }

    pub fn page(&self) -> &Arc<PageDocument> {
        &self.page
    }

    pub fn state(&self) -> &Map<String, Value> {
        &self.state
    }

    /// The page's data sources and what they have loaded.
    pub fn data(&self) -> &Entity<PageDataStore> {
        &self.data
    }

    /// Shows the page for building: every node goes through `decorator`, and nothing it holds acts.
    pub fn set_decorator(&mut self, decorator: Option<Decorator>, cx: &mut Context<Self>) {
        self.decorator = decorator;
        cx.notify();
    }

    pub(crate) fn decorator(&self) -> Option<&Decorator> {
        self.decorator.as_ref()
    }

    pub fn is_building(&self) -> bool {
        self.decorator.is_some()
    }

    /// Draws the page for one size, whatever room it has. `None` follows the room again.
    pub fn set_breakpoint(&mut self, breakpoint: Option<Breakpoint>, cx: &mut Context<Self>) {
        self.fixed_breakpoint = breakpoint;
        if let Some(breakpoint) = breakpoint {
            self.breakpoint = breakpoint;
        }
        cx.notify();
    }

    /// Opens the tabs a node is in, so it is drawn.
    pub fn reveal(&mut self, id: &NodeId, cx: &mut Context<Self>) {
        let mut inside = id.clone();
        for parent in self.page.ancestors(id).into_iter().rev() {
            let Some(node) = self.page.node(&parent) else { break };
            if matches!(node.kind, NodeKind::Tabs(_))
                && let Some(index) = node.children.iter().position(|tab| tab.id == inside) {
                    self.tabs.insert(parent.clone(), index);
                }
            inside = parent;
        }
        cx.notify();
    }

    /// Shows a dialog's content in place of the page, for editing it. `None` shows the page.
    pub fn set_shown(&mut self, overlay: Option<Text>, cx: &mut Context<Self>) {
        if self.shown != overlay {
            self.shown = overlay;
            cx.notify();
        }
    }

    /// Takes an edited page. What is kept for a node stays while the node does: only new, changed and
    /// removed nodes are touched.
    pub fn set_page(&mut self, page: Arc<PageDocument>, window: &mut Window, cx: &mut Context<Self>) {
        let old = std::mem::replace(&mut self.index, build_index(&page));
        for (key, value) in &page.state {
            if !self.state.contains_key(key) {
                self.state.insert(key.clone(), value.clone());
            }
        }
        self.state.retain(|key, _| page.state.contains_key(key) || !self.page.state.contains_key(key));
        self.page = page;
        self.data.update(cx, |data, cx| data.set_sources(&self.page.data, &self.params, &self.state, cx));

        let index = &self.index;
        self.controls.retain(|id, control| index.get(id).is_some_and(|info| control.fits(&info.node)));
        self.rows.retain(|id, _| index.contains_key(id));
        self.drawn.retain(|id, _| index.contains_key(id));
        self.tabs.retain(|id, _| index.contains_key(id));
        self.sections.retain(|id, _| index.contains_key(id));
        self.forms.retain(|id, _| id.as_str().is_empty() || index.contains_key(id));

        let changed: Vec<Arc<Node>> = self
            .index
            .iter()
            .filter(|(id, info)| !old.get(*id).is_some_and(|before| Arc::ptr_eq(&before.node, &info.node)))
            .map(|(_, info)| info.node.clone())
            .collect();
        for node in &changed {
            self.redraw_node(&node.id, cx);
        }
        for node in &changed {
            let name_before = old.get(&node.id).and_then(|info| info.node.kind.control()).map(|props| props.name.clone());
            self.place_control(node, name_before, window, cx);
            self.place_rows(node, window, cx);
        }
        cx.notify();
    }

    /// Makes or updates the state of a form control.
    fn place_control(&mut self, node: &Arc<Node>, name_before: Option<Text>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(props) = node.kind.control() else { return };
        let info = &self.index[&node.id];
        if info.repeated {
            return;
        }
        let form = info.form.clone();
        let new = !self.controls.contains_key(&node.id);
        if new {
            let Some(control) = Control::new(node, window, cx) else { return };
            self.controls.insert(node.id.clone(), control);
        }
        if let Some(before) = name_before.filter(|before| *before != props.name) {
            let form = self.forms.entry(form).or_default();
            if let Some(value) = form.values.remove(before.as_str()) {
                form.values.insert(props.name.to_string(), value);
            }
            if form.stored.remove(before.as_str()) {
                form.stored.insert(props.name.to_string());
            }
        }
        self.update_choices(node, window, cx);
        let placeholder = self.text(&node.id, FieldKey("placeholder", 0), &props.placeholder, None);
        if let Some(control) = self.controls.get(&node.id) {
            control.set_placeholder(placeholder, window, cx);
            if new || !control.touched {
                self.start_control(node, window, cx);
            }
        }
    }

    /// Puts a control at its starting value.
    fn start_control(&mut self, node: &Arc<Node>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(props) = node.kind.control() else { return };
        let value = match self.note_stored(node, cx) {
            Value::Null => Control::blank(node),
            value => value,
        };
        let form = self.index[&node.id].form.clone();
        self.forms.entry(form).or_default().values.insert(props.name.to_string(), value.clone());
        if let Some(control) = self.controls.get_mut(&node.id) {
            control.touched = false;
            control.show(&value, window, cx);
        }
    }

    /// Works out the starting value of a control, and notes whether it is one that is stored: it is when
    /// it is read from somewhere, and not when the page only suggests it for something new.
    fn note_stored(&mut self, node: &Arc<Node>, cx: &App) -> Value {
        let Some(props) = node.kind.control() else { return Value::Null };
        let value = self.with_scopes(&node.id, None, None, cx, |scopes| props.default.resolve(scopes));
        let stored = !props.default.scopes().is_empty() && !value.is_null();
        let form = self.forms.entry(self.index[&node.id].form.clone()).or_default();
        if stored {
            form.stored.insert(props.name.to_string());
        } else {
            form.stored.remove(props.name.as_str());
        }
        value
    }

    /// Fills the entries of a select, combobox or radio group from the page or from data.
    fn update_choices(&mut self, node: &Arc<Node>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(props) = node.kind.control() else { return };
        if !matches!(node.kind, NodeKind::Select(_) | NodeKind::Combobox(_) | NodeKind::RadioGroup(_)) {
            return;
        }
        let choices: Vec<ControlChoice> = match &props.option_rows {
            None => props.options.iter().map(ControlChoice::from).collect(),
            Some(rows) => {
                let (value, label) = (split_path(&props.option_value), split_path(&props.option_label));
                self.with_scopes(&node.id, None, None, cx, |scopes| {
                    let rows = rows.resolve(scopes);
                    let rows = rows.as_deref().and_then(rows_of);
                    rows.into_iter()
                        .flatten()
                        .filter_map(|row| {
                            let title = walk(row, &label).map(display).unwrap_or_default();
                            Some(ControlChoice::new(walk(row, &value)?.clone(), title))
                        })
                        .collect()
                })
            }
        };
        let form = self.index[&node.id].form.clone();
        let value = self.forms.get(&form).and_then(|form| form.values.get(props.name.as_str())).cloned();
        if let Some(control) = self.controls.get_mut(&node.id)
            && control.set_choices(choices, window, cx) {
                control.show(&value.unwrap_or_default(), window, cx);
            }
    }

    /// Makes or updates the view of a table, list, repeater or chart.
    fn place_rows(&mut self, node: &Arc<Node>, window: &mut Window, cx: &mut Context<Self>) {
        if self.index[&node.id].repeated {
            return;
        }
        let page = cx.weak_entity();
        let view = match (self.rows.remove(&node.id), &node.kind) {
            (Some(RowsView::Table(view)), NodeKind::DataTable(_)) => {
                view.update(cx, |view, cx| view.set_node(node.clone(), window, cx));
                RowsView::Table(view)
            }
            (Some(RowsView::List(view)), NodeKind::List(_)) => {
                view.update(cx, |view, cx| view.set_node(node.clone(), cx));
                RowsView::List(view)
            }
            (Some(RowsView::Repeater(view)), NodeKind::Repeater(_)) => {
                view.update(cx, |view, cx| view.set_node(node.clone(), cx));
                RowsView::Repeater(view)
            }
            (Some(RowsView::Chart(view)), kind) if kind.chart().is_some() => {
                view.update(cx, |view, cx| view.set_node(node.clone(), cx));
                RowsView::Chart(view)
            }
            (_, NodeKind::DataTable(_)) => {
                let layout = self.table_layout(&node.id);
                RowsView::Table(cx.new(|cx| TableView::new(page, node.clone(), layout, window, cx)))
            }
            (_, NodeKind::List(_)) => RowsView::List(cx.new(|cx| ListView::new(page, node.clone(), window, cx))),
            (_, NodeKind::Repeater(_)) => RowsView::Repeater(cx.new(|_| RepeaterView::new(page, node.clone(), window))),
            (_, kind) if kind.chart().is_some() => RowsView::Chart(cx.new(|_| ChartView::new(page, node.clone()))),
            _ => return,
        };
        self.rows.insert(node.id.clone(), view);
        self.update_rows(&node.id, cx);
    }

    /// Hands a table, list, repeater or chart the rows it shows.
    fn update_rows(&mut self, id: &NodeId, cx: &mut Context<Self>) {
        let (Some(info), Some(view)) = (self.index.get(id), self.rows.get(id)) else { return };
        let node = info.node.clone();
        let binding = node.kind.rows();
        let rows: Option<Vec<Value>> = binding.and_then(|binding| {
            self.with_scopes(id, None, None, cx, |scopes| binding.resolve(scopes).and_then(|value| rows_of(&value).cloned()))
        });
        let state = match binding {
            None => RowsState::Unbound,
            Some(binding) => {
                let data = self.data.read(cx);
                RowsState::of(binding.source_id().and_then(|source| data.source(source)), rows.as_ref().map(Vec::len))
            }
        };
        let busy = binding
            .and_then(|binding| binding.source_id())
            .and_then(|source| self.data.read(cx).source(source))
            .is_some_and(|source| source.is_loading());
        let items: Vec<Arc<Value>> = rows.unwrap_or_default().into_iter().map(Arc::new).collect();
        match view {
            RowsView::Table(view) => view.clone().update(cx, |view, cx| view.set_rows(items, state, busy, cx)),
            RowsView::List(view) => view.clone().update(cx, |view, cx| view.set_rows(items, state, cx)),
            RowsView::Chart(view) => view.clone().update(cx, |view, cx| view.set_rows(&items, state, cx)),
            RowsView::Repeater(view) => {
                let view = view.clone();
                let cards: Vec<RowDrawn> =
                    items.iter().enumerate().map(|(index, item)| self.draw_row(&node, index, item, cx)).collect();
                view.update(cx, |view, cx| view.set_rows(items, cards, state, cx));
            }
        }
    }

    /// Works out what the nodes of a repeater show on one row.
    fn draw_row(&self, repeater: &Arc<Node>, index: usize, item: &Arc<Value>, cx: &App) -> RowDrawn {
        let mut nodes = HashMap::new();
        self.with_scopes(&repeater.id, Some(item), None, cx, |scopes| {
            for child in &repeater.children {
                child.walk(&mut |node| {
                    if let Some(drawn) = draw_node(node, scopes) {
                        nodes.insert(node.id.clone(), drawn);
                    }
                });
            }
        });
        RowDrawn { index, nodes: Rc::new(nodes) }
    }

    /// Runs `read` with the values the expressions of a node can see.
    fn with_scopes<R>(
        &self, id: &NodeId, item: Option<&Arc<Value>>, value: Option<&Value>, cx: &App, read: impl FnOnce(&Scopes) -> R,
    ) -> R {
        let info = self.index.get(id);
        let overlay_item = info
            .and_then(|info| info.overlay.as_ref())
            .and_then(|overlay| self.overlays.iter().rev().find(|open| open.id == *overlay))
            .and_then(|open| open.item.as_ref());
        // A form's own button reads the form, not the one around it.
        let own_form = info.is_some_and(|info| matches!(info.node.kind, NodeKind::Form(_)));
        let form = if own_form { Some(id) } else { info.map(|info| &info.form) };
        let form = form.and_then(|form| self.forms.get(form));
        read(&Scopes {
            item: item.or(overlay_item).map(|item| &**item),
            form: form.map(|form| &form.values),
            stored: form.map(|form| &form.stored),
            params: Some(&self.params),
            state: Some(&self.state),
            data: Some(self.data.read(cx).values()),
            result: None,
            value,
        })
    }

    /// Works out again what one node shows. Returns whether it changed.
    fn redraw_node(&mut self, id: &NodeId, cx: &App) -> bool {
        let Some(info) = self.index.get(id).filter(|info| !info.repeated) else { return false };
        let node = info.node.clone();
        let drawn = self.with_scopes(id, None, None, cx, |scopes| draw_node(&node, scopes));
        if self.drawn.get(id) == drawn.as_ref() {
            return false;
        }
        match drawn {
            Some(drawn) => self.drawn.insert(id.clone(), drawn),
            None => self.drawn.remove(id),
        };
        true
    }

    /// Works out again everything that reads `scope`. Repeaters do so for all their rows.
    fn scope_changed(&mut self, scope: Scope, form: Option<&NodeId>, cx: &mut Context<Self>) {
        let affected: Vec<NodeId> = self
            .index
            .iter()
            .filter(|(id, info)| {
                info.scopes.contains(scope) && !info.repeated && form.is_none_or(|form| info.form == *form || *id == form)
            })
            .map(|(id, _)| id.clone())
            .collect();
        let mut changed = false;
        for id in affected {
            changed |= self.redraw_node(&id, cx);
        }
        let views: Vec<NodeId> = self
            .rows
            .keys()
            .filter(|id| {
                let Some(info) = self.index.get(*id) else { return false };
                info.node.kind.rows().is_some_and(|rows| rows.scope() == scope && scope != Scope::Data)
                    || matches!(info.node.kind, NodeKind::Repeater(_)) && {
                        let mut reads = false;
                        info.node.walk(&mut |node| {
                            reads |= self.index.get(&node.id).is_some_and(|info| info.scopes.contains(scope));
                        });
                        reads
                    }
            })
            .cloned()
            .collect();
        for id in views {
            self.update_rows(&id, cx);
        }
        if changed {
            cx.notify();
        }
    }

    fn source_changed(&mut self, source: &Text, window: &mut Window, cx: &mut Context<Self>) {
        let reads = |id: &NodeId, info: &NodeInfo| {
            !info.repeated && !id.as_str().is_empty() && info.node.kind.rows().and_then(|rows| rows.source_id()) == Some(source)
        };
        let bound: Vec<Arc<Node>> =
            self.index.iter().filter(|(id, info)| reads(id, info)).map(|(_, info)| info.node.clone()).collect();
        for node in bound {
            if node.kind.control().is_some() {
                self.update_choices(&node, window, cx);
            } else {
                self.update_rows(&node.id, cx);
            }
        }
        self.scope_changed(Scope::Data, None, cx);
        // Data from before stays on screen, so say that it is not the latest.
        let stale = self.data.read(cx).source(source).and_then(|source| match &source.state {
            LoadState::Failed(message) if source.value.is_some() => Some(format!("Couldn’t refresh. {message}")),
            _ => None,
        });
        if let Some(message) = stale {
            self.tell(message, Tone::Danger, window, cx);
        }
        // Defaults that come from data fill in once it is here, unless someone was faster.
        let waiting: Vec<Arc<Node>> = self
            .index
            .values()
            .filter(|info| info.node.kind.control().is_some_and(|props| props.default.scopes().contains(Scope::Data)))
            .map(|info| info.node.clone())
            .collect();
        for node in waiting {
            match self.controls.get(&node.id) {
                Some(control) if control.touched => _ = self.note_stored(&node, cx),
                Some(_) => self.start_control(&node, window, cx),
                None => {}
            }
        }
    }

    /// The text of a node's setting. Only looks up what was worked out before.
    pub(crate) fn text(&self, id: &NodeId, key: FieldKey, template: &Template, row: Option<&RowDrawn>) -> SharedString {
        if !template.is_bound() {
            return shared(template.source());
        }
        let drawn = match row {
            Some(row) => row.nodes.get(id),
            None => self.drawn.get(id),
        };
        match drawn.and_then(|drawn| drawn.texts.get(&key)) {
            Some(text) => text.clone(),
            // A card being built has no row yet, so it shows what it will read.
            None if self.is_building() => shared(template.source()),
            None => SharedString::default(),
        }
    }

    /// The picture at an address, looked up once.
    pub(crate) fn picture(&self, src: &SharedString) -> Option<ImageSource> {
        self.pictures.borrow_mut().entry(src.clone()).or_insert_with(|| self.host.picture(src)).clone()
    }

    // What people do.

    pub(crate) fn choice_confirmed(
        &mut self, id: &NodeId, key: Option<&SharedString>, window: &mut Window, cx: &mut Context<Self>,
    ) {
        let value = key.and_then(|key| serde_json::from_str(key).ok()).unwrap_or(Value::Null);
        self.control_changed(id, value, window, cx);
    }

    pub(crate) fn radio_chosen(&mut self, id: &NodeId, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let value = self.controls.get(id).and_then(|control| control.choices.get(index)).map(|choice| choice.value.clone());
        if let Some(value) = value {
            self.control_changed(id, value, window, cx);
        }
    }

    pub(crate) fn control_changed(&mut self, id: &NodeId, value: Value, window: &mut Window, cx: &mut Context<Self>) {
        let Some(info) = self.index.get(id) else { return };
        let Some(props) = info.node.kind.control() else { return };
        let (form, name, acts) = (info.form.clone(), props.name.to_string(), props.on_change.is_some());
        let state = self.forms.entry(form.clone()).or_default();
        if state.values.get(&name) == Some(&value) {
            return;
        }
        state.values.insert(name, value.clone());
        let had_problem = state.problems.remove(id).is_some();
        if let Some(control) = self.controls.get_mut(id) {
            control.touched = true;
        }
        self.scope_changed(Scope::Form, Some(&form), cx);
        // Text fields draw themselves. The others are drawn from the form's values.
        let drawn_here = !matches!(
            self.index[id].node.kind,
            NodeKind::Input(_) | NodeKind::Textarea(_) | NodeKind::NumberInput(_)
        );
        if drawn_here || had_problem {
            cx.notify();
        }
        if acts {
            self.act(Origin { value: Some(value), ..Origin::of(id, ActionSlot::Change) }, window, cx);
        }
    }

    /// Submits the form around a control, for Enter.
    pub(crate) fn submit_around(&mut self, id: &NodeId, window: &mut Window, cx: &mut Context<Self>) {
        let form = self.index.get(id).map(|info| info.form.clone()).unwrap_or_default();
        if !form.as_str().is_empty() {
            self.act(Origin::of(&form, ActionSlot::Submit), window, cx);
        }
    }

    /// Checks a form. Its problems show next to their controls, and the first gets the focus.
    fn check_form(&mut self, form: &NodeId, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(root) = self.index.get(form).map(|info| info.node.clone()) else { return false };
        let empty = Map::new();
        let values = self.forms.get(form).map_or(&empty, |form| &form.values);
        let mut problems = Vec::new();
        root.walk(&mut |node| {
            let shown = !node.hidden && !self.drawn.get(&node.id).is_some_and(|drawn| drawn.gone);
            let mine = self.index.get(&node.id).is_some_and(|info| info.form == *form);
            if let (Some(props), true, true) = (node.kind.control(), mine, shown) {
                let value = values.get(props.name.as_str()).unwrap_or(&Value::Null);
                if let Some(problem) = form::problem(&node.kind, value) {
                    problems.push((node.id.clone(), SharedString::from(problem)));
                }
            }
        });
        if let Some(control) = problems.first().and_then(|(id, _)| self.controls.get(id)) {
            control.focus(window, cx);
        }
        let fine = problems.is_empty();
        self.forms.entry(form.clone()).or_default().problems = problems.into_iter().collect();
        cx.notify();
        fine
    }

    /// Where the arrangement of a table is kept.
    pub(crate) fn table_layout(&self, node: &NodeId) -> Option<super::table::LayoutStore> {
        if self.is_building() { None } else { self.host.table_layout(node) }
    }

    /// Whether the workflows of this page can be run by whoever is looking.
    pub(crate) fn can_run(&self) -> bool {
        self.host.can_run()
    }

    /// Does what a control is set to do. Nothing happens while the page is being built.
    pub(crate) fn act(&mut self, origin: Origin, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_building() {
            return;
        }
        let Some(action) = self.index.get(&origin.node).and_then(|info| info.node.kind.action(origin.slot)).cloned() else {
            return;
        };
        if origin.slot == ActionSlot::Submit && !self.check_form(&origin.node, window, cx) {
            return;
        }
        if action.runs_workflow() && !self.can_run() {
            self.tell("Sign in to use this.", Tone::Info, window, cx);
            return;
        }
        if let ActionRef::Workflow { confirm: Some(question), .. } = &action {
            let question = self.evaluate(&origin, cx, |scopes| shared(&question.text(scopes)));
            let page = cx.weak_entity();
            window.open_alert_dialog(cx, move |dialog, _, _| {
                let (page, origin, action) = (page.clone(), origin.clone(), action.clone());
                dialog
                    .title(question.clone())
                    .confirm()
                    .ok_text("Continue")
                    .ok_variant(ButtonVariant::Danger)
                    .on_ok(move |_, window, cx| {
                        page.update(cx, |page, cx| page.perform(&origin, &action, window, cx)).ok();
                        true
                    })
            });
            return;
        }
        self.perform(&origin, &action, window, cx);
    }

    fn evaluate<R>(&self, origin: &Origin, cx: &App, read: impl FnOnce(&Scopes) -> R) -> R {
        let item = origin.row.as_ref().map(|(_, item)| item);
        self.with_scopes(&origin.node, item, origin.value.as_ref(), cx, read)
    }

    fn perform(&mut self, origin: &Origin, action: &ActionRef, window: &mut Window, cx: &mut Context<Self>) {
        let effect = match action {
            ActionRef::Workflow { then, .. } => {
                let Some((workflow, mut input)) =
                    self.evaluate(origin, cx, |scopes| action.workflow_call(scopes).map(|(w, input)| (w.clone(), input)))
                else {
                    return;
                };
                if let (ActionRef::Workflow { input: set, .. }, ActionSlot::Bulk(_), Some((_, item))) = (action, origin.slot, &origin.row)
                    && set.is_empty()
                {
                    input = json!({ "rows": item["rows"] });
                }
                let key = origin.key();
                let started = self.runner.update(cx, |runner, cx| runner.start(key.clone(), &workflow, input, cx));
                if started {
                    let item = origin.row.as_ref().map(|(_, item)| item.clone());
                    self.waiting.insert(key, (then.clone(), item));
                    self.redraw_rows(&origin.node, cx);
                }
                return;
            }
            ActionRef::Open { overlay } => {
                let item = origin.row.as_ref().map(|(_, item)| item.clone());
                self.open_overlay(overlay, item, window, cx);
                return;
            }
            ActionRef::Close => Effect::Close,
            ActionRef::Navigate { to } => Effect::Navigate { to: to.clone() },
            ActionRef::SetState { key, value } => Effect::SetState { key: key.clone(), value: value.clone() },
            ActionRef::Refresh { sources } => Effect::Refresh { sources: sources.clone() },
        };
        self.apply(&effect, origin, None, window, cx);
    }

    /// Tells the view of a table that one of its rows started or finished something.
    fn redraw_rows(&self, id: &NodeId, cx: &mut Context<Self>) {
        for (node, view) in &self.rows {
            match view {
                RowsView::Table(view) if node == id => view.update(cx, |view, cx| view.refresh(cx)),
                RowsView::Repeater(view) => view.update(cx, |_, cx| cx.notify()),
                _ => {}
            }
        }
    }

    fn run_finished(&mut self, event: &RunFinished, window: &mut Window, cx: &mut Context<Self>) {
        self.redraw_rows(&event.key.node, cx);
        let Some((effects, item)) = self.waiting.remove(&event.key) else { return };
        let origin = Origin {
            node: event.key.node.clone(),
            slot: event.key.slot,
            row: event.key.row.zip(item),
            value: None,
        };
        match &event.result {
            Ok(output) => {
                for effect in &effects {
                    self.apply(effect, &origin, Some(output), window, cx);
                }
            }
            Err(message) => self.tell(message.clone(), Tone::Danger, window, cx),
        }
        cx.notify();
    }

    fn apply(&mut self, effect: &Effect, origin: &Origin, result: Option<&Value>, window: &mut Window, cx: &mut Context<Self>) {
        let resolve = |this: &Self, cx: &App, template: &Template| {
            this.evaluate(origin, cx, |scopes| template.text(&Scopes { result, ..*scopes }))
        };
        match effect {
            Effect::Refresh { sources } => self.data.update(cx, |data, cx| data.refresh(sources, cx)),
            Effect::Notify { message, tone } => {
                let message = shared(&resolve(self, cx, message));
                self.tell(message, *tone, window, cx);
            }
            Effect::ShowOutput { title } => {
                let title = shared(&resolve(self, cx, title));
                let output = result.map(|result| match result {
                    Value::String(text) => text.clone(),
                    other => serde_json::to_string_pretty(other).unwrap_or_default(),
                });
                show_output(if title.is_empty() { "Result".into() } else { title }, output.unwrap_or_default().into(), window, cx);
            }
            Effect::Close => self.close_overlay(&origin.node, window, cx),
            Effect::Navigate { to } => {
                let to = self.evaluate(origin, cx, |scopes| to.address(&Scopes { result, ..*scopes }));
                self.host.clone().navigate(&to, window, cx);
            }
            Effect::SetState { key, value } => {
                let value = self.evaluate(origin, cx, |scopes| value.resolve(&Scopes { result, ..*scopes }));
                self.set_state(key, value, cx);
            }
            Effect::ResetForm => {
                let info = self.index.get(&origin.node);
                let own = info.is_some_and(|info| matches!(info.node.kind, NodeKind::Form(_)));
                let form = if own { origin.node.clone() } else { info.map(|info| info.form.clone()).unwrap_or_default() };
                self.reset_controls(|info| info.form == form, window, cx);
            }
        }
    }

    fn reset_controls(&mut self, which: impl Fn(&NodeInfo) -> bool, window: &mut Window, cx: &mut Context<Self>) {
        let nodes: Vec<Arc<Node>> = self
            .index
            .values()
            .filter(|info| info.node.kind.control().is_some() && !info.repeated && which(info))
            .map(|info| info.node.clone())
            .collect();
        for node in nodes {
            let form = self.index[&node.id].form.clone();
            if let Some(form) = self.forms.get_mut(&form) {
                form.problems.remove(&node.id);
            }
            self.start_control(&node, window, cx);
        }
        self.scope_changed(Scope::Form, None, cx);
        cx.notify();
    }

    /// Changes a value of the page's state, and everything that reads it.
    pub fn set_state(&mut self, key: &str, value: Value, cx: &mut Context<Self>) {
        if self.state.get(key) == Some(&value) {
            return;
        }
        self.state.insert(key.to_owned(), value);
        self.data.update(cx, |data, cx| data.set_state(&self.state, cx));
        self.scope_changed(Scope::State, None, cx);
        cx.notify();
    }

    /// Loads all the page's data again.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.refresh_sources(&[], cx);
    }

    /// Loads these data sources again, or all of them when none is named.
    pub(crate) fn refresh_sources(&mut self, sources: &[Text], cx: &mut Context<Self>) {
        self.data.update(cx, |data, cx| data.refresh(sources, cx));
    }

    fn tell(&self, message: impl Into<SharedString>, tone: Tone, window: &mut Window, cx: &mut Context<Self>) {
        let kind = match tone {
            Tone::Neutral | Tone::Info => NotificationType::Info,
            Tone::Success => NotificationType::Success,
            Tone::Warning => NotificationType::Warning,
            Tone::Danger => NotificationType::Error,
        };
        window.push_notification(Notification::new().message(message).with_type(kind), cx);
    }

    // Dialogs and sheets.

    fn open_overlay(&mut self, id: &Text, item: Option<Arc<Value>>, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlays.iter().any(|open| open.id == *id) {
            return;
        }
        let Some(overlay) = self.page.overlay(id) else { return };
        let (kind, title) = (overlay.kind, overlay.title.clone());
        self.overlays.push(OpenOverlay { id: id.clone(), item: item.clone(), dialog: None });
        let nodes: Vec<NodeId> =
            self.index.iter().filter(|(_, info)| info.overlay.as_ref() == Some(id)).map(|(id, _)| id.clone()).collect();
        for node in &nodes {
            self.redraw_node(node, cx);
        }
        self.reset_controls(|info| info.overlay.as_ref() == Some(id), window, cx);
        for node in &nodes {
            self.update_rows(node, cx);
        }
        let root = self.page.overlay(id).map(|overlay| overlay.root.id.clone()).unwrap_or_default();
        let title = self.with_scopes(&root, None, None, cx, |scopes| shared(&title.text(scopes)));
        let page = cx.entity();
        let content = cx.new(|cx| OverlayContent {
            page: page.downgrade(),
            id: id.clone(),
            _changes: cx.observe(&page, |_, _, cx| cx.notify()),
        });
        let closed = {
            let (page, id) = (page.downgrade(), id.clone());
            move |cx: &mut App| {
                // Closing can come from the page itself, which is busy until then.
                let (page, id) = (page.clone(), id.clone());
                cx.defer(move |cx| {
                    page.update(cx, |page, cx| {
                        page.overlays.retain(|open| open.id != id);
                        cx.notify();
                    })
                    .ok();
                });
            }
        };
        match kind {
            OverlayKind::Dialog => {
                let dialog = window.open_dialog(cx, move |dialog, window, _| {
                    let closed = closed.clone();
                    dialog.title(title.clone()).w(window.rem_size() * DIALOG).child(content.clone()).on_close(move |_, _, cx| closed(cx))
                });
                if let Some(open) = self.overlays.last_mut() {
                    open.dialog = Some(dialog);
                }
            }
            OverlayKind::Sheet => window.open_sheet(cx, move |sheet, _, _| {
                let closed = closed.clone();
                sheet.title(title.clone()).size(rems(SHEET)).child(content.clone()).on_close(move |_, _, cx| closed(cx))
            }),
        }
        cx.notify();
    }

    /// Closes the dialog or sheet a node is in.
    fn close_overlay(&mut self, node: &NodeId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.index.get(node).and_then(|info| info.overlay.clone()) else { return };
        let Some(at) = self.overlays.iter().position(|open| open.id == id) else { return };
        match self.overlays.remove(at).dialog {
            Some(dialog) => window.close_dialog_by_id(dialog, cx),
            None => window.close_sheet(cx),
        }
        cx.notify();
    }

    pub(crate) fn rows_element(&self, id: &NodeId) -> Option<AnyElement> {
        Some(match self.rows.get(id)? {
            RowsView::Table(view) => view.clone().into_any_element(),
            RowsView::List(view) => view.clone().into_any_element(),
            RowsView::Repeater(view) => view.clone().into_any_element(),
            RowsView::Chart(view) => view.clone().into_any_element(),
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn input_of(&self, id: &str) -> Option<Entity<gpui_kit::component::input::InputState>> {
        self.controls.get(id)?.input()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn form_values(&self, id: &str) -> Option<&Map<String, Value>> {
        self.forms.get(id).map(|form| &form.values)
    }
}

/// Shows what a workflow returned.
fn show_output(title: SharedString, output: SharedString, window: &mut Window, cx: &mut App) {
    window.open_dialog(cx, move |dialog, window, cx| {
        dialog.title(title.clone()).w(window.rem_size() * OUTPUT).child(
            div()
                .id("workflow-output")
                .max_h(rems(28.))
                .p_3()
                .rounded_md()
                .bg(cx.theme().muted)
                .font_family(cx.theme().mono_font_family.clone())
                .text_sm()
                .overflow_y_scrollbar()
                .child(super::nodes::said(output.clone())),
        )
    });
}

/// What an open dialog or sheet shows: its part of the page.
struct OverlayContent {
    page: WeakEntity<PageView>,
    id: Text,
    _changes: Subscription,
}

impl Render for OverlayContent {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = self.page.update(cx, |page, cx| {
            let root = page.page.overlay(&self.id)?.root.clone();
            Some(page.node(&root, None, window, cx))
        });
        div().w_full().children(content.ok().flatten())
    }
}

impl Render for PageView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shown = self.shown.as_ref().and_then(|id| self.page.overlay(id)).map(|overlay| overlay.root.clone());
        let root = shown.unwrap_or_else(|| self.page.root.clone());
        let page = cx.weak_entity();
        let (current, fixed) = (self.breakpoint, self.fixed_breakpoint.is_some());
        v_flex()
            .relative()
            .w_full()
            .child(self.node(&root, None, window, cx))
            // Measures the room the page really has, which is not the window's.
            .child(
                canvas(
                    move |bounds, window, cx| {
                        // Larger text needs the narrower layout sooner.
                        let width = bounds.size.width / window.rem_size() * 16.;
                        let breakpoint = Breakpoint::for_width(width);
                        if !fixed && breakpoint != current {
                            cx.defer(move |cx| {
                                page.update(cx, |page, cx| {
                                    page.breakpoint = breakpoint;
                                    cx.notify();
                                })
                                .ok();
                            });
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
    }
}
