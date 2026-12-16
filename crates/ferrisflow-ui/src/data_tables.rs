//! Browsing the tables of the connected database.

use crate::parts;
use ferrisflow_client::{Backend, DatabaseTables, Remote, TableRecords};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AppContext as _, Context, Entity, InteractiveElement as _, StatefulInteractiveElement as _, IntoElement, ParentElement as _, Render,
    Styled as _, Subscription, Task, Window, div,
    component::{
        ActiveTheme as _,
        button::Button,
        empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle},
        h_flex,
        input::{Input, InputEvent, InputState},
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

pub struct DataTables {
    backend: Rc<dyn Backend>,
    tables: Remote<DatabaseTables>,
    selected: Option<String>,
    records: Remote<TableRecords>,
    search: Entity<InputState>,
    _tables_task: Option<Task<()>>,
    _records_task: Option<Task<()>>,
    _subscription: Subscription,
}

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
            search,
            _tables_task: None,
            _records_task: None,
            _subscription: subscription,
        };
        this.load_tables(cx);
        this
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

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let list = match self.tables.value() {
            Some(found) => v_flex()
                .gap_1()
                .children(found.tables.iter().enumerate().map(|(index, table)| {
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
                        .child(table.clone())
                        .on_click(cx.listener(move |this, _, _, cx| this.select(name.clone(), cx)))
                }))
                .into_any_element(),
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
    }

    fn render_records(&self, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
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
        v_flex()
            .gap_3()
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
                    .child(TableHeader::new().child(TableRow::new().children(
                        records.columns.iter().map(|column| TableHead::new().child(column.clone())),
                    )))
                    .child(TableBody::new().children(matching.iter().take(ROW_LIMIT).enumerate().map(
                        |(index, row)| {
                            TableRow::new().id(("record", index)).children(records.columns.iter().map(|column| {
                                TableCell::new().overflow_hidden().child(one_line(&cell_text(&row[column.as_str()])))
                            }))
                        },
                    )))
                    .into_any_element()
            })
            .into_any_element()
    }
}

impl Render for DataTables {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .child(parts::page_header(
                "Data tables",
                Button::new("refresh-tables")
                    .outline()
                    .icon(IconName::RefreshCw)
                    .label("Refresh")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.load_tables(cx);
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
                            .when(self.selected.is_some(), |column| {
                                column.child(Input::new(&self.search).prefix(IconName::Search).cleanable(true))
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
