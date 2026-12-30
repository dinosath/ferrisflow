//! The table every list of records uses: GPUI Kit's virtualized [`DataTable`] with a toolbar, a menu of
//! columns, a layout that is remembered, sorting, selection, and actions on one or several rows.
//!
//! A [`RecordTableSpec`] says what a record looks like and what can be done with it. The screen keeps a
//! [`RecordTableState`], gives it rows with [`RecordTableState::set_rows`], and draws a [`RecordTable`].
//! What the table decides without drawing is in [`crate::table`].
//!
//! [`DataTable`]: gpui_kit::component::table::DataTable

mod bulk;
mod columns;
mod rows;
mod state;
mod view;

pub use state::RecordTableState;
pub use view::RecordTable;

use crate::table::{SortBy, SortValue, Wording};
use futures_util::future::LocalBoxFuture;
use gpui_kit::component::Icon;
use gpui_kit::{AnyElement, App, SharedString, TextAlign, Window};
use std::rc::Rc;

type Text<T> = Rc<dyn Fn(&T) -> SharedString>;
type Act<T> = Rc<dyn Fn(&Rc<T>, &mut Window, &mut App)>;
type Many<T> = Rc<dyn Fn(Vec<Rc<T>>, &mut Window, &mut App)>;
type Cell<T> = Rc<dyn Fn(&T, &mut Window, &mut App) -> AnyElement>;
type RowLabel<T> = Rc<dyn Fn(&T, &App) -> SharedString>;
type RowOffer<T> = Rc<dyn Fn(&T, &App) -> Offer>;
type Applies<T> = Rc<dyn Fn(&T, &App) -> bool>;
type BulkOffer = Rc<dyn Fn(&App) -> Offer>;
type Done = Rc<dyn Fn(&mut Window, &mut App)>;
pub(crate) type Passes<T> = Rc<dyn Fn(&T) -> bool>;

/// A column of a table of records.
pub struct RecordColumn<T> {
    pub(crate) key: SharedString,
    pub(crate) label: SharedString,
    align: TextAlign,
    sortable: bool,
    hideable: bool,
    visible: bool,
    /// In rems, so it grows with the text.
    width: f32,
    grow: bool,
    text: Text<T>,
    sort: Rc<dyn Fn(&T) -> SortValue>,
    cell: Option<Cell<T>>,
}

impl<T: 'static> RecordColumn<T> {
    /// A column of text. `key` names it in stored layouts, so it stays the same when the label changes.
    /// The text is also what searching, sorting and screen readers use.
    pub fn new<S: Into<SharedString>>(
        key: impl Into<SharedString>, label: impl Into<SharedString>, text: impl Fn(&T) -> S + 'static,
    ) -> Self {
        let text: Text<T> = Rc::new(move |record| text(record).into());
        let sorted = text.clone();
        Self {
            key: key.into(),
            label: label.into(),
            align: TextAlign::Left,
            sortable: true,
            hideable: true,
            visible: true,
            width: 11.,
            grow: false,
            text,
            sort: Rc::new(move |record| SortValue::text(&sorted(record))),
            cell: None,
        }
    }

    /// Sorts by a value instead of the text, as numbers and dates need.
    pub fn sort_by(mut self, value: impl Fn(&T) -> SortValue + 'static) -> Self {
        self.sort = Rc::new(value);
        self
    }

    pub fn sortable(mut self, sortable: bool) -> Self {
        self.sortable = sortable;
        self
    }

    /// Keeps the column from being hidden.
    pub fn always_visible(mut self) -> Self {
        self.hideable = false;
        self
    }

    /// Leaves the column out until someone asks for it.
    pub fn hidden(mut self) -> Self {
        self.visible = false;
        self
    }

    pub fn width(mut self, rems: f32) -> Self {
        self.width = rems;
        self
    }

    /// Takes the width that the other columns leave, until someone sets one.
    pub fn grow(mut self) -> Self {
        self.grow = true;
        self
    }

    pub fn align(mut self, align: TextAlign) -> Self {
        self.align = align;
        self
    }

    /// Draws the cell as something other than its text.
    pub fn cell(mut self, cell: impl Fn(&T, &mut Window, &mut App) -> AnyElement + 'static) -> Self {
        self.cell = Some(Rc::new(cell));
        self
    }
}

/// Whether an action can be used on a row now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Offer {
    Yes,
    /// Not shown, such as an action the person may not use.
    No,
    Disabled,
    Running,
}

/// Something to do with one row. It is in the row's `…` menu and in the menu of a right click. The first
/// action marked [`primary`](Self::primary) is a button in the row as well.
pub struct RowAction<T> {
    id: SharedString,
    label: RowLabel<T>,
    /// About how long the label is, to leave room for its button.
    letters: usize,
    icon: Option<Icon>,
    danger: bool,
    primary: bool,
    offer: Option<RowOffer<T>>,
    run: RowRun<T>,
}

enum RowRun<T> {
    Do(Act<T>),
    /// What the bulk action does, for this row alone.
    Bulk(Rc<BulkAction<T>>),
}

impl<T: 'static> RowAction<T> {
    pub fn new(
        id: impl Into<SharedString>, label: impl Into<SharedString>, run: impl Fn(&Rc<T>, &mut Window, &mut App) + 'static,
    ) -> Self {
        let label = label.into();
        Self {
            id: id.into(),
            letters: label.chars().count(),
            label: Rc::new(move |_, _| label.clone()),
            icon: None,
            danger: false,
            primary: false,
            offer: None,
            run: RowRun::Do(Rc::new(run)),
        }
    }

    /// The same as a bulk action, for one row: it asks the same question and reports the same way.
    pub fn from_bulk(action: BulkAction<T>) -> Self {
        let (label, more) = (action.label.clone(), if action.confirm.is_some() { "…" } else { "" });
        let applies = action.applies.clone();
        Self {
            id: action.id.clone(),
            letters: 8,
            label: Rc::new(move |_, cx| format!("{}{more}", label(cx)).into()),
            icon: action.icon.clone(),
            danger: action.danger,
            primary: false,
            offer: applies.map(|applies| {
                Rc::new(move |record: &T, cx: &App| if applies(record, cx) { Offer::Yes } else { Offer::No }) as _
            }),
            run: RowRun::Bulk(Rc::new(action)),
        }
    }

    /// A label that depends on the row or on the app. `letters` is about how long it gets.
    pub fn label_by(mut self, letters: usize, label: impl Fn(&T, &App) -> SharedString + 'static) -> Self {
        self.letters = letters;
        self.label = Rc::new(label);
        self
    }

    pub fn icon(mut self, icon: impl Into<Icon>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    /// Shows the action as a button in the row. Only the first such action of a row gets one.
    pub fn primary(mut self) -> Self {
        self.primary = true;
        self
    }

    pub fn offer(mut self, offer: impl Fn(&T, &App) -> Offer + 'static) -> Self {
        self.offer = Some(Rc::new(offer));
        self
    }

    fn offered(&self, record: &T, cx: &App) -> Offer {
        self.offer.as_ref().map_or(Offer::Yes, |offer| offer(record, cx))
    }
}

/// Something to do with the selected rows. It is in the bar that takes the toolbar's place while rows
/// are selected.
pub struct BulkAction<T> {
    id: SharedString,
    label: Rc<dyn Fn(&App) -> SharedString>,
    icon: Option<Icon>,
    danger: bool,
    applies: Option<Applies<T>>,
    offer: Option<BulkOffer>,
    confirm: Option<SharedString>,
    run: BulkRun<T>,
}

type EachRun<T> = Rc<dyn Fn(Rc<T>) -> LocalBoxFuture<'static, Result<(), String>>>;

enum BulkRun<T> {
    All(Many<T>),
    Each { wording: Wording, run: EachRun<T>, done: Done },
}

impl<T> Clone for BulkRun<T> {
    fn clone(&self) -> Self {
        match self {
            Self::All(run) => Self::All(run.clone()),
            Self::Each { wording, run, done } => Self::Each { wording: *wording, run: run.clone(), done: done.clone() },
        }
    }
}

impl<T> Clone for BulkAction<T> {
    fn clone(&self) -> Self {
        Self {
            id: self.id.clone(),
            label: self.label.clone(),
            icon: self.icon.clone(),
            danger: self.danger,
            applies: self.applies.clone(),
            offer: self.offer.clone(),
            confirm: self.confirm.clone(),
            run: self.run.clone(),
        }
    }
}

impl<T: 'static> BulkAction<T> {
    /// An action that takes all the rows at once, such as an export.
    pub fn all(
        id: impl Into<SharedString>, label: impl Into<SharedString>, run: impl Fn(Vec<Rc<T>>, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self::with(id.into(), label.into(), BulkRun::All(Rc::new(run)))
    }

    /// An action that is done row by row. `run` gives the reason when it didn't work for a row; those
    /// rows stay selected and the reason is shown. `done` follows once, to load the rows again.
    pub fn each<F>(
        id: impl Into<SharedString>, wording: Wording, run: impl Fn(Rc<T>) -> F + 'static,
        done: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self
    where
        F: Future<Output = Result<(), String>> + 'static,
    {
        let run: EachRun<T> = Rc::new(move |record| Box::pin(run(record)));
        Self::with(id.into(), wording.verb.into(), BulkRun::Each { wording, run, done: Rc::new(done) })
    }

    fn with(id: SharedString, label: SharedString, run: BulkRun<T>) -> Self {
        let label = Rc::new(move |_: &App| label.clone());
        Self { id, label, icon: None, danger: false, applies: None, offer: None, confirm: None, run }
    }

    pub fn label_by(mut self, label: impl Fn(&App) -> SharedString + 'static) -> Self {
        self.label = Rc::new(label);
        self
    }

    pub fn icon(mut self, icon: impl Into<Icon>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    /// Asks before doing it. `note` says what follows, such as whether it can be undone.
    pub fn confirm(mut self, note: impl Into<SharedString>) -> Self {
        self.confirm = Some(note.into());
        self
    }

    /// The rows the action is for. It leaves the other selected ones alone, and says how many it takes.
    pub fn applies(mut self, applies: impl Fn(&T, &App) -> bool + 'static) -> Self {
        self.applies = Some(Rc::new(applies));
        self
    }

    /// Whether the action can be used now, whatever is selected.
    pub fn offer(mut self, offer: impl Fn(&App) -> Offer + 'static) -> Self {
        self.offer = Some(Rc::new(offer));
        self
    }
}

type LoadLayout = Rc<dyn Fn() -> LocalBoxFuture<'static, Option<String>>>;
type SaveLayout = Rc<dyn Fn(String) -> LocalBoxFuture<'static, ()>>;

/// Where a table's layout is kept between visits.
#[derive(Clone)]
pub struct LayoutStore {
    load: LoadLayout,
    save: SaveLayout,
}

impl LayoutStore {
    pub fn new<L, S>(load: impl Fn() -> L + 'static, save: impl Fn(String) -> S + 'static) -> Self
    where
        L: Future<Output = Option<String>> + 'static,
        S: Future<Output = ()> + 'static,
    {
        Self { load: Rc::new(move || Box::pin(load())), save: Rc::new(move |text| Box::pin(save(text))) }
    }
}

type OnSort = Rc<dyn Fn(Option<&SortBy>, &mut Window, &mut App)>;

/// What a table of `T` is: its columns, how a record is told apart and named, and what can be done.
pub struct RecordTableSpec<T> {
    label: SharedString,
    key: Text<T>,
    name: Text<T>,
    columns: Vec<RecordColumn<T>>,
    selectable: bool,
    row_actions: Vec<Rc<RowAction<T>>>,
    bulk_actions: Vec<Rc<BulkAction<T>>>,
    open: Option<Act<T>>,
    sort: Option<OnSort>,
    layout: Option<LayoutStore>,
    row_height: f32,
    search: Option<SharedString>,
    paged: bool,
}

impl<T: 'static> RecordTableSpec<T> {
    /// `label` names the table, such as `Workflows`. `key` must stay the same for a record between loads
    /// and differ between records: selection goes by it. `name` is what a person calls the record.
    pub fn new<K: Into<SharedString>, N: Into<SharedString>>(
        label: impl Into<SharedString>, key: impl Fn(&T) -> K + 'static, name: impl Fn(&T) -> N + 'static,
        columns: Vec<RecordColumn<T>>,
    ) -> Self {
        Self {
            label: label.into(),
            key: Rc::new(move |record| key(record).into()),
            name: Rc::new(move |record| name(record).into()),
            columns,
            selectable: false,
            row_actions: Vec::new(),
            bulk_actions: Vec::new(),
            open: None,
            sort: None,
            layout: None,
            row_height: 2.5,
            search: None,
            paged: false,
        }
    }

    /// Adds a column of checkboxes. Bulk actions do so too.
    pub fn selectable(mut self, selectable: bool) -> Self {
        self.selectable = selectable;
        self
    }

    pub fn row_action(mut self, action: RowAction<T>) -> Self {
        self.row_actions.push(Rc::new(action));
        self
    }

    pub fn bulk_action(mut self, action: BulkAction<T>) -> Self {
        self.bulk_actions.push(Rc::new(action));
        self.selectable = true;
        self
    }

    /// What a click on a row does.
    pub fn on_open(mut self, open: impl Fn(&Rc<T>, &mut Window, &mut App) + 'static) -> Self {
        self.open = Some(Rc::new(open));
        self
    }

    /// Leaves sorting to whoever supplies the rows, as a table with pages on a server must.
    pub fn on_sort(mut self, sort: impl Fn(Option<&SortBy>, &mut Window, &mut App) + 'static) -> Self {
        self.sort = Some(Rc::new(sort));
        self
    }

    pub fn layout(mut self, store: LayoutStore) -> Self {
        self.layout = Some(store);
        self
    }

    /// The height of a row in rems.
    pub fn row_height(mut self, rems: f32) -> Self {
        self.row_height = rems;
        self
    }

    /// Adds a search field over the text of all columns. `label` is its placeholder and its name.
    pub fn searchable(mut self, label: impl Into<SharedString>) -> Self {
        self.search = Some(label.into());
        self
    }

    /// Says that the rows are one page or one search result of many, so a selected row that is not
    /// among them may still exist.
    pub fn paged(mut self) -> Self {
        self.paged = true;
        self
    }
}
