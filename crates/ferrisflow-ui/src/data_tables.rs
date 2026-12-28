//! Browsing the tables of the connected database.

use crate::{
    data_transfer::{self, Data, Imported},
    nav::{Navigate, Route},
    parts,
    plugins::{
        view::all_workflows,
        view_model::{PluginTable, plugin_tables},
    },
    workflow_records::{RecordForm, Saved, board, matches_query, record_option},
};
use ferrisflow_client::{Backend, DatabaseTables, Remote, TableRecords, Workflow};
use gpui_kit::assets::IconName;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AppContext as _, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, StatefulInteractiveElement as _, Subscription, Task, Window, div,
    component::{
        ActiveTheme as _, WindowExt as _,
        button::{Button, ButtonVariants as _},
        dialog::DialogButtonProps,
        empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle},
        form::Field,
        h_flex,
        input::{Input, InputEvent, InputState},
        notification::NotificationType,
        scroll::ScrollableElement as _,
        skeleton::Skeleton,
        table::{Table, TableBody, TableCell, TableHead, TableHeader, TableRow},
        v_flex,
    },
};
use serde_json::Value;
use std::rc::Rc;

/// Rows shown at once; the rest is reachable by narrowing the search.
const ROW_LIMIT: usize = 200;

/// How the workflows table is shown. Other tables are always a plain table.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Layout {
    Table,
    Board,
    Form,
}

/// A search the person named so they can come back to it. Kept until the app closes.
#[derive(Clone, Debug, PartialEq)]
struct SavedSearch {
    name: String,
    /// The table it was saved on, and the text it searches for.
    table: String,
    query: String,
}

pub struct DataTables {
    backend: Rc<dyn Backend>,
    tables: Remote<DatabaseTables>,
    selected: Option<String>,
    records: Remote<TableRecords>,
    /// The row shown in the inspector, as an index among the rows that match the search.
    record: Option<usize>,
    search: Entity<InputState>,
    /// Tables that enabled plugins add. They open as their own screen.
    plugin_tables: Vec<PluginTable>,
    saved: Vec<SavedSearch>,
    /// The custom view applied last, as an index into `saved`. Its tab shows until another view is picked.
    active_custom: Option<usize>,
    /// Whether the collapsed "System" group of the table list is open.
    show_system: bool,
    layout: Layout,
    workflows: Remote<Vec<Workflow>>,
    /// The record the form shows, with the form itself.
    form: Option<(i32, Entity<RecordForm>)>,
    _form_subscription: Option<Subscription>,
    _import_subscription: Option<Subscription>,
    _workflows_task: Option<Task<()>>,
    _tables_task: Option<Task<()>>,
    _records_task: Option<Task<()>>,
    _plugins_task: Option<Task<()>>,
    _subscription: Subscription,
}

impl EventEmitter<Navigate> for DataTables {}

/// A cell as text: strings as they are, everything else as compact JSON.
fn cell_text(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// One line for a table cell: whitespace collapsed, long values cut.
fn one_line(text: &str) -> String {
    const LIMIT: usize = 80;
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() > LIMIT {
        format!("{}…", collapsed.chars().take(LIMIT).collect::<String>())
    } else {
        collapsed
    }
}

impl DataTables {
    pub fn new(backend: Rc<dyn Backend>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search records"));
        let subscription = cx.subscribe_in(&search, window, |_, _, _: &InputEvent, _, cx| cx.notify());
        let mut this = Self {
            backend,
            tables: Remote::default(),
            selected: None,
            records: Remote::default(),
            record: None,
            search,
            plugin_tables: Vec::new(),
            saved: Vec::new(),
            active_custom: None,
            show_system: false,
            layout: Layout::Table,
            workflows: Remote::default(),
            form: None,
            _form_subscription: None,
            _import_subscription: None,
            _workflows_task: None,
            _tables_task: None,
            _records_task: None,
            _plugins_task: None,
            _subscription: subscription,
        };
        this.load_tables(cx);
        this.load_plugin_tables(cx);
        this
    }

    /// A failed load leaves the plugin list empty: the database tables are the screen's job.
    fn load_plugin_tables(&mut self, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        self._plugins_task = Some(cx.spawn(async move |this, cx| {
            let found = backend.plugins().await.map(|plugins| plugin_tables(&plugins)).unwrap_or_default();
            this.update(cx, |this, cx| {
                this.plugin_tables = found;
                cx.notify();
            })
            .ok();
        }));
    }

    fn ask_for_search_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(table) = self.selected.clone() else { return };
        let query = self.search.read(cx).value().trim().to_owned();
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Name"));
        let page = cx.entity();
        let muted = cx.theme().muted_foreground;
        let description = if query.is_empty() {
            format!("Saves {table} without a search.")
        } else {
            format!("Saves the search “{query}” on {table}.")
        };
        window.open_dialog(cx, move |dialog, _, _| {
            let (page, name, table, query) = (page.clone(), name.clone(), table.clone(), query.clone());
            dialog
                .title("Save custom view")
                .child(
                    v_flex()
                        .gap_2()
                        .child(div().text_sm().text_color(muted).child(description.clone()))
                        .child(Field::new().label("Name").child(Input::new(&name).aria_label("View name"))),
                )
                .button_props(DialogButtonProps::default().ok_text("Save"))
                .footer(parts::confirm_footer("Save"))
                .on_ok(move |_, window, cx| {
                    let name = name.read(cx).value().trim().to_owned();
                    if name.is_empty() {
                        window.push_notification((NotificationType::Warning, "Name the search to save it."), cx);
                        return false;
                    }
                    page.update(cx, |this, cx| {
                        this.saved.push(SavedSearch { name, table: table.clone(), query: query.clone() });
                        cx.notify();
                    });
                    true
                })
        });
    }

    /// Load the workflows for the board and the form, then show the form's record.
    fn load_workflows(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let revision = self.workflows.begin();
        let backend = self.backend.clone();
        self._workflows_task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = all_workflows(&*backend).await;
            this.update_in(cx, |this, window, cx| {
                this.workflows.finish(revision, result);
                this.show_record(None, window, cx);
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Open `id` in the form, or the first matching record when `id` is `None` or gone.
    fn show_record(&mut self, id: Option<i32>, window: &mut Window, cx: &mut Context<Self>) {
        let wanted = id.or(self.form.as_ref().map(|(id, _)| *id));
        let query = self.search.read(cx).value().to_string();
        let found = self.workflows.value().and_then(|all| {
            all.iter()
                .find(|workflow| Some(workflow.id) == wanted)
                .or_else(|| all.iter().find(|workflow| matches_query(workflow, &query)))
                .cloned()
        });
        let Some(workflow) = found else {
            self.form = None;
            self._form_subscription = None;
            return;
        };
        let (backend, record) = (self.backend.clone(), workflow.id);
        let form = cx.new(|cx| RecordForm::new(backend, workflow, window, cx));
        self._form_subscription = Some(cx.subscribe_in(&form, window, |this, _, _: &Saved, window, cx| {
            this.load_workflows(window, cx);
        }));
        self.form = Some((record, form));
    }

    fn set_layout(&mut self, layout: Layout, window: &mut Window, cx: &mut Context<Self>) {
        self.layout = layout;
        self.active_custom = None;
        if layout != Layout::Table {
            self.load_workflows(window, cx);
        }
        cx.notify();
    }

    fn apply_search(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(saved) = self.saved.get(index).cloned() else { return };
        self.search.update(cx, |input, cx| input.set_value(saved.query, window, cx));
        if self.selected.as_deref() != Some(saved.table.as_str()) {
            self.select(saved.table, cx);
        }
        self.active_custom = Some(index);
        self.layout = Layout::Table;
        cx.notify();
    }

    fn load_tables(&mut self, cx: &mut Context<Self>) {
        let revision = self.tables.begin();
        let backend = self.backend.clone();
        self._tables_task = Some(cx.spawn(async move |this, cx| {
            let result = backend.database_tables().await;
            this.update(cx, |this, cx| {
                // Open the first table, preferring workflows as the old app did.
                if this.selected.is_none() {
                    if let Ok(found) = &result {
                        let first = found
                            .tables
                            .iter()
                            .find(|table| *table == "workflows")
                            .or_else(|| found.tables.first())
                            .cloned();
                        if let Some(table) = first {
                            this.select(table, cx);
                        }
                    }
                }
                this.tables.finish(revision, result);
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn select(&mut self, table: String, cx: &mut Context<Self>) {
        self.selected = Some(table.clone());
        self.record = None;
        let revision = self.records.begin();
        let backend = self.backend.clone();
        self._records_task = Some(cx.spawn(async move |this, cx| {
            let result = backend.table_records(&table).await;
            this.update(cx, |this, cx| {
                // Ignore a reply for a table the person has already left.
                if this.selected.as_deref() == Some(table.as_str()) {
                    this.records.finish(revision, result);
                    cx.notify();
                }
            })
            .ok();
        }));
        cx.notify();
    }

    fn ask_to_import(&mut self, table: String, window: &mut Window, cx: &mut Context<Self>) {
        let form = data_transfer::open_import(self.backend.clone(), Data::table(&table), window, cx);
        self._import_subscription = Some(cx.subscribe(&form, move |this, _, _: &Imported, cx| {
            // The person may have moved on to another table while the import ran.
            if this.selected.as_deref() == Some(table.as_str()) {
                this.select(table.clone(), cx);
            }
        }));
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let list = match self.tables.value() {
            Some(found) => {
                let (system, own): (Vec<(usize, &String)>, Vec<(usize, &String)>) =
                    found.tables.iter().enumerate().partition(|(_, table)| ferrisflow_client::tables::is_system_table(table));
                let row = |index: usize, table: &String, cx: &mut Context<Self>| {
                    let name = table.clone();
                    let selected = self.selected.as_deref() == Some(table.as_str());
                    let theme = cx.theme();
                    h_flex()
                        .id(("data-table", index))
                        .gap_2()
                        .px_2()
                        .py_1p5()
                        .rounded_md()
                        .cursor_pointer()
                        .when(selected, |row| row.bg(theme.accent).text_color(theme.accent_foreground))
                        .when(!selected, |row| row.hover(|style| style.bg(theme.accent.opacity(0.5))))
                        .child(IconName::Table)
                        .child(div().child(ferrisflow_client::tables::friendly_table_name(table)).test_text(ferrisflow_client::tables::friendly_table_name(table)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.active_custom = None;
                            this.select(name.clone(), cx)
                        }))
                };
                let mut column = v_flex().gap_1();
                for (index, table) in own {
                    column = column.child(row(index, table, cx));
                }
                if !system.is_empty() {
                    let toggle = if self.show_system { "Hide system tables" } else { "System tables" };
                    column = column.child(
                        Button::new("toggle-system-tables")
                            .ghost()
                            .w_full()
                            .justify_start()
                            .label(format!("{toggle} ({})", system.len()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_system = !this.show_system;
                                cx.notify();
                            })),
                    );
                    if self.show_system {
                        for (index, table) in system {
                            column = column.child(row(index, table, cx));
                        }
                    }
                }
                column.into_any_element()
            }
            None if self.tables.is_first_load() => v_flex()
                .gap_2()
                .children((0..6usize).map(|_| Skeleton::new().h_6().w_full()))
                .into_any_element(),
            None => parts::load_error(
                "tables-error",
                self.tables.error().unwrap_or_default().to_owned().into(),
                cx.listener(|this, _, _, cx| this.load_tables(cx)),
            )
            .into_any_element(),
        };
        v_flex()
            .id("data-table-list")
            .w_64()
            .flex_none()
            .h_full()
            .gap_2()
            .p_3()
            .border_r_1()
            .border_color(cx.theme().border)
            .overflow_y_scrollbar()
            .child(
                div().px_2().text_sm().text_color(muted).child(
                    self.tables
                        .value()
                        .map(|found| found.backend.to_uppercase())
                        .unwrap_or_else(|| "DATABASE".to_owned()),
                ),
            )
            .child(list)
            .when(!self.plugin_tables.is_empty(), |column| {
                column
                    .child(div().px_2().pt_2().text_sm().text_color(muted).child("PLUGIN TABLES"))
                    .children(self.plugin_tables.iter().map(|table| {
                        let route = Route::PluginView(table.plugin_uid.clone(), table.view_id.clone());
                        Button::new(SharedString::from(format!("plugin-table-{}-{}", table.plugin_uid, table.view_id)))
                            .ghost()
                            .w_full()
                            .justify_start()
                            .icon(IconName::Table)
                            .label(table.name.clone())
                            .on_click(cx.listener(move |_, _, _, cx| cx.emit(Navigate(route.clone()))))
                    }))
            })
            .when(!self.saved.is_empty(), |column| {
                column
                    .child(div().px_2().pt_2().text_sm().text_color(muted).child("CUSTOM VIEWS"))
                    .children(self.saved.iter().enumerate().map(|(index, saved)| {
                        Button::new(SharedString::from(format!("saved-search-{}-{}", saved.table, saved.name)))
                            .ghost()
                            .w_full()
                            .justify_start()
                            .icon(IconName::Search)
                            .label(saved.name.clone())
                            .on_click(cx.listener(move |this, _, window, cx| this.apply_search(index, window, cx)))
                    }))
            })
    }

    /// The board or the form of the workflows table, with their own loading and error states.
    fn render_workflow_layout(&self, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let Some(workflows) = self.workflows.value() else {
            if self.workflows.is_first_load() {
                return v_flex()
                    .gap_2()
                    .children((0..6usize).map(|_| Skeleton::new().h_8().w_full()))
                    .into_any_element();
            }
            return parts::load_error(
                "workflows-error",
                self.workflows.error().unwrap_or_default().to_owned().into(),
                cx.listener(|this, _, window, cx| this.load_workflows(window, cx)),
            )
            .into_any_element();
        };
        let query = self.search.read(cx).value().to_string();
        match self.layout {
            Layout::Form => {
                let selected = self.form.as_ref().map(|(id, _)| *id);
                let options: Vec<_> = workflows
                    .iter()
                    .filter(|workflow| matches_query(workflow, &query))
                    .map(|workflow| {
                        let id = workflow.id;
                        record_option(workflow, selected == Some(id))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.show_record(Some(id), window, cx);
                                cx.notify();
                            }))
                    })
                    .collect();
                h_flex()
                    .gap_4()
                    .items_start()
                    .child(v_flex().w_64().flex_none().gap_1().children(options))
                    .child(match &self.form {
                        Some((_, form)) => form.clone().into_any_element(),
                        None => Empty::new()
                            .header(EmptyHeader::new().title(EmptyTitle::new().child("No records to display")))
                            .into_any_element(),
                    })
                    .into_any_element()
            }
            _ => board(workflows, &query, cx).into_any_element(),
        }
    }

    /// The views of the workflows table, and the custom view applied to any table: its tab is
    /// selected in place of the layout tabs, as the old app showed it.
    fn render_layout_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let custom = self.active_custom.and_then(|index| self.saved.get(index)).map(|saved| saved.name.clone());
        let on_workflows = self.selected.as_deref() == Some("workflows");
        h_flex()
            .gap_1()
            .when(on_workflows, |row| {
                row.children([(Layout::Table, "Table"), (Layout::Board, "Board"), (Layout::Form, "Form")].map(
                    |(layout, label)| {
                        let button = Button::new(label).label(label);
                        let selected = custom.is_none() && self.layout == layout;
                        let button = if selected { button.outline() } else { button.ghost() };
                        button.on_click(cx.listener(move |this, _, window, cx| this.set_layout(layout, window, cx)))
                    },
                ))
            })
            .when_some(custom, |row, name| {
                row.child(
                    Button::new("active-custom-view")
                        .outline()
                        .icon(IconName::Sparkles)
                        .label(name)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.layout = Layout::Table;
                            cx.notify();
                        })),
                )
            })
    }

    fn render_records(&self, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        if self.selected.as_deref() == Some("workflows") && self.layout != Layout::Table {
            return self.render_workflow_layout(cx);
        }
        let Some(table) = self.selected.clone() else {
            return Empty::new()
                .header(
                    EmptyHeader::new()
                        .title(EmptyTitle::new().child("No tables"))
                        .description(EmptyDescription::new().child("The connected database has no tables.")),
                )
                .into_any_element();
        };
        if self.records.is_first_load() {
            return v_flex()
                .gap_2()
                .children((0..6usize).map(|_| Skeleton::new().h_8().w_full()))
                .into_any_element();
        }
        let Some(records) = self.records.value() else {
            return parts::load_error(
                "records-error",
                self.records.error().unwrap_or_default().to_owned().into(),
                cx.listener(move |this, _, _, cx| {
                    if let Some(table) = this.selected.clone() {
                        this.select(table, cx);
                    }
                }),
            )
            .into_any_element();
        };
        let needle = self.search.read(cx).value().trim().to_lowercase();
        let matching: Vec<&Value> = records
            .rows
            .iter()
            .filter(|row| {
                needle.is_empty()
                    || records.columns.iter().any(|column| cell_text(&row[column.as_str()]).to_lowercase().contains(&needle))
            })
            .collect();
        let total = matching.len();
        let muted = cx.theme().muted_foreground;
        let summary = if total > ROW_LIMIT {
            format!("{table} · showing the first {ROW_LIMIT} of {total} records")
        } else {
            format!("{table} · {total} records")
        };
        if records.rows.is_empty() {
            return Empty::new()
                .header(
                    EmptyHeader::new()
                        .title(EmptyTitle::new().child("No records"))
                        .description(EmptyDescription::new().child(format!("{table} is empty."))),
                )
                .into_any_element();
        }
        let inspected = self.record.and_then(|index| matching.get(index).copied());
        let list = v_flex()
            .gap_3()
            .flex_1()
            .min_w_0()
            .child(div().text_sm().text_color(muted).child(summary))
            .child(if matching.is_empty() {
                Empty::new()
                    .header(
                        EmptyHeader::new()
                            .title(EmptyTitle::new().child("No matching records"))
                            .description(EmptyDescription::new().child("Try a different search.")),
                    )
                    .into_any_element()
            } else {
                Table::new()
                    .child(TableHeader::new().child(TableRow::new().child(TableHead::new().flex_none().w_10()).children(
                        records.columns.iter().map(|column| TableHead::new().child(column.clone())),
                    )))
                    .child(TableBody::new().children(matching.iter().take(ROW_LIMIT).enumerate().map(
                        |(index, row)| {
                            TableRow::new()
                                .id(("record", index))
                                .child(TableCell::new().flex_none().w_10().child(
                                    Button::new(("show-record", index))
                                        .ghost()
                                        .icon(IconName::Eye)
                                        .tooltip(format!("Show record {}", index + 1))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.record = Some(index);
                                            cx.notify();
                                        })),
                                ))
                                .children(records.columns.iter().map(|column| {
                                    TableCell::new().overflow_hidden().child(one_line(&cell_text(&row[column.as_str()])))
                                }))
                        },
                    )))
                    .into_any_element()
            });
        h_flex()
            .gap_6()
            .items_start()
            .child(list)
            .when_some(inspected, |row, record| row.child(self.record_inspector(&records.columns, record, cx)))
            .into_any_element()
    }

    /// Every field of one record in full, since the table shows each cell on one line.
    fn record_inspector(&self, columns: &[String], row: &Value, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let muted = cx.theme().muted_foreground;
        v_flex()
            .id("record-inspector")
            .w(gpui_kit::px(380.))
            .flex_shrink_0()
            .gap_3()
            .child(
                h_flex()
                    .justify_between()
                    .child(div().font_weight(gpui_kit::FontWeight::SEMIBOLD).child("Record"))
                    .child(
                        Button::new("close-record")
                            .ghost()
                            .icon(IconName::X)
                            .tooltip("Close record")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.record = None;
                                cx.notify();
                            })),
                    ),
            )
            .children(columns.iter().map(|column| {
                let text = cell_text(&row[column.as_str()]);
                v_flex()
                    .gap_1()
                    .child(div().text_sm().text_color(muted).child(column.clone()))
                    .child(div().child(text.clone()).test_text(format!("{column}: {text}")))
            }))
            .into_any_element()
    }
}

impl Render for DataTables {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let transferable = self.selected.clone().filter(|table| ferrisflow_client::tables::is_transferable(table));
        v_flex()
            .size_full()
            .child(parts::page_header(
                "Data tables",
                Button::new("refresh-tables")
                    .outline()
                    .icon(IconName::RefreshCw)
                    .label("Refresh")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.load_tables(cx);
                        this.load_plugin_tables(cx);
                        if this.layout != Layout::Table {
                            this.load_workflows(window, cx);
                        }
                        if let Some(table) = this.selected.clone() {
                            this.select(table, cx);
                        }
                    })),
                cx,
            ))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_stretch()
                    .child(self.render_sidebar(cx))
                    .child(
                        v_flex()
                            .id("data-table-body")
                            .flex_1()
                            .min_w_0()
                            .gap_3()
                            .p_6()
                            .overflow_y_scrollbar()
                            .when(self.selected.as_deref() == Some("workflows") || self.active_custom.is_some(), |column| {
                                column.child(self.render_layout_tabs(cx))
                            })
                            .when(self.selected.is_some(), |column| {
                                column.child(
                                    h_flex()
                                        .gap_2()
                                        .child(div().flex_1().child(
                                            Input::new(&self.search).prefix(IconName::Search).cleanable(true),
                                        ))
                                        .child(
                                            Button::new("save-search")
                                                .outline()
                                                .label("+ Custom view")
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.ask_for_search_name(window, cx)
                                                })),
                                        )
                                        .when_some(transferable, |row, table| {
                                            let data = Data::table(&table);
                                            row.child(
                                                Button::new("import-rows")
                                                    .outline()
                                                    .icon(IconName::Upload)
                                                    .label("Import…")
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        this.ask_to_import(table.clone(), window, cx)
                                                    })),
                                            )
                                            .child(data_transfer::export_button("Export", self.backend.clone(), data))
                                        }),
                                )
                            })
                            .child(self.render_records(cx)),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cells_become_one_short_line() {
        assert_eq!(one_line("{\n  \"a\": 1\n}"), "{ \"a\": 1 }");
        assert_eq!(one_line(&"x".repeat(200)).chars().count(), 81);
        assert_eq!(cell_text(&Value::Null), "");
        assert_eq!(cell_text(&serde_json::json!(true)), "true");
    }
}
