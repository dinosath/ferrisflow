//! Tables, lists and repeaters. They draw only the rows in view, from text that was worked out when the
//! rows arrived.

use super::page::{Origin, PageView, RowDrawn};
use super::style::{icon, shared};
use crate::project::{RowsState, TableRows};
use crate::{
    ActionItem, ActionSlot, ButtonLook, ColumnFormat, DataTableProps, FieldKey, Height, ListProps, Node, NodeId, NodeKind,
    RepeaterProps, Scopes, Text, TextAlign, Width,
};
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IndexPath, Sizable as _, Size,
    alert::Alert,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    list::{List, ListDelegate, ListItem, ListState},
    skeleton::Skeleton,
    table::{Column, ColumnSort, DataTable, TableDelegate, TableState},
    tag::Tag,
    v_flex,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Edges, Entity, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ListAlignment, ListOffset, ParentElement as _, Pixels, Render, SharedString, Styled as _, Subscription, Task, WeakEntity, Window,
    div, list, prelude::FluentBuilder as _, rems,
};
use serde_json::Value;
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

pub(crate) struct Rows {
    page: WeakEntity<PageView>,
    node: Arc<Node>,
    columns: Vec<Column>,
    items: Vec<Arc<Value>>,
    cells: TableRows,
    visible: Vec<usize>,
    query: String,
    sort: Option<(usize, bool)>,
    /// The size of a rem that the columns were made for.
    rem: Pixels,
}

impl Rows {
    fn props(&self) -> Option<&DataTableProps> {
        match &self.node.kind {
            NodeKind::DataTable(props) => Some(props),
            _ => None,
        }
    }

    fn filter(&mut self) {
        self.visible = self.cells.visible(&self.query, self.sort);
    }

    fn project(&mut self) {
        let rows: Vec<&Value> = self.items.iter().map(|item| &**item).collect();
        let Some(props) = self.props() else { return };
        self.cells = TableRows::new(&props.columns, rows);
        self.filter();
    }

    fn set_columns(&mut self) {
        let Some(props) = self.props() else { return };
        let mut columns: Vec<Column> = props
            .columns
            .iter()
            .enumerate()
            .map(|(index, column)| {
                let name = if column.label.is_empty() { &column.field } else { &column.label };
                let width = column.width.and_then(Width::rems).unwrap_or(COLUMN_WIDTH);
                let mut table_column = self.column_of(format!("{index}-{}", column.field), shared(name), width);
                if column.sortable {
                    table_column = table_column.sortable();
                    table_column.sort = Some(match self.sort {
                        Some((sorted, true)) if sorted == index => ColumnSort::Descending,
                        Some((sorted, false)) if sorted == index => ColumnSort::Ascending,
                        _ => ColumnSort::Default,
                    });
                }
                match column.align {
                    Some(TextAlign::Right) => table_column.text_right(),
                    Some(TextAlign::Center) => table_column.text_center(),
                    None if column.format == ColumnFormat::Number => table_column.text_right(),
                    _ => table_column,
                }
            })
            .collect();
        if !props.row_actions.is_empty() {
            let width: f32 = props.row_actions.iter().map(|item| 2.75 + 0.5 * item.label.source().chars().count() as f32).sum();
            columns.push(self.column_of("actions".into(), "".into(), width + 1.).resizable(false).selectable(false));
        }
        self.columns = columns;
    }

    /// A column that is `width` rems wide.
    fn column_of(&self, key: String, name: SharedString, width: f32) -> Column {
        let rem = self.rem;
        let paddings = Edges { top: rem * 0.25, bottom: rem * 0.25, left: rem * 0.5, right: rem * 0.5 };
        Column::new(key, name).min_width(rem * 1.25).max_width(rem * 75.).width(rem * width).paddings(paddings)
    }

    fn row_actions(&self, row: usize, cx: &App) -> AnyElement {
        let (Some(props), Some(item)) = (self.props(), self.items.get(row)) else { return div().into_any_element() };
        let page = self.page.upgrade();
        h_flex()
            .gap_1()
            .justify_end()
            .children(props.row_actions.iter().enumerate().map(|(index, action)| {
                let slot = ActionSlot::Row(index as u16);
                let (running, usable) = item_state(&self.page, action, &self.node.id, slot, Some(row), cx);
                let label = page.as_ref().map_or_else(SharedString::default, |page| {
                    page.read(cx).text(&self.node.id, FieldKey("row_action", index as u16), &action.label, None)
                });
                let id = SharedString::from(format!("{}-row-{row}-{index}", self.node.id));
                let (page, node, item) = (self.page.clone(), self.node.id.clone(), item.clone());
                styled_button(id, label, &action.icon, action.look).small().loading(running).disabled(running || !usable).on_click(
                    move |_, window, cx| {
                        let origin = Origin::on_row(&node, slot, row, item.clone());
                        page.update(cx, |page, cx| page.act(origin, window, cx)).ok();
                    },
                )
            }))
            .into_any_element()
    }
}

impl TableDelegate for Rows {
    fn columns_count(&self, _: &App) -> usize {
        self.columns.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.visible.len()
    }

    fn column(&self, index: usize, _: &App) -> Column {
        self.columns[index].clone()
    }

    fn perform_sort(&mut self, column: usize, sort: ColumnSort, _: &mut Window, cx: &mut Context<TableState<Self>>) {
        self.sort = match sort {
            ColumnSort::Default => None,
            ColumnSort::Ascending => Some((column, false)),
            ColumnSort::Descending => Some((column, true)),
        };
        self.filter();
        cx.notify();
    }

    fn render_td(&mut self, line: usize, column: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        let Some(&row) = self.visible.get(line) else { return div().into_any_element() };
        let Some(props) = self.props() else { return div().into_any_element() };
        let Some(settings) = props.columns.get(column) else { return self.row_actions(row, cx) };
        let text = shared(&self.cells.cell(row, column));
        if column == 0 && props.on_row_click.is_some() {
            let (page, node, item) = (self.page.clone(), self.node.id.clone(), self.items[row].clone());
            let open = Button::new(SharedString::from(format!("{}-open-{row}", self.node.id)))
                .link()
                .small()
                .px_0()
                .max_w_full()
                .label(text)
                .on_click(move |_, window, cx| {
                    let origin = Origin::on_row(&node, ActionSlot::Click, row, item.clone());
                    page.update(cx, |page, cx| page.act(origin, window, cx)).ok();
                });
            // In line with the heading above it, like the text of the other cells.
            return h_flex().size_full().min_w_0().justify_start().child(open).into_any_element();
        }
        if settings.format == ColumnFormat::Tag && !text.is_empty() {
            return Tag::secondary().small().child(super::nodes::said(text)).into_any_element();
        }
        div().w_full().min_w_0().truncate().child(text.clone()).test_text(text).into_any_element()
    }

    fn cell_label(&self, line: usize, column: usize, _: &App) -> Option<SharedString> {
        let row = *self.visible.get(line)?;
        self.props()?.columns.get(column).map(|_| shared(&self.cells.cell(row, column)))
    }

    fn cell_text(&self, line: usize, column: usize, _: &App) -> String {
        self.visible.get(line).map(|row| self.cells.cell(*row, column).to_string()).unwrap_or_default()
    }

    fn render_empty(&mut self, _: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        div()
            .p_6()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child(super::nodes::said("No rows match the search.".into()))
    }
}

pub(crate) struct TableView {
    page: WeakEntity<PageView>,
    node: Arc<Node>,
    table: Entity<TableState<Rows>>,
    search: Entity<InputState>,
    state: RowsState,
    busy: bool,
    _search: Subscription,
}

impl TableView {
    pub fn new(page: WeakEntity<PageView>, node: Arc<Node>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut rows = Rows {
            page: page.clone(),
            node: node.clone(),
            columns: Vec::new(),
            items: Vec::new(),
            cells: TableRows::default(),
            visible: Vec::new(),
            query: String::new(),
            sort: None,
            rem: window.rem_size(),
        };
        rows.set_columns();
        let table = cx.new(|cx| TableState::new(rows, window, cx).sortable(true).col_selectable(false));
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        let searched = cx.subscribe(&search, |this, search, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                let query = search.read(cx).value().to_string();
                this.table.update(cx, |table, cx| {
                    let rows = table.delegate_mut();
                    rows.query = query;
                    rows.filter();
                    cx.notify();
                });
                cx.notify();
            }
        });
        Self { page, node, table, search, state: RowsState::Unbound, busy: false, _search: searched }
    }

    pub fn set_node(&mut self, node: Arc<Node>, _: &mut Window, cx: &mut Context<Self>) {
        self.node = node.clone();
        self.table.update(cx, |table, cx| {
            let rows = table.delegate_mut();
            rows.node = node;
            rows.sort = rows.sort.filter(|(column, _)| rows.props().is_some_and(|props| *column < props.columns.len()));
            rows.set_columns();
            rows.project();
            table.refresh(cx);
        });
        cx.notify();
    }

    /// Makes the columns again when the size of the text changed. They keep the share someone gave them.
    fn follow_rem(&mut self, rem: Pixels, cx: &mut Context<Self>) {
        let before = self.table.read(cx).delegate().rem;
        if before == rem {
            return;
        }
        self.table.update(cx, |table, cx| {
            let widths: Vec<Option<Pixels>> =
                (0..table.delegate().columns.len()).map(|index| table.col_width(index)).collect();
            let rows = table.delegate_mut();
            rows.rem = rem;
            rows.set_columns();
            for (column, width) in rows.columns.iter_mut().zip(widths) {
                if let Some(width) = width {
                    column.width = width * (rem / before);
                }
            }
            table.refresh(cx);
        });
    }

    pub fn set_rows(&mut self, items: Vec<Arc<Value>>, state: RowsState, busy: bool, cx: &mut Context<Self>) {
        self.table.update(cx, |table, cx| {
            let rows = table.delegate_mut();
            rows.items = items;
            rows.project();
            cx.notify();
        });
        self.state = state;
        self.busy = busy;
        cx.notify();
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.table.update(cx, |_, cx| cx.notify());
        cx.notify();
    }

    fn toolbar(&self, props: &DataTableProps, cx: &mut Context<Self>) -> Option<AnyElement> {
        let title = self.text(FieldKey("title", 0), &props.title, cx);
        if title.is_empty() && !props.searchable && props.toolbar.is_empty() {
            return None;
        }
        let buttons = props.toolbar.iter().enumerate().map(|(index, item)| {
            let slot = ActionSlot::Toolbar(index as u16);
            let (running, usable) = item_state(&self.page, item, &self.node.id, slot, None, cx);
            let label = self.text(FieldKey("toolbar", index as u16), &item.label, cx);
            let (page, node) = (self.page.clone(), self.node.id.clone());
            styled_button(format!("{}-toolbar-{index}", self.node.id).into(), label, &item.icon, item.look)
                .loading(running)
                .disabled(running || !usable)
                .on_click(move |_, window, cx| {
                    page.update(cx, |page, cx| page.act(Origin::of(&node, slot), window, cx)).ok();
                })
                .into_any_element()
        });
        let buttons: Vec<AnyElement> = buttons.collect();
        Some(
            h_flex()
                .w_full()
                .gap_3()
                .flex_wrap()
                .when(!title.is_empty(), |bar| {
                    bar.child(div().font_weight(FontWeight::MEDIUM).child(super::nodes::said(title.clone())))
                })
                .child(div().flex_1())
                .when(props.searchable, |bar| {
                    let label = if title.is_empty() { "Search rows".into() } else { format!("Search {title}") };
                    bar.child(div().w(rems(14.)).child(Input::new(&self.search).aria_label(label).cleanable(true)))
                })
                .children(buttons)
                .into_any_element(),
        )
    }

    fn text(&self, key: FieldKey, template: &crate::Template, cx: &App) -> SharedString {
        self.page.upgrade().map(|page| page.read(cx).text(&self.node.id, key, template, None)).unwrap_or_default()
    }
}

impl Render for TableView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rem = window.rem_size();
        self.follow_rem(rem, cx);
        let node = self.node.clone();
        let NodeKind::DataTable(props) = &node.kind else { return div().into_any_element() };
        let body = match &self.state {
            RowsState::Ready if props.columns.is_empty() => {
                rows_message(&self.page, &node, &RowsState::Empty, "Add a column to see the rows.".into(), cx)
            }
            RowsState::Ready => {
                let shown = self.table.read(cx).delegate().visible.len().clamp(1, ROWS_SHOWN);
                // The header, the rows, the borders and room for a sideways scrollbar.
                let fitting = ROW_HEIGHT * (shown + 1) as f32 + 0.875;
                let height = node.style.height.and_then(Height::rems).unwrap_or(fitting);
                let label = self.text(FieldKey("title", 0), &props.title, cx);
                div()
                    .w_full()
                    .h(rems(height))
                    .text_sm()
                    .when(self.busy, |table| table.opacity(0.7))
                    .child(
                        DataTable::new(&self.table)
                            .with_size(Size::Size(rem * ROW_HEIGHT))
                            .stripe(false)
                            .bordered(true)
                            .accessibility_label(if label.is_empty() { "Data table".into() } else { label }),
                    )
                    .into_any_element()
            }
            RowsState::Loading => {
                v_flex().gap_2().children((0..4).map(|_| Skeleton::new().h_8().w_full())).into_any_element()
            }
            state => {
                let empty = self.text(FieldKey("empty", 0), &props.empty, cx);
                rows_message(&self.page, &node, state, empty, cx)
            }
        };
        v_flex().w_full().min_w_0().gap_3().children(self.toolbar(props, cx)).child(body).into_any_element()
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
