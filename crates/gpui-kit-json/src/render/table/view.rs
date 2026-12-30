//! The table on screen, with its toolbar above it.

use super::rows::Records;
use super::{Offer, RecordTableState, bulk, columns::columns_button};
use crate::table::Checked;
use gpui_kit::assets::IconName;
use gpui_kit::base::{TestTextExt as _, actions::Cancel};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, Size,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, SelectAll},
    skeleton::Skeleton,
    spinner::Spinner,
    table::{DataTable, TableState},
    v_flex,
};
use gpui_kit::{
    AnyElement, App, Entity, Focusable as _, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton,
    ParentElement as _, RenderOnce, SharedString, Styled as _, Window, div, prelude::FluentBuilder as _, rems,
};

/// The height of the headings, in rems.
const HEADER: f32 = 2.5;
/// Room for the borders and a sideways scrollbar, in rems.
const FRAME: f32 = 1.;
/// How many rows stay in sight in a window that is too low for all of them.
const ROWS_KEPT: usize = 3;
/// How many rows are sketched while the first ones load.
const SKETCHED: usize = 5;

/// Draws a [`RecordTableState`]: the toolbar, or the bar of bulk actions while rows are selected, and
/// the table below. It is as tall as its rows and shrinks to the room there is, where the rows scroll.
#[derive(IntoElement)]
pub struct RecordTable<T: 'static> {
    state: Entity<RecordTableState<T>>,
    start: Vec<AnyElement>,
    end: Vec<AnyElement>,
    loading: bool,
    busy: bool,
    failed: Option<AnyElement>,
    empty: Option<AnyElement>,
    max_rows: Option<usize>,
    height: Option<f32>,
}

impl<T: 'static> RecordTable<T> {
    pub fn new(state: &Entity<RecordTableState<T>>) -> Self {
        Self {
            state: state.clone(),
            start: Vec::new(),
            end: Vec::new(),
            loading: false,
            busy: false,
            failed: None,
            empty: None,
            max_rows: None,
            height: None,
        }
    }

    /// Adds a search or a filter to the left of the toolbar.
    pub fn filter(mut self, element: impl IntoElement) -> Self {
        self.start.push(element.into_any_element());
        self
    }

    /// Adds a button to the right of the toolbar, before the ones added later.
    pub fn command(mut self, element: impl IntoElement) -> Self {
        self.end.push(element.into_any_element());
        self
    }

    /// Whether the first rows are on their way.
    pub fn loading(mut self, loading: bool) -> Self {
        self.loading = loading;
        self
    }

    /// Whether the rows are loading again while the earlier ones stay.
    pub fn busy(mut self, busy: bool) -> Self {
        self.busy = busy;
        self
    }

    /// Shows why the rows couldn't be loaded, with a way to try again. Rows that are here stay.
    pub fn failed(mut self, message: Option<impl IntoElement>) -> Self {
        self.failed = message.map(IntoElement::into_any_element);
        self
    }

    /// What to show in place of the table when there are no rows at all.
    pub fn empty(mut self, element: impl IntoElement) -> Self {
        self.empty = Some(element.into_any_element());
        self
    }

    /// The number of rows after which the table scrolls, on pages that scroll themselves.
    pub fn max_rows(mut self, rows: usize) -> Self {
        self.max_rows = Some(rows);
        self
    }

    /// A set height in rems, instead of the height of the rows.
    pub fn height(mut self, rems: Option<f32>) -> Self {
        self.height = rems;
        self
    }
}

fn update<T: 'static>(table: &Entity<TableState<Records<T>>>, cx: &mut App, change: impl FnOnce(&mut Records<T>)) {
    table.update(cx, |table, cx| {
        change(table.delegate_mut());
        cx.notify();
    });
}

/// Moves the keyboard to the rows, where Escape and the arrow keys work. The button that was clicked
/// may be gone.
pub(super) fn focus<T: 'static>(table: &Entity<TableState<Records<T>>>, window: &mut Window, cx: &mut App) {
    let handle = table.focus_handle(cx);
    window.focus(&handle, cx);
}

/// The bar that takes the toolbar's place while rows are selected.
fn selection_bar<T: 'static>(table: &Entity<TableState<Records<T>>>, cx: &App) -> AnyElement {
    let records = table.read(cx).delegate();
    let selected = records.selected();
    let count = selected.len();
    let muted = cx.theme().muted_foreground;
    let said = |text: SharedString| div().text_sm().child(text.clone()).test_text(text);
    if let Some((label, done, total)) = records.working.clone() {
        let text = format!("{label}: {done} of {total} done…");
        return h_flex()
            .w_full()
            .min_h(rems(2.25))
            .gap_2()
            .child(Spinner::new().small())
            .child(said(text.into()))
            .into_any_element();
    }
    let hidden = records.selection.out_of_sight(&records.shown_keys);
    let away = if records.spec.paged { "not on this page or hidden by the search" } else { "hidden by the search or filters" };
    let notice = (hidden > 0).then(|| {
        let is = if hidden == 1 { "is" } else { "are" };
        SharedString::from(format!("{hidden} {is} {away}. Actions affect all {count}."))
    });
    let everything = (records.selection.checked(&records.shown_keys) != Checked::All && !records.shown.is_empty())
        .then(|| {
            let table = table.clone();
            Button::new("select-everything")
                .ghost()
                .small()
                .label("Select all")
                .on_click(move |_, window, cx| {
                    update(&table, cx, Records::select_all);
                    focus(&table, window, cx);
                })
        });
    let clear = {
        let table = table.clone();
        Button::new("clear-selection")
            .ghost()
            .small()
            .icon(IconName::X)
            .tooltip("Clear selection")
            .on_click(move |_, window, cx| {
                update(&table, cx, |records| records.selection.clear());
                focus(&table, window, cx);
            })
    };
    let actions = records.spec.bulk_actions.iter().filter_map(|action| {
        let offer = action.offer.as_ref().map_or(Offer::Yes, |offer| offer(cx));
        if offer == Offer::No {
            return None;
        }
        let rows = bulk::rows_for(action, &selected, cx);
        let label = (action.label)(cx);
        let label = match rows.len() {
            some if some == count || some == 0 => label,
            some => format!("{label} {some} of {count}").into(),
        };
        let button = Button::new(SharedString::from(format!("bulk-{}", action.id))).small().label(label);
        let (table, action, none) = (table.clone(), action.clone(), rows.is_empty());
        Some(
            button
                .map(|button| if action.danger { button.danger().outline() } else { button.outline() })
                .when_some(action.icon.clone(), |button, icon| button.icon(icon))
                .loading(offer == Offer::Running)
                .disabled(none || offer != Offer::Yes)
                .when(none, |button| button.tooltip("This is not possible for the selected rows"))
                .on_click(move |_, window, cx| bulk::start(&table, &action, rows.clone(), false, window, cx)),
        )
    });
    let actions: Vec<_> = actions.collect();
    h_flex()
        .w_full()
        .min_h(rems(2.25))
        .gap_2()
        .flex_wrap()
        .child(said(format!("{count} selected").into()).font_weight(gpui_kit::FontWeight::MEDIUM))
        .children(everything)
        .child(clear)
        .children(notice.map(|notice| said(notice).text_color(muted)))
        .child(div().flex_1())
        .children(actions)
        .into_any_element()
}

impl<T: 'static> RenderOnce for RecordTable<T> {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let rem = window.rem_size();
        let (table, search, column_search) = {
            let state = self.state.read(cx);
            (state.table.clone(), state.search.clone(), state.column_search.clone())
        };
        if table.read(cx).delegate().rem != rem {
            table.update(cx, |table, cx| {
                table.delegate_mut().rem = rem;
                table.refresh(cx);
            });
        }
        let records = table.read(cx).delegate();
        let (label, row_height) = (records.spec.label.clone(), records.spec.row_height);
        let (rows, shown) = (records.rows.len(), records.shown.len());
        let selecting = !records.selection.is_empty() || records.working.is_some();
        let searchable = records.spec.search.clone().filter(|_| rows > 0 || self.loading);
        let arrangeable = records.spec.columns.len() > 1 && rows > 0;

        let bar = if selecting {
            Some(selection_bar(&table, cx))
        } else if self.start.is_empty() && self.end.is_empty() && searchable.is_none() && !arrangeable {
            None
        } else {
            let bar = h_flex()
                .w_full()
                .min_h(rems(2.25))
                .gap_2()
                .flex_wrap()
                .children(searchable.map(|label| {
                    let field = Input::new(&search).prefix(IconName::Search).aria_label(label).cleanable(true);
                    div().w(rems(18.)).max_w_full().child(field)
                }))
                .children(self.start)
                .child(div().flex_1())
                .when(arrangeable, |bar| bar.child(columns_button(&table, &column_search, cx)))
                .children(self.end);
            Some(bar.into_any_element())
        };

        let body = if self.loading && rows == 0 {
            // The frame of the table to come, so nothing jumps when it does.
            Some(
                v_flex()
                    .w_full()
                    .border_1()
                    .border_color(cx.theme().border)
                    .rounded(cx.theme().radius)
                    .children((0..SKETCHED).map(|_| {
                        h_flex().h(rems(row_height)).px_3().child(Skeleton::new().h_4().w_full())
                    }))
                    .into_any_element(),
            )
        } else if rows == 0 {
            self.empty.filter(|_| self.failed.is_none())
        } else {
            let fitting = |lines: usize| HEADER + row_height * lines as f32 + FRAME;
            // Without a match there still has to be room to say so.
            // A table never gets taller than the window, or it would draw every row it has.
            let window_lines = (window.viewport_size().height / (rem * row_height)).ceil() as usize;
            let lines = shown.max(ROWS_KEPT).min(window_lines.max(ROWS_KEPT));
            let height = self.height.unwrap_or_else(|| fitting(self.max_rows.map_or(lines, |max| lines.min(max))));
            let grid = DataTable::new(&table)
                .with_size(Size::Size(rem * row_height))
                .header_row_height(rem * HEADER)
                .stripe(false)
                .bordered(true)
                .fixed_cols_border(false)
                .accessibility_label(label);
            let frame = div()
                .w_full()
                .h(rems(height))
                .min_h(rems(height.min(fitting(ROWS_KEPT))))
                .text_sm()
                .when(self.busy, |frame| frame.opacity(0.7))
                .child(grid);
            Some(frame.into_any_element())
        };

        let (pressed, escaped, all, keyed) = (self.state.clone(), table.clone(), table.clone(), table.clone());
        v_flex()
            .id("record-table")
            .w_full()
            .min_w_0()
            .min_h_0()
            .gap_3()
            .capture_any_mouse_down(move |event, _, cx| {
                if event.button == MouseButton::Left {
                    pressed.update(cx, |state, cx| {
                        let table = state.table.read(cx);
                        state.widths = (0..).map_while(|at| table.col_width(at)).collect();
                    });
                }
            })
            .capture_action(move |_: &Cancel, _, cx| {
                if !escaped.read(cx).delegate().selection.is_empty() && !cx.has_active_drag() {
                    update(&escaped, cx, |records| records.selection.clear());
                    cx.stop_propagation();
                }
            })
            .on_action(move |_: &SelectAll, _, cx| {
                if all.read(cx).delegate().spec.selectable {
                    update(&all, cx, Records::select_all);
                }
            })
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                let state = keyed.read(cx);
                let focused = state.focus_handle(cx).is_focused(window);
                let records = state.delegate();
                let active = state.selected_row().and_then(|line| records.row(line)).filter(|_| focused).cloned();
                match (event.keystroke.key.as_str(), active) {
                    // From a button of the bar. Inside the rows it is an action, handled above.
                    ("escape", _) if !records.selection.is_empty() => {
                        update(&keyed, cx, |records| records.selection.clear());
                        focus(&keyed, window, cx);
                        cx.stop_propagation();
                    }
                    ("enter", Some(row)) if !event.is_held => {
                        if let Some(open) = records.spec.open.clone() {
                            open(&row.data, window, cx);
                            cx.stop_propagation();
                        }
                    }
                    ("space", Some(row)) if records.spec.selectable => {
                        let range = event.keystroke.modifiers.shift;
                        update(&keyed, cx, |records| records.toggle(&row.key, range));
                        cx.stop_propagation();
                    }
                    _ => {}
                }
            })
            .children(bar)
            .children(self.failed)
            .children(body)
    }
}
