//! What a screen keeps for its table.

use super::RecordTableSpec;
use super::rows::Records;
use gpui_kit::component::{
    input::{InputEvent, InputState},
    table::{TableEvent, TableState},
};
use gpui_kit::{AppContext as _, Context, Entity, Pixels, SharedString, Subscription, Window};
use std::rc::Rc;

/// The rows of a table, how it is arranged and what is selected.
pub struct RecordTableState<T: 'static> {
    pub(super) table: Entity<TableState<Records<T>>>,
    pub(super) search: Entity<InputState>,
    pub(super) column_search: Entity<InputState>,
    /// The widths of the columns when the mouse went down, to tell which one it changed.
    pub(super) widths: Vec<Pixels>,
    _subscriptions: Vec<Subscription>,
}

impl<T: 'static> RecordTableState<T> {
    pub fn new(spec: RecordTableSpec<T>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let placeholder = spec.search.clone().unwrap_or_default();
        let store = spec.layout.clone();
        let records = Records::new(spec, window.rem_size());
        let table = cx.new(|cx| {
            // The records keep their own selection: the table's lets go of every other row on a plain
            // click or an arrow key, and here a click opens the row.
            TableState::new(records, window, cx).col_selectable(false).select_on_modifier_click(false).loop_selection(false)
        });
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let column_search = cx.new(|cx| InputState::new(window, cx).placeholder("Search columns"));
        let subscriptions = vec![
            cx.subscribe(&search, |this, search, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    let query = search.read(cx).value().to_string();
                    this.change(cx, |records| {
                        records.query = query;
                        records.show();
                    });
                }
            }),
            cx.subscribe(&table, |this, table, event: &TableEvent, cx| {
                if let TableEvent::ColumnWidthsChanged(after) = event {
                    let before = std::mem::replace(&mut this.widths, after.clone());
                    table.update(cx, |table, cx| {
                        let records = table.delegate_mut();
                        if records.resized(&before, after) {
                            records.save(cx);
                            table.refresh(cx);
                        }
                    });
                }
            }),
        ];
        if let Some(store) = store {
            let load = (store.load)();
            cx.spawn_in(window, async move |this, cx| {
                let Some(text) = load.await else { return };
                this.update_in(cx, |this, window, cx| {
                    this.table.update(cx, |table, cx| {
                        let records = table.delegate_mut();
                        if records.arranged {
                            return;
                        }
                        records.load_layout(&text);
                        if records.layout.sort().is_some() {
                            records.sorted(window, cx);
                        }
                        table.refresh(cx);
                        cx.notify();
                    });
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
        Self { table, search, column_search, widths: Vec::new(), _subscriptions: subscriptions }
    }

    fn change(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Records<T>)) {
        self.table.update(cx, |table, cx| {
            change(table.delegate_mut());
            table.refresh(cx);
            cx.notify();
        });
        cx.notify();
    }

    /// Describes the table anew, such as with other columns. What stays keeps its place and width.
    pub fn set_spec(&mut self, spec: RecordTableSpec<T>, window: &mut Window, cx: &mut Context<Self>) {
        let placeholder = spec.search.clone().unwrap_or_default();
        self.search.update(cx, |search, cx| search.set_placeholder(placeholder, window, cx));
        self.change(cx, |records| records.set_spec(spec));
    }

    /// Replaces the rows. The selection follows the records by their keys, and lets go of those that
    /// are gone.
    pub fn set_rows(&mut self, rows: impl IntoIterator<Item = T>, cx: &mut Context<Self>) {
        self.set_shared_rows(rows.into_iter().map(Rc::new).collect(), cx);
    }

    pub fn set_shared_rows(&mut self, rows: Vec<Rc<T>>, cx: &mut Context<Self>) {
        self.change(cx, |records| records.set_rows(rows));
    }

    /// Shows only the rows that pass. Selected rows that don't stay selected.
    pub fn set_filter(&mut self, filter: impl Fn(&T) -> bool + 'static, cx: &mut Context<Self>) {
        self.change(cx, |records| {
            records.filter = Some(Rc::new(filter));
            records.show();
        });
    }

    /// Draws the cells and actions again, when something they show besides the rows changed.
    pub fn redraw(&mut self, cx: &mut Context<Self>) {
        self.table.update(cx, |_, cx| cx.notify());
        cx.notify();
    }

    /// How many rows there are, whatever the search shows.
    pub fn len(&self, cx: &gpui_kit::App) -> usize {
        self.table.read(cx).delegate().rows.len()
    }

    pub fn is_empty(&self, cx: &gpui_kit::App) -> bool {
        self.len(cx) == 0
    }

    /// The rows on screen, in order.
    pub fn shown(&self, cx: &gpui_kit::App) -> Vec<Rc<T>> {
        let records = self.table.read(cx).delegate();
        records.shown.iter().map(|&at| records.rows[at].data.clone()).collect()
    }

    /// The keys of the selected rows.
    pub fn selected(&self, cx: &gpui_kit::App) -> Vec<SharedString> {
        self.table.read(cx).delegate().selected().iter().map(|row| row.key.clone()).collect()
    }

    /// Marks a row as the one the screen shows more about, or none.
    pub fn set_active(&mut self, key: Option<&str>, cx: &mut Context<Self>) {
        self.table.update(cx, |table, cx| {
            let line = key.and_then(|key| table.delegate().shown_keys.iter().position(|shown| *shown == *key));
            match line {
                Some(line) if table.selected_row() == Some(line) => {}
                Some(line) => table.set_selected_row(line, cx),
                None => table.clear_selection(cx),
            }
        });
    }
}
