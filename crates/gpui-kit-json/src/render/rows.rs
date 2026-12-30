//! Tables, lists and repeaters. They draw only the rows in view, from text that was worked out when the
//! rows arrived.

use super::page::{Origin, PageView, RowDrawn};
use super::style::{icon, shared};
use super::table::{BulkAction, LayoutStore, Offer, RecordColumn, RecordTable, RecordTableSpec, RecordTableState, RowAction};
use crate::binding::{split_path, walk};
use crate::project::{RowsState, cell, row_keys, sort_value};
use crate::{
    ActionItem, ActionSlot, ButtonLook, ColumnFormat, DataTableProps, FieldKey, Height, ListProps, Node, NodeId, NodeKind,
    RepeaterProps, Scopes, Text, TextAlign, Width,
};
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IndexPath, Sizable as _,
    alert::Alert,
    button::{Button, ButtonVariants as _},
    h_flex,
    list::{List, ListDelegate, ListItem, ListState},
    skeleton::Skeleton,
    tag::Tag,
    v_flex,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ListAlignment, ListOffset, ParentElement as _, Pixels, Render, SharedString, Styled as _, Task, WeakEntity, Window,
    div, list, prelude::FluentBuilder as _, rems,
};
use serde_json::{Value, json};
use std::rc::Rc;
use std::sync::Arc;

/// The sizes of a table in rems: the table itself only takes pixels, which do not grow with the text.
const ROW_HEIGHT: f32 = 2.;
const COLUMN_WIDTH: f32 = 11.;
/// How far beyond what is in view a repeater draws its cards, in rems.
const OVERDRAW: f32 = 25.;
/// How many rows a table shows before it scrolls, when the page does not say how tall it is.
const ROWS_SHOWN: usize = 12;
/// Repeaters with more rows than this scroll in a frame of their own and draw only what is in view.
const REPEAT_ALL: usize = 24;

pub(crate) fn legend_item(name: SharedString, color: Hsla, cx: &App) -> AnyElement {
    h_flex()
        .gap_1p5()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(div().size_2p5().rounded_sm().bg(color))
        .child(super::nodes::said(name))
        .into_any_element()
}

/// What stands in for the rows of `node` when they are not there: why, in words, and a way to try again.
pub(crate) fn rows_message(
    page: &WeakEntity<PageView>, node: &Arc<Node>, state: &RowsState, empty: SharedString, cx: &App,
) -> AnyElement {
    let id = SharedString::from(format!("{}-state", node.id));
    let quiet = |text: SharedString| {
        div().py_6().text_sm().text_color(cx.theme().muted_foreground).child(super::nodes::said(text)).into_any_element()
    };
    match state {
        RowsState::Failed(message) => {
            let message = shared(message);
            let source = node.kind.rows().and_then(|rows| rows.source_id()).cloned();
            let page = page.clone();
            v_flex()
                .w_full()
                .items_start()
                .gap_2()
                .child(Alert::error(id.clone(), message.clone()).title("Couldn’t load this"))
                .children(source.map(|source| {
                    Button::new(SharedString::from(format!("{id}-retry"))).outline().label("Try again").on_click(
                        move |_, _, cx| {
                            page.update(cx, |page, cx| page.refresh_sources(std::slice::from_ref(&source), cx)).ok();
                        },
                    )
                }))
                .test_text(message)
                .into_any_element()
        }
        RowsState::Unbound => quiet("Choose the data to show.".into()),
        _ => quiet(if empty.is_empty() { "Nothing here yet.".into() } else { empty }),
    }
}

/// A button of a table, in its look.
pub(crate) fn styled_button(id: SharedString, label: SharedString, icon_name: &Text, look: ButtonLook) -> Button {
    let button = Button::new(id);
    let button = if icon_name.is_empty() { button } else { button.icon(icon(icon_name)) };
    let button = if label.is_empty() { button } else { button.label(label) };
    match look {
        ButtonLook::Secondary => button.secondary(),
        ButtonLook::Primary => button.primary(),
        ButtonLook::Danger => button.danger(),
        ButtonLook::Outline => button.outline(),
        ButtonLook::Ghost => button.ghost(),
        ButtonLook::Link => button.link(),
    }
}

/// Whether an item's action is running, and whether whoever is looking may use it.
fn item_state(page: &WeakEntity<PageView>, item: &ActionItem, node: &NodeId, slot: ActionSlot, row: Option<usize>, cx: &App) -> (bool, bool) {
    let Some(page) = page.upgrade() else { return (false, false) };
    let page = page.read(cx);
    let running = page.runner.read(cx).is_running(&super::RunKey { node: node.clone(), slot, row });
    let allowed = page.can_run() || !item.on_click.as_ref().is_some_and(|action| action.runs_workflow());
    (running, allowed && item.on_click.is_some())
}

// Tables.

/// A row of a page's table: where it is in the data, what tells it apart, and what it holds.
struct Row {
    index: usize,
    key: SharedString,
    item: Arc<Value>,
}

pub(crate) struct TableView {
    page: WeakEntity<PageView>,
    node: Arc<Node>,
    table: Entity<RecordTableState<Row>>,
    state: RowsState,
    busy: bool,
}

/// How an item of a table can be used now. What a visitor may not run is not shown.
fn offer(page: &WeakEntity<PageView>, item: &ActionItem, node: &NodeId, slot: ActionSlot, row: Option<usize>, cx: &App) -> Offer {
    match item_state(page, item, node, slot, row, cx) {
        (true, _) => Offer::Running,
        (_, true) => Offer::Yes,
        _ if item.on_click.is_some() => Offer::No,
        _ => Offer::Disabled,
    }
}

fn label(page: &WeakEntity<PageView>, node: &NodeId, key: FieldKey, template: &crate::Template, cx: &App) -> SharedString {
    page.upgrade().map(|page| page.read(cx).text(node, key, template, None)).unwrap_or_default()
}

/// The table a `DataTable` node stands for.
fn table_spec(
    page: &WeakEntity<PageView>, node: &Arc<Node>, props: &DataTableProps, layout: Option<LayoutStore>, cx: &App,
) -> RecordTableSpec<Row> {
    let id = node.id.clone();
    let columns = props.columns.iter().enumerate().map(|(index, column)| {
        let (path, format) = (split_path(&column.field), column.format);
        let sorted = path.clone();
        let name = if column.label.is_empty() { &column.field } else { &column.label };
        // The same field may be shown twice, in two formats.
        let again = props.columns[..index].iter().filter(|other| other.field == column.field).count();
        let key = if again == 0 { column.field.to_string() } else { format!("{}~{again}", column.field) };
        let shown = RecordColumn::new(key, shared(name), move |row: &Row| shared(&cell(walk(&row.item, &path), format)))
            .sort_by(move |row| sort_value(walk(&row.item, &sorted), format))
            .sortable(column.sortable)
            .width(column.width.and_then(Width::rems).unwrap_or(COLUMN_WIDTH))
            .align(match column.align {
                Some(TextAlign::Right) => gpui_kit::TextAlign::Right,
                Some(TextAlign::Center) => gpui_kit::TextAlign::Center,
                None if format == ColumnFormat::Number => gpui_kit::TextAlign::Right,
                _ => gpui_kit::TextAlign::Left,
            });
        if format != ColumnFormat::Tag || (index == 0 && props.on_row_click.is_some()) {
            return shown;
        }
        let path = split_path(&column.field);
        shown.cell(move |row, _, _| match shared(&cell(walk(&row.item, &path), format)) {
            text if text.is_empty() => div().into_any_element(),
            text => Tag::secondary().small().child(super::nodes::said(text)).into_any_element(),
        })
    });
    let first = props.columns.first().map(|column| (split_path(&column.field), column.format));
    let name = move |row: &Row| {
        let text = first.as_ref().map(|(path, format)| cell(walk(&row.item, path), *format)).unwrap_or_default();
        if text.is_empty() { format!("row {}", row.index + 1).into() } else { shared(&text) }
    };
    let title = label(page, &id, FieldKey("title", 0), &props.title, cx);
    let search = if title.is_empty() { "Search rows".to_owned() } else { format!("Search {title}") };
    let title = if title.is_empty() { "Data table".into() } else { title };
    let mut spec = RecordTableSpec::new(title, |row: &Row| row.key.clone(), name, columns.collect())
        .row_height(ROW_HEIGHT)
        .selectable(props.selectable);
    if props.searchable {
        spec = spec.searchable(search);
    }
    if let Some(layout) = layout {
        spec = spec.layout(layout);
    }
    let act = |slot: ActionSlot| {
        let (page, node) = (page.clone(), id.clone());
        move |row: &Rc<Row>, window: &mut Window, cx: &mut App| {
            let origin = Origin::on_row(&node, slot, row.index, row.item.clone());
            page.update(cx, |page, cx| page.act(origin, window, cx)).ok();
        }
    };
    if props.on_row_click.is_some() {
        spec = spec.on_open(act(ActionSlot::Click));
    }
    let alone = props.row_actions.len() == 1;
    for (index, item) in props.row_actions.iter().enumerate() {
        let slot = ActionSlot::Row(index as u16);
        let mut action = RowAction::new(format!("{id}-row-{index}"), "", act(slot));
        if !item.icon.is_empty() {
            action = action.icon(icon(&item.icon));
        }
        if item.look == ButtonLook::Danger {
            action = action.danger();
        }
        if alone || item.look == ButtonLook::Primary {
            action = action.primary();
        }
        let (named, offered) = ((page.clone(), id.clone(), item.clone()), (page.clone(), id.clone(), item.clone()));
        spec = spec.row_action(
            action
                .label_by(item.label.source().chars().count(), move |_, cx| {
                    label(&named.0, &named.1, FieldKey("row_action", index as u16), &named.2.label, cx)
                })
                .offer(move |row, cx| offer(&offered.0, &offered.2, &offered.1, slot, Some(row.index), cx)),
        );
    }
    for (index, item) in props.bulk_actions.iter().enumerate() {
        let slot = ActionSlot::Bulk(index as u16);
        let (page_of, node_of) = (page.clone(), id.clone());
        let mut action = BulkAction::all(format!("{id}-{index}"), "", move |rows: Vec<Rc<Row>>, window, cx| {
            let rows: Vec<&Value> = rows.iter().map(|row| &*row.item).collect();
            let item = Arc::new(json!({ "count": rows.len(), "rows": rows }));
            page_of.update(cx, |page, cx| page.act(Origin::on_row(&node_of, slot, 0, item), window, cx)).ok();
        });
        if !item.icon.is_empty() {
            action = action.icon(icon(&item.icon));
        }
        if item.look == ButtonLook::Danger {
            action = action.danger();
        }
        let (named, offered) = ((page.clone(), id.clone(), item.clone()), (page.clone(), id.clone(), item.clone()));
        spec = spec.bulk_action(
            action
                .label_by(move |cx| label(&named.0, &named.1, FieldKey("bulk_action", index as u16), &named.2.label, cx))
                .offer(move |cx| offer(&offered.0, &offered.2, &offered.1, slot, Some(0), cx)),
        );
    }
    spec
}

impl TableView {
    pub fn new(
        page: WeakEntity<PageView>, node: Arc<Node>, layout: Option<LayoutStore>, window: &mut Window, cx: &mut Context<Self>,
    ) -> Self {
        let none = DataTableProps::default();
        let props = if let NodeKind::DataTable(props) = &node.kind { props } else { &none };
        // The page is making this view, so its texts are read once it is done.
        let spec = table_spec(&WeakEntity::new_invalid(), &node, props, layout, cx);
        let table = cx.new(|cx| RecordTableState::new(spec, window, cx));
        cx.defer_in(window, |this, window, cx| this.describe(window, cx));
        Self { page, node, table, state: RowsState::Unbound, busy: false }
    }

    fn describe(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let node = self.node.clone();
        let NodeKind::DataTable(props) = &node.kind else { return };
        let spec = table_spec(&self.page, &node, props, None, cx);
        self.table.update(cx, |table, cx| table.set_spec(spec, window, cx));
    }

    pub fn set_node(&mut self, node: Arc<Node>, window: &mut Window, cx: &mut Context<Self>) {
        self.node = node;
        cx.defer_in(window, |this, window, cx| this.describe(window, cx));
        cx.notify();
    }

    pub fn set_rows(&mut self, items: Vec<Arc<Value>>, state: RowsState, busy: bool, cx: &mut Context<Self>) {
        let named = if let NodeKind::DataTable(props) = &self.node.kind { &*props.row_key } else { "" };
        let keys = row_keys(&items, named);
        let rows = items.into_iter().zip(keys).enumerate().map(|(index, (item, key))| Row { index, key: key.into(), item });
        let rows: Vec<Row> = rows.collect();
        self.table.update(cx, |table, cx| table.set_rows(rows, cx));
        self.state = state;
        self.busy = busy;
        cx.notify();
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.table.update(cx, |table, cx| table.redraw(cx));
        cx.notify();
    }
}

impl Render for TableView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let node = self.node.clone();
        let NodeKind::DataTable(props) = &node.kind else { return div().into_any_element() };
        let title = label(&self.page, &node.id, FieldKey("title", 0), &props.title, cx);
        let title = (!title.is_empty())
            .then(|| div().font_weight(FontWeight::MEDIUM).child(super::nodes::said(title)));
        let mut table = RecordTable::new(&self.table)
            .loading(self.state == RowsState::Loading)
            .busy(self.busy)
            .max_rows(ROWS_SHOWN)
            .height(node.style.height.and_then(Height::rems));
        for (index, item) in props.toolbar.iter().enumerate() {
            let slot = ActionSlot::Toolbar(index as u16);
            let (running, usable) = item_state(&self.page, item, &node.id, slot, None, cx);
            let label = label(&self.page, &node.id, FieldKey("toolbar", index as u16), &item.label, cx);
            let (page, id) = (self.page.clone(), node.id.clone());
            table = table.command(
                styled_button(format!("{}-toolbar-{index}", node.id).into(), label, &item.icon, item.look)
                    .loading(running)
                    .disabled(running || !usable)
                    .on_click(move |_, window, cx| {
                        page.update(cx, |page, cx| page.act(Origin::of(&id, slot), window, cx)).ok();
                    }),
            );
        }
        let column = v_flex().w_full().min_w_0().gap_3().children(title);
        let message = match &self.state {
            RowsState::Ready if props.columns.is_empty() => {
                let text = "Add a column to see the rows.".into();
                return column.child(rows_message(&self.page, &node, &RowsState::Empty, text, cx)).into_any_element();
            }
            RowsState::Ready | RowsState::Loading => None,
            state => {
                let empty = label(&self.page, &node.id, FieldKey("empty", 0), &props.empty, cx);
                Some(rows_message(&self.page, &node, state, empty, cx))
            }
        };
        column.child(message.into_iter().fold(table, RecordTable::empty)).into_any_element()
    }
}

// Lists.

struct Line {
    title: SharedString,
    description: SharedString,
    searched: String,
}

pub(crate) struct Lines {
    page: WeakEntity<PageView>,
    node: Arc<Node>,
    items: Vec<Arc<Value>>,
    lines: Vec<Line>,
    visible: Vec<usize>,
    query: String,
    selected: Option<IndexPath>,
}

impl Lines {
    fn props(&self) -> Option<&ListProps> {
        match &self.node.kind {
            NodeKind::List(props) => Some(props),
            _ => None,
        }
    }

    fn filter(&mut self) {
        let query = self.query.trim().to_lowercase();
        self.visible = (0..self.lines.len()).filter(|index| self.lines[*index].searched.contains(&query)).collect();
    }

    fn project(&mut self) {
        let Some(props) = self.props() else { return };
        self.lines = self
            .items
            .iter()
            .map(|item| {
                let scopes = Scopes { item: Some(item), ..Default::default() };
                let mut title = props.title.text(&scopes);
                // A list of plain texts needs no title set to show them.
                if title.is_empty() && !item.is_object() && !item.is_array() {
                    title = crate::binding::display(item).into();
                }
                let description = props.description.text(&scopes);
                Line {
                    searched: format!("{title}\n{description}").to_lowercase(),
                    title: shared(&title),
                    description: shared(&description),
                }
            })
            .collect();
        self.filter();
    }
}

impl ListDelegate for Lines {
    type Item = ListItem;

    fn items_count(&self, _: usize, _: &App) -> usize {
        self.visible.len()
    }

    fn perform_search(&mut self, query: &str, _: &mut Window, cx: &mut Context<ListState<Self>>) -> Task<()> {
        self.query = query.to_owned();
        self.filter();
        cx.notify();
        Task::ready(())
    }

    fn render_item(&mut self, at: IndexPath, _: &mut Window, cx: &mut Context<ListState<Self>>) -> Option<ListItem> {
        let line = self.lines.get(*self.visible.get(at.row)?)?;
        let acts = self.props().is_some_and(|props| props.on_click.is_some());
        Some(
            ListItem::new(SharedString::from(format!("{}-{}", self.node.id, at.row)))
                .accessibility_label(line.title.clone())
                .selected(acts && self.selected == Some(at))
                .child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .child(div().truncate().child(line.title.clone()).test_text(line.title.clone()))
                        .when(!line.description.is_empty(), |item| {
                            item.child(
                                div()
                                    .truncate()
                                    .text_sm()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(line.description.clone())
                                    .test_text(line.description.clone()),
                            )
                        }),
                ),
        )
    }

    fn set_selected_index(&mut self, at: Option<IndexPath>, _: &mut Window, cx: &mut Context<ListState<Self>>) {
        self.selected = at;
        cx.notify();
    }

    fn confirm(&mut self, _: bool, window: &mut Window, cx: &mut Context<ListState<Self>>) {
        let Some(row) = self.selected.and_then(|at| self.visible.get(at.row)).copied() else { return };
        let (page, node, item) = (self.page.clone(), self.node.id.clone(), self.items[row].clone());
        window.defer(cx, move |window, cx| {
            let origin = Origin::on_row(&node, ActionSlot::Click, row, item);
            page.update(cx, |page, cx| page.act(origin, window, cx)).ok();
        });
    }

    fn render_empty(&mut self, _: &mut Window, cx: &mut Context<ListState<Self>>) -> impl IntoElement {
        div()
            .p_4()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child(super::nodes::said("Nothing matches the search.".into()))
    }
}

pub(crate) struct ListView {
    page: WeakEntity<PageView>,
    node: Arc<Node>,
    list: Entity<ListState<Lines>>,
    state: RowsState,
}

impl ListView {
    pub fn new(page: WeakEntity<PageView>, node: Arc<Node>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let lines = Lines {
            page: page.clone(),
            node: node.clone(),
            items: Vec::new(),
            lines: Vec::new(),
            visible: Vec::new(),
            query: String::new(),
            selected: None,
        };
        let searchable = lines.props().is_some_and(|props| props.searchable);
        let list = cx.new(|cx| ListState::new(lines, window, cx).searchable(searchable));
        Self { page, node, list, state: RowsState::Unbound }
    }

    pub fn set_node(&mut self, node: Arc<Node>, cx: &mut Context<Self>) {
        self.node = node.clone();
        self.list.update(cx, |list, cx| {
            let lines = list.delegate_mut();
            lines.node = node;
            lines.project();
            let searchable = lines.props().is_some_and(|props| props.searchable);
            list.set_searchable(searchable, cx);
            cx.notify();
        });
        cx.notify();
    }

    pub fn set_rows(&mut self, items: Vec<Arc<Value>>, state: RowsState, cx: &mut Context<Self>) {
        self.list.update(cx, |list, cx| {
            let lines = list.delegate_mut();
            lines.items = items;
            lines.project();
            cx.notify();
        });
        self.state = state;
        cx.notify();
    }
}

impl Render for ListView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let node = self.node.clone();
        let NodeKind::List(props) = &node.kind else { return div().into_any_element() };
        match &self.state {
            RowsState::Ready => {
                let line = if props.description.is_empty() { 2.25 } else { 3.5 };
                let search = if props.searchable { 2.75 } else { 0. };
                let shown = self.list.read(cx).delegate().visible.len().clamp(1, ROWS_SHOWN) as f32;
                let height = node.style.height.and_then(Height::rems).unwrap_or(shown * line + search + 0.75);
                div()
                    .w_full()
                    .h(rems(height))
                    .border_1()
                    .border_color(cx.theme().border)
                    .rounded(cx.theme().radius)
                    .overflow_hidden()
                    .child(List::new(&self.list).size_full().p_1().search_placeholder("Search list"))
                    .into_any_element()
            }
            RowsState::Loading => {
                v_flex().gap_2().children((0..3).map(|_| Skeleton::new().h_8().w_full())).into_any_element()
            }
            state => rows_message(&self.page, &node, state, shared(props.empty.source()), cx),
        }
    }
}

// Repeaters.

pub(crate) struct RepeaterView {
    page: WeakEntity<PageView>,
    node: Arc<Node>,
    items: Vec<Arc<Value>>,
    cards: Rc<Vec<RowDrawn>>,
    state: RowsState,
    columns: usize,
    scroll: gpui_kit::ListState,
    /// The size of a rem that the cards were measured with.
    rem: Pixels,
}

impl RepeaterView {
    pub fn new(page: WeakEntity<PageView>, node: Arc<Node>, window: &Window) -> Self {
        let rem = window.rem_size();
        Self {
            page,
            node,
            items: Vec::new(),
            cards: Rc::default(),
            state: RowsState::Unbound,
            columns: 1,
            scroll: gpui_kit::ListState::new(0, ListAlignment::Top, rem * OVERDRAW),
            rem,
        }
    }

    /// Measures the cards again when the size of the text changed, and stays at the same card.
    fn follow_rem(&mut self, rem: Pixels) {
        if self.rem == rem {
            return;
        }
        let top = self.scroll.logical_scroll_top();
        let offset_in_item = top.offset_in_item * (rem / self.rem);
        self.rem = rem;
        self.scroll = gpui_kit::ListState::new(
            self.items.len().div_ceil(self.columns), ListAlignment::Top, rem * OVERDRAW,
        );
        self.scroll.scroll_to(ListOffset { offset_in_item, ..top });
    }

    pub fn set_node(&mut self, node: Arc<Node>, cx: &mut Context<Self>) {
        self.node = node;
        self.scroll.remeasure();
        cx.notify();
    }

    pub fn set_rows(&mut self, items: Vec<Arc<Value>>, cards: Vec<RowDrawn>, state: RowsState, cx: &mut Context<Self>) {
        // The same number of rows keeps the scroll position, as after a refresh.
        if items.len() != self.items.len() {
            self.scroll.reset(items.len().div_ceil(self.columns));
        } else {
            self.scroll.remeasure();
        }
        self.items = items;
        self.cards = Rc::new(cards);
        self.state = state;
        cx.notify();
    }

    fn props(&self) -> Option<&RepeaterProps> {
        match &self.node.kind {
            NodeKind::Repeater(props) => Some(props),
            _ => None,
        }
    }
}

/// One line of cards.
fn card_line(
    page: &WeakEntity<PageView>, node: &Arc<Node>, items: &[Arc<Value>], cards: &[RowDrawn], columns: usize, gap: f32,
    window: &mut Window, cx: &mut App,
) -> AnyElement {
    let mut line = div().w_full().grid().grid_cols(columns as u16).gap(rems(gap));
    for (card, item) in cards.iter().zip(items) {
        let children: Vec<AnyElement> = page
            .update(cx, |page, cx| {
                node.children.iter().map(|child| page.node(child, Some((card, item)), window, cx)).collect()
            })
            .unwrap_or_default();
        line = line.child(
            v_flex()
                .id(SharedString::from(format!("{}-card-{}", node.id, card.index)))
                .min_w_0()
                .gap_2()
                .children(children),
        );
    }
    line.into_any_element()
}

impl Render for RepeaterView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.follow_rem(window.rem_size());
        let Some(props) = self.props() else { return div().into_any_element() };
        let empty = shared(props.empty.source());
        let breakpoint = self.page.upgrade().map(|page| page.read(cx).breakpoint).unwrap_or(crate::Breakpoint::Expanded);
        let columns = usize::from(props.columns.at(breakpoint));
        if columns != self.columns {
            self.columns = columns;
            self.scroll.reset(self.items.len().div_ceil(columns));
        }
        let gap = self.node.style.gap.map_or(1., crate::Space::rems);
        match &self.state {
            RowsState::Ready if self.items.len() <= REPEAT_ALL => {
                let lines: Vec<AnyElement> = self
                    .items
                    .chunks(columns)
                    .zip(self.cards.chunks(columns))
                    .map(|(items, cards)| card_line(&self.page, &self.node, items, cards, columns, gap, window, cx))
                    .collect();
                v_flex().w_full().gap(rems(gap)).children(lines).into_any_element()
            }
            RowsState::Ready => {
                let (page, node, items, cards) =
                    (self.page.clone(), self.node.clone(), self.items.clone(), self.cards.clone());
                let height = self.node.style.height.and_then(Height::rems).unwrap_or(36.);
                div()
                    .w_full()
                    .h(rems(height))
                    .child(
                        list(self.scroll.clone(), move |line, window, cx| {
                            let start = line * columns;
                            let end = (start + columns).min(items.len());
                            let line = card_line(&page, &node, &items[start..end], &cards[start..end], columns, gap, window, cx);
                            div().w_full().pb(rems(gap)).child(line).into_any_element()
                        })
                        .size_full(),
                    )
                    .into_any_element()
            }
            RowsState::Loading => div()
                .w_full()
                .grid()
                .grid_cols(columns as u16)
                .gap(rems(gap))
                .children((0..columns).map(|_| Skeleton::new().h_24().w_full().rounded_md()))
                .into_any_element(),
            state => rows_message(&self.page, &self.node, state, empty, cx),
        }
    }
}
