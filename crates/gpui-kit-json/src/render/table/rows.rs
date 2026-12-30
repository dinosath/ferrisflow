//! The rows of a table: what the virtualized table asks for while it draws.

use super::bulk;
use super::{Offer, Passes, RecordTableSpec, RowAction};
use crate::table::{Checked, ColumnRule, RowSelection, SortBy, SortValue, TableLayout};
use gpui_kit::assets::IconName;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, SelectionKey, Sizable as _,
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    h_flex,
    menu::{DropdownMenu as _, PopupMenu, PopupMenuItem},
    table::{Column, ColumnSort, TableDelegate, TableState},
    v_flex,
};
use gpui_kit::{
    AnyElement, App, Context, Div, Edges, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, TextAlign, Window, div,
    prelude::FluentBuilder as _,
};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// The width of the column of checkboxes, in rems.
const CHECK_WIDTH: f32 = 2.5;

/// A record with what the table needs of it, worked out once when it arrives.
pub(super) struct Record<T> {
    pub key: SharedString,
    pub name: SharedString,
    pub data: Rc<T>,
    texts: Vec<SharedString>,
    searched: String,
}

/// A column on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Drawn {
    Check,
    /// The column at this place in the spec.
    Data(usize),
    Actions,
}

/// Saves layouts one after the other. The latest one wins, also when the screen is left meanwhile.
#[derive(Default)]
struct Saving {
    next: Option<String>,
    running: bool,
}

pub(super) struct Records<T: 'static> {
    pub spec: RecordTableSpec<T>,
    pub layout: TableLayout,
    /// Whether someone changed the layout. One that is still being loaded must not undo that.
    pub arranged: bool,
    saving: Rc<RefCell<Saving>>,
    pub rows: Vec<Rc<Record<T>>>,
    /// Selected records of a paged table that are not among the rows now.
    kept: HashMap<SharedString, Rc<Record<T>>>,
    /// Which rows are drawn, in order, and their keys.
    pub shown: Vec<usize>,
    pub shown_keys: Vec<SharedString>,
    pub query: String,
    pub filter: Option<Passes<T>>,
    pub selection: RowSelection<SharedString>,
    drawn: Vec<Drawn>,
    pub rem: Pixels,
    /// How far a bulk action is: what it is called, how many rows it did, and of how many.
    pub working: Option<(SharedString, usize, usize)>,
}

impl<T: 'static> Records<T> {
    pub fn new(spec: RecordTableSpec<T>, rem: Pixels) -> Self {
        let layout = TableLayout::new(rules(&spec));
        let mut records = Self {
            spec,
            layout,
            arranged: false,
            saving: Rc::default(),
            rows: Vec::new(),
            kept: HashMap::new(),
            shown: Vec::new(),
            shown_keys: Vec::new(),
            query: String::new(),
            filter: None,
            selection: RowSelection::default(),
            drawn: Vec::new(),
            rem,
            working: None,
        };
        records.arrange();
        records
    }

    /// Takes another description of the table and keeps how it was arranged.
    pub fn set_spec(&mut self, spec: RecordTableSpec<T>) {
        self.layout.set_rules(rules(&spec));
        self.spec = spec;
        let data: Vec<Rc<T>> = self.rows.iter().map(|row| row.data.clone()).collect();
        self.set_rows(data);
        self.arrange();
    }

    pub fn load_layout(&mut self, text: &str) {
        self.layout = TableLayout::load(rules(&self.spec), text);
        self.arrange();
        self.show();
    }

    pub fn set_rows(&mut self, data: Vec<Rc<T>>) {
        let spec = &self.spec;
        let rows = data.into_iter().map(|data| {
            let texts: Vec<SharedString> = spec.columns.iter().map(|column| (column.text)(&data)).collect();
            let searched = texts.iter().map(|text| text.to_lowercase()).collect::<Vec<_>>().join("\n");
            Rc::new(Record { key: (spec.key)(&data), name: (spec.name)(&data), data, texts, searched })
        });
        let rows: Vec<Rc<Record<T>>> = rows.collect();
        let here: HashSet<SharedString> = rows.iter().map(|row| row.key.clone()).collect();
        if self.spec.paged {
            for row in &self.rows {
                if self.selection.contains(&row.key) {
                    self.kept.insert(row.key.clone(), row.clone());
                }
            }
            self.kept.retain(|key, _| !here.contains(key) && self.selection.contains(key));
        }
        self.rows = rows;
        let kept = &self.kept;
        self.selection.prune(|key| here.contains(key) || kept.contains_key(key));
        self.show();
    }

    /// Works out which rows are drawn, and in which order.
    pub fn show(&mut self) {
        let query = self.query.trim().to_lowercase();
        let mut shown: Vec<usize> = (0..self.rows.len())
            .filter(|&at| {
                let row = &self.rows[at];
                (query.is_empty() || row.searched.contains(&query))
                    && self.filter.as_ref().is_none_or(|filter| filter(&row.data))
            })
            .collect();
        if self.spec.sort.is_none()
            && let Some(sort) = self.layout.sort()
            && let Some(column) = self.spec.columns.iter().find(|column| *column.key == *sort.key)
        {
            let values: Vec<SortValue> = self.rows.iter().map(|row| (column.sort)(&row.data)).collect();
            shown.sort_by(|a, b| values[*a].order(&values[*b], sort.descending));
        }
        self.shown_keys = shown.iter().map(|&at| self.rows[at].key.clone()).collect();
        self.shown = shown;
    }

    /// Works out which columns are drawn.
    pub fn arrange(&mut self) {
        let place = |key: &String| self.spec.columns.iter().position(|column| *column.key == **key);
        let mut drawn: Vec<Drawn> = self.layout.visible().filter_map(place).map(Drawn::Data).collect();
        if self.spec.selectable {
            drawn.insert(0, Drawn::Check);
        }
        if !self.spec.row_actions.is_empty() {
            drawn.push(Drawn::Actions);
        }
        self.drawn = drawn;
    }

    /// Remembers the layout as it is now.
    pub fn save(&mut self, cx: &App) {
        self.arranged = true;
        let Some(store) = self.spec.layout.clone() else { return };
        let saving = self.saving.clone();
        saving.borrow_mut().next = Some(self.layout.save());
        if std::mem::replace(&mut saving.borrow_mut().running, true) {
            return;
        }
        cx.spawn(async move |_| {
            loop {
                let next = saving.borrow_mut().next.take();
                let Some(text) = next else { break };
                (store.save)(text).await;
            }
            saving.borrow_mut().running = false;
        })
        .detach();
    }

    /// Follows a change of the sort: here, or where the rows come from.
    pub fn sorted(&mut self, window: &mut Window, cx: &mut App) {
        self.show();
        if let Some(sort) = self.spec.sort.clone() {
            let by = self.layout.sort().cloned();
            window.defer(cx, move |window, cx| sort(by.as_ref(), window, cx));
        }
    }

    /// Which data column is drawn at `at`, and where it is among the visible ones.
    fn data_column(&self, at: usize) -> Option<(usize, usize)> {
        match self.drawn.get(at) {
            Some(Drawn::Data(column)) => Some((*column, at - usize::from(self.spec.selectable))),
            _ => None,
        }
    }

    /// Notes the widths that someone changed. `before` are the widths when the mouse went down.
    pub fn resized(&mut self, before: &[Pixels], after: &[Pixels]) -> bool {
        let mut changed = false;
        for (at, (before, after)) in before.iter().zip(after).enumerate() {
            if (*before - *after).abs() > self.rem * 0.03
                && let Some((column, _)) = self.data_column(at)
            {
                self.layout.set_width(&self.spec.columns[column].key, *after / self.rem);
                changed = true;
            }
        }
        changed
    }

    pub fn row(&self, line: usize) -> Option<&Rc<Record<T>>> {
        self.rows.get(*self.shown.get(line)?)
    }

    /// The selected records, those that are not shown now included: first the rows in order.
    pub fn selected(&self) -> Vec<Rc<Record<T>>> {
        let mut order: Vec<usize> = self.shown.clone();
        let shown: HashSet<usize> = order.iter().copied().collect();
        order.extend((0..self.rows.len()).filter(|at| !shown.contains(at)));
        let rows = order.into_iter().map(|at| &self.rows[at]).filter(|row| self.selection.contains(&row.key));
        rows.chain(self.kept.values().filter(|row| self.selection.contains(&row.key))).cloned().collect()
    }

    /// Leaves only the rows selected that a bulk action failed for.
    pub fn keep_failed(&mut self, failed: Vec<SharedString>) {
        self.selection.replace(failed);
    }

    pub fn select_all(&mut self) {
        let shown = std::mem::take(&mut self.shown_keys);
        self.selection.add_all(&shown);
        self.shown_keys = shown;
    }

    pub fn toggle_all(&mut self) {
        let shown = std::mem::take(&mut self.shown_keys);
        self.selection.toggle_all(&shown);
        self.shown_keys = shown;
    }

    /// Selects or deselects a row, or everything between it and the last one when `range` is set.
    pub fn toggle(&mut self, key: &SharedString, range: bool) {
        if range {
            let shown = std::mem::take(&mut self.shown_keys);
            self.selection.extend_to(key, &shown);
            self.shown_keys = shown;
        } else {
            let selected = self.selection.contains(key);
            self.selection.set(key.clone(), !selected);
        }
    }

    /// The width of the column of actions, in rems.
    fn actions_width(&self) -> f32 {
        let button = |action: &Rc<RowAction<T>>| {
            1.75 + 0.5 * action.letters as f32 + if action.icon.is_some() { 1.25 } else { 0. }
        };
        let primary = self.spec.row_actions.iter().find(|action| action.primary).map_or(0., button);
        let menu = if self.spec.row_actions.iter().all(|action| action.primary) { 0. } else { 2.25 };
        (primary + menu + 0.75).max(3.)
    }

    fn check_cell(&self, row: &Rc<Record<T>>, line: usize, cx: &mut Context<TableState<Self>>) -> AnyElement {
        let table = cx.entity();
        let toggle = {
            let key = row.key.clone();
            move |window: &mut Window, cx: &mut App| {
                cx.stop_propagation();
                super::view::focus(&table, window, cx);
                let range = window.modifiers().shift;
                table.update(cx, |table, cx| {
                    table.delegate_mut().toggle(&key, range);
                    cx.notify();
                });
            }
        };
        let beside = toggle.clone();
        // The whole cell belongs to the checkbox: a click next to it must not open the row.
        h_flex()
            .id(("check", line))
            .size_full()
            .justify_center()
            .on_click(move |_, window, cx| beside(window, cx))
            .child(
                Checkbox::new(("select", line))
                    .accessibility_label(format!("Select {}", row.name))
                    .checked(self.selection.contains(&row.key))
                    .on_click(move |_, window, cx| toggle(window, cx)),
            )
            .into_any_element()
    }

    fn actions_cell(&self, row: &Rc<Record<T>>, line: usize, cx: &mut Context<TableState<Self>>) -> AnyElement {
        let table = cx.entity();
        let offered = |action: &&Rc<RowAction<T>>| action.offered(&row.data, cx) != Offer::No;
        let primary = self.spec.row_actions.iter().filter(|action| action.primary).find(offered).cloned();
        let others = self.spec.row_actions.iter().any(|action| !is(&primary, action) && offered(&action));
        let button = primary.clone().map(|action| {
            let offer = action.offered(&row.data, cx);
            let (table, row, label) = (table.clone(), row.clone(), (action.label)(&row.data, cx));
            Button::new(SharedString::from(format!("{}-{line}", action.id)))
                .outline()
                .small()
                .when_some(action.icon.clone(), |button, icon| button.icon(icon))
                .label(label.clone())
                .accessibility_label(format!("{} {}", label.trim_end_matches('…'), row.name))
                .loading(offer == Offer::Running)
                .disabled(offer != Offer::Yes)
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    bulk::run_row(&table, &action, &row, window, cx);
                })
        });
        let menu = others.then(|| {
            let (row, actions) = (row.clone(), self.spec.row_actions.clone());
            Button::new(("row-actions", line))
                .ghost()
                .small()
                .icon(IconName::Ellipsis)
                .tooltip(format!("Actions for {}", row.name))
                .dropdown_menu(move |menu, _, cx| row_menu(menu, &table, &row, &actions, primary.as_ref(), cx))
        });
        h_flex()
            .id(("actions", line))
            .size_full()
            .gap_1()
            .justify_end()
            .on_click(|_, _, cx| cx.stop_propagation())
            .children(button)
            .children(menu)
            .into_any_element()
    }

    fn data_cell(&self, row: &Rc<Record<T>>, line: usize, at: usize, window: &mut Window, cx: &mut App) -> AnyElement {
        let column = &self.spec.columns[at];
        let text = row.texts[at].clone();
        let content = match (&column.cell, &self.spec.open) {
            (Some(cell), _) => cell(&row.data, window, cx),
            // The first column is the way into the row for the keyboard and for screen readers.
            (None, Some(open)) if at == 0 && !text.is_empty() => {
                let (open, data) = (open.clone(), row.data.clone());
                Button::new(("open", line))
                    .link()
                    .px_0()
                    .max_w_full()
                    .label(text)
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        open(&data, window, cx);
                    })
                    .into_any_element()
            }
            _ => div().min_w_0().truncate().child(text.clone()).test_text(text).into_any_element(),
        };
        h_flex()
            .size_full()
            .min_w_0()
            .map(|cell| match column.align {
                TextAlign::Right => cell.justify_end(),
                TextAlign::Center => cell.justify_center(),
                _ => cell,
            })
            .child(content)
            .into_any_element()
    }
}

fn rules<T>(spec: &RecordTableSpec<T>) -> Vec<ColumnRule> {
    let rule = |column: &super::RecordColumn<T>| ColumnRule {
        key: column.key.to_string(),
        hideable: column.hideable,
        visible: column.visible,
    };
    spec.columns.iter().map(rule).collect()
}

fn is<T>(chosen: &Option<Rc<RowAction<T>>>, action: &Rc<RowAction<T>>) -> bool {
    chosen.as_ref().is_some_and(|chosen| Rc::ptr_eq(chosen, action))
}

/// The actions of a row as a menu, without the one that has a button next to it.
fn row_menu<T: 'static>(
    menu: PopupMenu, table: &Entity<TableState<Records<T>>>, row: &Rc<Record<T>>, actions: &[Rc<RowAction<T>>],
    without: Option<&Rc<RowAction<T>>>, cx: &App,
) -> PopupMenu {
    let mut menu = menu;
    let mut first = true;
    for action in actions {
        let offer = action.offered(&row.data, cx);
        if offer == Offer::No || without.is_some_and(|other| Rc::ptr_eq(other, action)) {
            continue;
        }
        let mut item = PopupMenuItem::new((action.label)(&row.data, cx)).disabled(offer != Offer::Yes);
        if let Some(icon) = action.icon.clone() {
            item = item.icon(icon);
        }
        if action.danger {
            item = item.danger();
            if !first {
                menu = menu.separator();
            }
        }
        let (table, row, run) = (table.clone(), row.clone(), action.clone());
        menu = menu.item(item.on_click(move |_, window, cx| bulk::run_row(&table, &run, &row, window, cx)));
        first = false;
    }
    menu
}

impl<T: 'static> TableDelegate for Records<T> {
    fn columns_count(&self, _: &App) -> usize {
        self.drawn.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.shown.len()
    }

    fn column(&self, at: usize, _: &App) -> Column {
        let rem = self.rem;
        let paddings = |side: f32| Edges { top: Pixels::ZERO, bottom: Pixels::ZERO, left: rem * side, right: rem * side };
        let fixed = |key: &'static str, width: f32| {
            let column = Column::new(key, "").min_width(rem).width(rem * width).paddings(paddings(0.5));
            column.movable(false).resizable(false).selectable(false)
        };
        let column = match self.drawn[at] {
            Drawn::Check => return fixed("check", CHECK_WIDTH).fixed_left(),
            Drawn::Actions => return fixed("actions", self.actions_width()).fixed_right(),
            Drawn::Data(column) => &self.spec.columns[column],
        };
        let stored = self.layout.width(&column.key);
        let min = if column.grow { column.width * 0.75 } else { 3. };
        let mut drawn = Column::new(column.key.clone(), column.label.clone())
            .max_width(rem * 100.)
            .width(rem * stored.unwrap_or(column.width))
            .min_width(rem * if stored.is_some() { 3. } else { min })
            .paddings(paddings(0.75));
        drawn.align = column.align;
        drawn.sort = column.sortable.then(|| match self.layout.sort().filter(|sort| *sort.key == *column.key) {
            None => ColumnSort::Default,
            Some(sort) if sort.descending => ColumnSort::Descending,
            Some(_) => ColumnSort::Ascending,
        });
        drawn
    }

    fn fill_column(&self, at: usize, _: &App) -> bool {
        self.data_column(at).is_some_and(|(column, _)| {
            let column = &self.spec.columns[column];
            column.grow && self.layout.width(&column.key).is_none()
        })
    }

    fn perform_sort(&mut self, at: usize, sort: ColumnSort, window: &mut Window, cx: &mut Context<TableState<Self>>) {
        let Some((column, _)) = self.data_column(at) else { return };
        let key = self.spec.columns[column].key.to_string();
        self.layout.set_sort(match sort {
            ColumnSort::Default => None,
            ColumnSort::Ascending => Some(SortBy { key, descending: false }),
            ColumnSort::Descending => Some(SortBy { key, descending: true }),
        });
        self.save(cx);
        self.sorted(window, cx);
    }

    fn move_column(&mut self, from: usize, to: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) {
        if let (Some((_, from)), Some((_, to))) = (self.data_column(from), self.data_column(to))
            && self.layout.move_visible(from, to)
        {
            self.arrange();
            self.save(cx);
        }
    }

    fn render_th(&mut self, at: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        let Some((column, _)) = self.data_column(at) else {
            if self.drawn.get(at) != Some(&Drawn::Check) {
                return div().into_any_element();
            }
            let checked = self.selection.checked(&self.shown_keys);
            let table = cx.entity();
            return h_flex()
                .size_full()
                .justify_center()
                .child(
                    Checkbox::new("select-all")
                        .accessibility_label("Select all rows")
                        .checked(checked == Checked::All)
                        .indeterminate(checked == Checked::Some)
                        .disabled(self.shown.is_empty())
                        .on_click(move |_, window, cx| {
                            super::view::focus(&table, window, cx);
                            table.update(cx, |table, cx| {
                                table.delegate_mut().toggle_all();
                                cx.notify();
                            });
                        }),
                )
                .into_any_element();
        };
        let column = &self.spec.columns[column];
        let title = div().min_w_0().flex_1().truncate().child(column.label.clone()).test_text(column.label.clone());
        if !column.sortable {
            return title.into_any_element();
        }
        // The title sorts like the icon next to it, which alone would be a small thing to hit.
        let key = column.key.clone();
        title
            .id(("sort", at))
            .cursor_pointer()
            .on_click(cx.listener(move |table, _, window, cx| {
                let records = table.delegate_mut();
                let next = SortBy::next(records.layout.sort(), &key);
                records.layout.set_sort(next);
                records.save(cx);
                records.sorted(window, cx);
                table.refresh(cx);
                cx.notify();
            }))
            .into_any_element()
    }

    fn render_tr(&mut self, line: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> Stateful<Div> {
        let tr = div().id(("row", line));
        let Some(row) = self.row(line) else { return tr };
        let checked = self.selection.contains(&row.key);
        let (key, data) = (row.key.clone(), row.data.clone());
        let (open, selectable) = (self.spec.open.clone(), self.spec.selectable);
        tr.when(checked, |tr| tr.bg(cx.theme().table_active)).on_click(cx.listener(move |table, event: &gpui_kit::ClickEvent, window, cx| {
            let modifiers = event.modifiers();
            if modifiers.shift || modifiers.secondary(cx) {
                if selectable {
                    table.delegate_mut().toggle(&key, modifiers.shift);
                    cx.notify();
                }
            } else if let Some(open) = open.clone() {
                // The screen may change the table in answer, which is busy with this click.
                let data = data.clone();
                window.defer(cx, move |window, cx| open(&data, window, cx));
            }
        }))
    }

    fn render_td(
        &mut self, line: usize, at: usize, window: &mut Window, cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let Some(row) = self.row(line).cloned() else { return div().into_any_element() };
        match self.drawn[at] {
            Drawn::Check => self.check_cell(&row, line, cx),
            Drawn::Data(column) => self.data_cell(&row, line, column, window, cx),
            Drawn::Actions => self.actions_cell(&row, line, cx),
        }
    }

    fn context_menu(
        &mut self, line: usize, menu: PopupMenu, _: &mut Window, cx: &mut Context<TableState<Self>>,
    ) -> PopupMenu {
        let Some(row) = self.row(line) else { return menu };
        row_menu(menu, &cx.entity(), row, &self.spec.row_actions, None, cx)
    }

    fn cell_label(&self, line: usize, at: usize, _: &App) -> Option<SharedString> {
        let (column, _) = self.data_column(at)?;
        Some(self.row(line)?.texts[column].clone())
    }

    fn cell_text(&self, line: usize, at: usize, cx: &App) -> String {
        self.cell_label(line, at, cx).unwrap_or_default().to_string()
    }

    fn row_key(&self, line: usize, _: &App) -> Option<SelectionKey> {
        self.shown_keys.get(line).cloned().map(SelectionKey::from)
    }

    fn render_empty(&mut self, _: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        let searched = !self.query.trim().is_empty();
        let hint = if searched { "Try other words, or clear the search." } else { "Change or clear the filters to see more." };
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_1()
            .child(div().font_weight(gpui_kit::FontWeight::MEDIUM).child("No matches").test_text("No matches"))
            .child(div().text_color(cx.theme().muted_foreground).child(hint).test_text(hint))
    }
}
