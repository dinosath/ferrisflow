//! Everything, exported from its page document.

use gpui_kit::{
    AnyElement,
    App,
    AppContext as _,
    Context,
    Entity,
    FontWeight,
    IntoElement,
    ObjectFit,
    ParentElement as _,
    Render,
    SharedString,
    Styled as _,
    StyledImage as _,
    Task,
    WeakEntity,
    Window,
    div,
    img,
    prelude::FluentBuilder as _,
    px,
    rems,
    uniform_list,
};
use gpui_kit::component::{ActiveTheme as _, Icon, IndexPath, WindowExt as _, h_flex, v_flex};
use gpui_kit::component::accordion::Accordion;
use gpui_kit::component::alert::{Alert, AlertVariant};
use gpui_kit::component::badge::Badge;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::chart::{AreaChart, BarChart, LineChart, PieChart, RadarChart};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::collapsible::Collapsible;
use gpui_kit::component::combobox::{Combobox, ComboboxState};
use gpui_kit::component::date_picker::{DatePicker, DatePickerState};
use gpui_kit::component::description_list::DescriptionList;
use gpui_kit::component::form::{field, v_form};
use gpui_kit::component::group_box::{GroupBox, GroupBoxVariants as _};
use gpui_kit::component::input::{Input, InputState, NumberInput, Textarea, TextareaState};
use gpui_kit::component::marker::{Marker, MarkerContent, MarkerIcon, MarkerVariant};
use gpui_kit::component::notification::NotificationType;
use gpui_kit::component::progress::{Progress, ProgressCircle};
use gpui_kit::component::radio::RadioGroup;
use gpui_kit::component::resizable::{h_resizable, resizable_panel};
use gpui_kit::component::searchable_list::SearchableVec;
use gpui_kit::component::select::{Select, SelectState};
use gpui_kit::component::separator::Separator;
use gpui_kit::component::slider::{Slider, SliderState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::table::{Column, DataTable, TableDelegate, TableState};
use gpui_kit::component::tag::Tag;
use gpui_kit::component::text::TextView;
use gpui_kit::component::time_field::{TimeField, TimeFieldState};
use std::rc::Rc;

const KIND_OPTIONS: &[(&str, &str)] = &[
    ("a", "First"),
    ("b", "Second"),
];

const CITY_OPTIONS: &[(&str, &str)] = &[
    ("ath", "Athens"),
];

const SIZE_OPTIONS: &[(&str, &str)] = &[
    ("1", "Small"),
    ("2", "Large"),
];

/// One row of data.
#[derive(Clone, Debug, Default)]
pub struct BooksRow {
    pub author: SharedString,
    pub id: SharedString,
    pub pages: SharedString,
    pub status: SharedString,
    pub title: SharedString,
}

/// One row of data.
#[derive(Clone, Debug, Default)]
pub struct StatsGenresRow {
    pub count: f64,
    pub name: SharedString,
}

/// One row of data.
#[derive(Clone, Debug, Default)]
pub struct StatsMonthsRow {
    pub bought: f64,
    pub month: SharedString,
    pub read: f64,
}

/// The rows of the table `table`. Only the rows in view are drawn.
///
/// Not exported: selecting rows and what can be done with them: `Archive`. `TableState::multiple` is a start for it.
struct TableTable {
    view: WeakEntity<Everything>,
    rows: Vec<BooksRow>,
    columns: Vec<Column>,
}

impl TableDelegate for TableTable {
    fn columns_count(&self, _: &App) -> usize {
        self.columns.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }

    fn column(&self, index: usize, _: &App) -> Column {
        self.columns[index].clone()
    }

    fn render_td(
        &mut self, index: usize, column: usize, _: &mut Window, _: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let Some(item) = self.rows.get(index) else { return div().into_any_element() };
        match column {
            0 => div().truncate().child(item.title.clone()).into_any_element(),
            1 => div().truncate().child(item.pages.clone()).into_any_element(),
            2 => Tag::secondary().child(item.status.clone()).into_any_element(),
            _ => {
                h_flex()
                    .gap_1()
                    .child(
                        Button::new(SharedString::from(format!("table-row-0-{index}")))
                            .danger()
                            .label("Delete")
                            .on_click({
                                let (view, item) = (self.view.clone(), item.clone());
                                move |_, window, cx| {
                                    view.update(cx, |view, cx| view.table_row_0(&item, window, cx)).ok();
                                }
                            }),
                    )
                    .into_any_element()
            }
        }
    }
}

/// What the page asks of the app it is in.
pub trait EverythingHost {
    /// Runs a workflow. The error is shown to whoever started it.
    fn run(
        &self, workflow: &str, input: Vec<(&'static str, SharedString)>, window: &mut Window, cx: &mut App,
    ) -> Task<Result<(), SharedString>>;
    /// Loads data sources again, or all of them when none is named.
    fn refresh(&self, sources: &[&str], window: &mut Window, cx: &mut App);
    /// Goes to another screen.
    fn navigate(&self, to: SharedString, window: &mut Window, cx: &mut App);
}

/// What the page shows. The app fills it.
#[derive(Clone, Default)]
pub struct EverythingData {
    pub books: Vec<BooksRow>,
    pub books_count: SharedString,
    pub params_id: SharedString,
    pub show_alert: bool,
    pub state_query: SharedString,
    pub stats_done: f32,
    pub stats_genres: Vec<StatsGenresRow>,
    pub stats_months: Vec<StatsMonthsRow>,
    pub stats_unread: f32,
    pub stats_warning: SharedString,
}

pub struct Everything {
    host: Rc<dyn EverythingHost>,
    data: EverythingData,
    table: Entity<TableState<TableTable>>,
    sections_open: usize,
    more_open: bool,
    name: Entity<InputState>,
    about: Entity<TextareaState>,
    age: Entity<InputState>,
    kind: Entity<SelectState<Vec<SharedString>>>,
    city: Entity<ComboboxState<SearchableVec<SharedString>>>,
    news: bool,
    dark: bool,
    size: Option<usize>,
    born: Entity<DatePickerState>,
    at: Entity<TimeFieldState>,
    level: Entity<SliderState>,
    title: Entity<InputState>,
}

impl Everything {
    pub fn new(host: Rc<dyn EverythingHost>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let table = {
            let table = TableTable {
                view: cx.weak_entity(), rows: Vec::new(),
                columns: vec![
                    Column::new("title", "Title").width(px(384.0)),
                    Column::new("pages", "pages").width(px(176.0)).text_right(),
                    Column::new("status", "status").width(px(176.0)),
                    Column::new("actions", "").width(px(96.)),
                ],
            };
            cx.new(|cx| TableState::new(table, window, cx))
        };
        let sections_open = 0;
        let more_open = false;
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Ada"));
        let about = cx.new(|cx| TextareaState::new(window, cx).rows(3));
        let age = cx.new(|cx| InputState::new(window, cx).min(0.0).max(120.0).default_value("30"));
        let kind = cx.new(|cx| {
            SelectState::new(
                KIND_OPTIONS.iter().map(|(_, title)| SharedString::from(*title)).collect::<Vec<_>>(),
                Some(IndexPath::default().row(1)),
                window,
                cx,
            )
        });
        let city = cx.new(|cx| {
            ComboboxState::new(
                SearchableVec::new(CITY_OPTIONS.iter().map(|(_, title)| SharedString::from(*title)).collect::<Vec<_>>()),
                Vec::new(),
                window,
                cx,
            ).searchable(true)
        });
        let news = true;
        let dark = false;
        let size = None;
        let born = cx.new(|cx| DatePickerState::new(window, cx));
        let at = cx.new(|cx| TimeFieldState::new(window, cx));
        let level = cx.new(|_| SliderState::new().min(1.0).max(10.0).step(1.0).default_value(1.0));
        let title = cx.new(|cx| InputState::new(window, cx));
        Self {
            host,
            data: EverythingData::default(),
            table,
            sections_open,
            more_open,
            name,
            about,
            age,
            kind,
            city,
            news,
            dark,
            size,
            born,
            at,
            level,
            title,
        }
    }

    /// Shows new data.
    pub fn set_data(&mut self, data: EverythingData, cx: &mut Context<Self>) {
        self.data = data;
        self.table.update(cx, |table, cx| {
            table.delegate_mut().rows = self.data.books.clone();
            table.refresh(cx);
        });
        cx.notify();
    }

    /// Loads data again.
    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.host.refresh(&[], window, cx);
    }

    fn table_row_0_confirmed(
        &mut self, input: Vec<(&'static str, SharedString)>, window: &mut Window, cx: &mut Context<Self>,
    ) {
        let run = self.host.run("shop/delete", input, window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let result = run.await;
            this.update_in(cx, |this, window, cx| match result {
                Ok(()) => {
                    this.host.refresh(&["books"], window, cx);
                }
                Err(message) => window.push_notification((NotificationType::Error, message), cx),
            })
            .ok();
        })
        .detach();
    }

    /// Runs the workflow `shop/delete`.
    fn table_row_0(&mut self, item: &BooksRow, window: &mut Window, cx: &mut Context<Self>) {
        let input = vec![
            ("id", item.id.clone()),
        ];
        let question = SharedString::from(format!("Delete {}?", item.title));
        let view = cx.entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let (view, input) = (view.clone(), input.clone());
            alert.confirm().title(question.clone()).on_ok(move |_, window, cx| {
                view.update(cx, |view, cx| view.table_row_0_confirmed(input.clone(), window, cx));
                true
            })
        });
    }

    /// Opens the sheet `add`.
    fn table_toolbar_0(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.entity();
        window.open_sheet(cx, move |sheet, window, cx| {
            sheet.title("Add book").child(view.update(cx, |view, cx| view.add_content(window, cx)))
        });
    }

    /// Goes to another screen.
    fn read(&mut self, item: &BooksRow, window: &mut Window, cx: &mut Context<Self>) {
        self.host.navigate(SharedString::from(format!("/books/{}", item.id)), window, cx);
    }

    /// Runs the workflow `shop/save`.
    fn submit_contact(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = vec![
            ("name", self.name.read(cx).value()),
            ("about", self.about.read(cx).value()),
            ("age", self.age.read(cx).value()),
            ("kind", self.kind
                .read(cx)
                .selected_value()
                .and_then(|title| KIND_OPTIONS.iter().find(|option| option.1 == title.as_ref()))
                .map(|option| SharedString::from(option.0))
                .unwrap_or_default()),
            ("city", self.city
                .read(cx)
                .selected_value()
                .and_then(|title| CITY_OPTIONS.iter().find(|option| option.1 == title.as_ref()))
                .map(|option| SharedString::from(option.0))
                .unwrap_or_default()),
            ("news", SharedString::from(self.news.to_string())),
            ("dark", SharedString::from(self.dark.to_string())),
            ("size", self.size
                .and_then(|index| SIZE_OPTIONS.get(index))
                .map(|option| SharedString::from(option.0))
                .unwrap_or_default()),
            ("born", SharedString::from(self.born.read(cx).date().format("%Y-%m-%d").unwrap_or_default())),
            ("at", SharedString::from(self.at.read(cx).time().strftime("%H:%M").to_string())),
            ("level", SharedString::from(self.level.read(cx).value().end().to_string())),
            ("source", SharedString::from("page")),
        ];
        let run = self.host.run("shop/save", input, window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let result = run.await;
            this.update_in(cx, |this, window, cx| match result {
                Ok(()) => {
                    window.push_notification((NotificationType::Success, SharedString::from("Saved")), cx);
                    this.data.state_query = SharedString::from("saved");
                    cx.notify();
                    // Put the form back to its starting values here.
                    cx.notify();
                    // Show what the workflow returned here.
                    window.push_notification((NotificationType::Success, "Done"), cx);
                    this.host.navigate(SharedString::from("/done"), window, cx);
                }
                Err(message) => window.push_notification((NotificationType::Error, message), cx),
            })
            .ok();
        })
        .detach();
    }

    /// Closes what this is in.
    fn add_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.close_sheet(cx);
    }

    fn add_content(&mut self, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        v_flex()
            .w_full()
            .gap_4()
            .child(Input::new(&self.title).aria_label("Title"))
            .child(
                Button::new("add-close")
                    .secondary()
                    .label("Cancel")
                    .on_click(cx.listener(|this, _, window, cx| this.add_close(window, cx))),
            )
            .into_any_element()
    }
}

impl Render for Everything {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .w_full()
            .gap_4()
            .p_4()
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .justify_between()
                    .child(div().text_2xl().font_weight(FontWeight::SEMIBOLD).child("Everything"))
                    .child(div().flex_1().min_h_4())
                    .child(div().flex_none().size_4())
                    .child(div().w_full().text_color(cx.theme().warning).child(Icon::empty().path("icons/star.svg")))
                    .child(
                        h_flex()
                            .child(
                                Badge::new()
                                    .count(self.data.stats_unread as usize)
                                    .child(h_flex().min_h_4().min_w_4().child(Icon::empty().path("icons/bell.svg"))),
                            ),
                    )
                    .child(h_flex().child(Tag::info().outline().child("New")))
                    .child(
                        Button::new("refresh")
                            .ghost()
                            .icon(Icon::empty().path("icons/refresh-cw.svg"))
                            .label("Refresh")
                            .on_click(cx.listener(|this, _, window, cx| this.refresh(window, cx))),
                    ),
            )
            .child(
                div()
                    .when(self.data.show_alert, |frame| frame.child(
                        Alert::new("alert", self.data.stats_warning.clone())
                            .with_variant(AlertVariant::Warning)
                            .title("Heads up"),
                    )),
            )
            .child(
                div()
                    .w_full()
                    .grid()
                    .grid_cols(3)
                    .gap_4()
                    .child(
                        v_flex()
                            .w_full()
                            .gap_1()
                            .p_4()
                            .border_1()
                            .border_color(cx.theme().border)
                            .rounded_lg()
                            .child(div().text_sm().text_color(cx.theme().muted_foreground).child("Books"))
                            .child(div().text_2xl().font_weight(FontWeight::SEMIBOLD).child(self.data.books_count.clone())),
                    )
                    .child(
                        v_flex()
                            .w_full()
                            .gap_1p5()
                            .child(div().text_sm().child("Done"))
                            .child(Progress::new("bar").value(self.data.stats_done).accessibility_label("Done")),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(ProgressCircle::new("circle").size_8().value(40.0))
                            .child(div().text_sm().child("Read")),
                    ),
            )
            .child(
                v_flex()
                    .w_full()
                    .gap_4()
                    .child(
                        TabBar::new("sections")
                            .segmented()
                            .selected_index(self.sections_open)
                            .child(Tab::new().label("Charts"))
                            .child(Tab::new().label("Rows"))
                            .on_click(cx.listener(|this, index: &usize, _, cx| {
                                this.sections_open = *index;
                                cx.notify();
                            })),
                    )
                    .when(self.sections_open == 0, |tabs| {
                        tabs
                            .child(
                                v_flex()
                                    .w_full()
                                    .gap_4()
                                    .child(
                                        v_flex()
                                            .w_full()
                                            .gap_3()
                                            .child(div().font_weight(FontWeight::MEDIUM).child("Reads"))
                                            .child(
                                                div()
                                                    .w_full()
                                                    .h(rems(16.0))
                                                    .child(
                                                        AreaChart::new(self.data.stats_months.clone())
                                                            .id("area")
                                                            .accessibility_label("Reads")
                                                            .x(|row| row.month.clone())
                                                            .y_axis(true)
                                                            .y(|row| row.read)
                                                            .stroke(cx.theme().chart_1)
                                                            .fill(cx.theme().chart_1.opacity(0.25))
                                                            .name("read")
                                                            .natural()
                                                            .y(|row| row.bought)
                                                            .stroke(cx.theme().chart_4)
                                                            .fill(cx.theme().chart_4.opacity(0.25))
                                                            .name("bought")
                                                            .natural(),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        v_flex()
                                            .w_full()
                                            .gap_3()
                                            .child(
                                                div()
                                                    .w_full()
                                                    .h(rems(16.0))
                                                    .child(
                                                        BarChart::new(self.data.stats_months.clone())
                                                            .id("bars")
                                                            .accessibility_label("Bar chart")
                                                            .band(|row| row.month.clone())
                                                            .name("read")
                                                            .value(|row| row.read)
                                                            .fill({
                                                                let color = cx.theme().chart_1;
                                                                move |_, _, _, _| color
                                                            }),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        v_flex()
                                            .w_full()
                                            .gap_3()
                                            .child(
                                                div()
                                                    .w_full()
                                                    .h(rems(16.0))
                                                    .child(
                                                        LineChart::new(self.data.stats_months.clone())
                                                            .id("lines")
                                                            .accessibility_label("Line chart")
                                                            .x(|row| row.month.clone())
                                                            .y_axis(true)
                                                            .name("read")
                                                            .y(|row| row.read)
                                                            .stroke(cx.theme().chart_1)
                                                            .step_after(),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        v_flex()
                                            .w_full()
                                            .gap_3()
                                            .child(
                                                div()
                                                    .w_full()
                                                    .h(rems(16.0))
                                                    .child(
                                                        PieChart::new(self.data.stats_genres.clone())
                                                            .id("pie")
                                                            .accessibility_label("Pie chart")
                                                            .name("count")
                                                            .value(|row| row.count as f32)
                                                            .tooltip_name(|row| row.name.clone())
                                                            .inner_radius_ratio(0.6),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        v_flex()
                                            .w_full()
                                            .gap_3()
                                            .child(
                                                div()
                                                    .w_full()
                                                    .h(rems(16.0))
                                                    .child(
                                                        RadarChart::new(self.data.stats_genres.clone())
                                                            .id("radar")
                                                            .accessibility_label("Radar chart")
                                                            .label(|row| row.name.clone())
                                                            .value(|row| row.count)
                                                            .stroke(cx.theme().chart_1)
                                                            .fill(cx.theme().chart_1.opacity(0.2))
                                                            .name("count"),
                                                    ),
                                            ),
                                    ),
                            )
                    })
                    .when(self.sections_open == 1, |tabs| {
                        tabs
                            .child(
                                v_flex()
                                    .w_full()
                                    .gap_4()
                                    .child(
                                        v_flex()
                                            .w_full()
                                            .gap_3()
                                            .child(
                                                h_flex()
                                                    .gap_2()
                                                    .child(div().flex_1().font_weight(FontWeight::MEDIUM).child("Books"))
                                                    .child(
                                                        Button::new("table-toolbar-0")
                                                            .primary()
                                                            .label("Add book…")
                                                            .on_click(cx.listener(|this, _, window, cx| this.table_toolbar_0(window, cx))),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .h(rems(24.0))
                                                    .child(DataTable::new(&self.table).bordered(true).accessibility_label("Books")),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .h(rems(16.0))
                                            .child(
                                                {
                                                    let rows = self.data.books.clone();
                                                    uniform_list("list", rows.len(), move |range, _, _| {
                                                        rows[range].iter().map(|item| {
                                                        v_flex()
                                                            .p_2()
                                                            .child(div().child(item.title.clone()))
                                                            .child(div().text_xs().child(SharedString::from(format!("by {}", item.author))))
                                                    }).collect::<Vec<_>>()
                                                    })
                                                    .h_full()
                                                },
                                            ),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .grid()
                                            .grid_cols(3)
                                            .gap_4()
                                            .children(self.data.books.iter().enumerate().map(|(index, item)| {
                                                v_flex()
                                                    .min_w_0()
                                                    .gap_2()
                                                    .child(
                                                        GroupBox::new()
                                                            .id("card")
                                                            .outline()
                                                            .title(item.title.clone())
                                                            .child(
                                                                v_flex()
                                                                    .w_full()
                                                                    .gap_4()
                                                                    .child(div().child(format!("by {}", item.author)))
                                                                    .child(div().when(item.status == "new", |frame| frame.child(h_flex().child(Tag::secondary().child("New")))))
                                                                    .child(
                                                                        Button::new(SharedString::from(format!("read-{index}")))
                                                                            .secondary()
                                                                            .label("Read")
                                                                            .on_click({
                                                                                let item = item.clone();
                                                                                cx.listener(move |this, _, window, cx| this.read(&item, window, cx))
                                                                            }),
                                                                    ),
                                                            ),
                                                    )
                                            })),
                                    ),
                            )
                    }),
            )
            .child(
                div()
                    .w_full()
                    .h(rems(16.0))
                    .child(
                        h_resizable("panes")
                            .child(
                                resizable_panel()
                                    .child(TextView::markdown("left", SharedString::from("Some **Markdown**.")).selectable(true)),
                            )
                            .child(
                                resizable_panel()
                                    .child(
                                        DescriptionList::new()
                                            .columns(1)
                                            .item("Id", self.data.params_id.clone(), 1)
                                            .item("Query", self.data.state_query.clone(), 1),
                                    ),
                            ),
                    ),
            )
            .child(
                Accordion::new("faq")
                    .multiple(true)
                    .item(|item| item.title("Why?").open(true).child(v_flex().w_full().gap_4().child(div().child("Because.")))),
            )
            .child(
                Collapsible::new()
                    .open(self.more_open)
                    .child(
                        Button::new("more-toggle")
                            .ghost()
                            .label("More")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.more_open = !this.more_open;
                                cx.notify();
                            })),
                    )
                    .content(
                        v_flex()
                            .w_full()
                            .gap_4()
                            .child(
                                v_flex()
                                    .w_full()
                                    .gap_1()
                                    .child(img(SharedString::from("https://example.com/cover.png")).w_full().object_fit(ObjectFit::Cover))
                                    .child(div().text_sm().text_color(cx.theme().muted_foreground).child("The cover")),
                            )
                            .child(
                                Marker::new()
                                    .id("marker")
                                    .with_variant(MarkerVariant::Separator)
                                    .icon(MarkerIcon::new().child(Icon::empty().path("icons/calendar.svg")))
                                    .content(MarkerContent::new().text(SharedString::from("Today"))),
                            ),
                    ),
            )
            .child(Separator::horizontal().label("or"))
            .child(
                v_flex()
                    .w_full()
                    .gap_4()
                    .child(
                        v_form()
                            .columns(2)
                            .child(
                                field()
                                    .label("Name")
                                    .description("As others see it")
                                    .required(true)
                                    .child(v_flex().w_full().gap_1p5().child(Input::new(&self.name).aria_label("name"))),
                            )
                            .child(field().label("About").child(Textarea::new(&self.about).aria_label("About")))
                            .child(field().label("Age").child(NumberInput::new(&self.age).accessibility_label("Age")))
                            .child(field().label("Kind").child(Select::new(&self.kind).accessibility_label("Kind")))
                            .child(field().label("City").child(Combobox::new(&self.city).placeholder("City")))
                            .child(
                                field()
                                    .child(
                                        Checkbox::new("news")
                                            .checked(self.news)
                                            .label("News")
                                            .on_change(cx.listener(|this, on: &bool, _, cx| {
                                                this.news = *on;
                                                cx.notify();
                                            })),
                                    ),
                            )
                            .child(
                                field()
                                    .child(
                                        Switch::new("dark")
                                            .checked(self.dark)
                                            .label("Dark")
                                            .on_change(cx.listener(|this, on: &bool, _, cx| {
                                                this.dark = *on;
                                                cx.notify();
                                            })),
                                    ),
                            )
                            .child(
                                field()
                                    .label("Size")
                                    .child(
                                        RadioGroup::vertical("size")
                                            .selected_index(self.size)
                                            .children(SIZE_OPTIONS.iter().map(|(_, title)| SharedString::from(*title)))
                                            .on_change(cx.listener(|this, index: &usize, _, cx| {
                                                this.size = Some(*index);
                                                cx.notify();
                                            })),
                                    ),
                            )
                            .child(field().label("Born").child(DatePicker::new(&self.born).accessibility_label("Born").cleanable(true)))
                            .child(field().label("At").child(TimeField::new(&self.at)))
                            .child(field().label("Level").child(Slider::new(&self.level).accessibility_label("Level"))),
                    )
                    .child(
                        h_flex()
                            .child(
                                Button::new("contact-submit")
                                    .primary()
                                    .label("Send")
                                    .on_click(cx.listener(|this, _, window, cx| this.submit_contact(window, cx))),
                            ),
                    ),
            )
    }
}
