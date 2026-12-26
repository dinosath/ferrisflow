//! The live preview of a data view: its table, form, board, gallery or calendar, drawn with
//! the records the view would show. Without records it shows sample rows.

use super::PageEditor;
use super::fields;
use ferrisflow_client::page_document::{self as pd, field_label, field_name, field_required, preview_value, sample_value};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    table::{Table, TableBody, TableCell, TableHead, TableHeader, TableRow},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::{AnyElement, Context, IntoElement, ParentElement as _, SharedString, Styled as _, div};
use serde_json::Value;

const SAMPLE_ROWS: usize = 3;

/// One row of a table: the record id and one value per visible field.
type Row = (String, Vec<String>);

/// The table rows: live records when the view has them, otherwise sample rows.
fn rows(editor: &PageEditor, visible: &[Value]) -> Option<Vec<Row>> {
    let records = editor.preview.value()?;
    Some(
        records
            .iter()
            .map(|record| {
                let id = record.get("id").map(preview_value).unwrap_or_else(|| "—".into());
                let values = visible
                    .iter()
                    .map(|field| {
                        let name = field_name(field);
                        if name == "published" {
                            preview_value(record.get("published").unwrap_or(&Value::Null))
                        } else if name == "id" {
                            id.clone()
                        } else {
                            preview_value(record.pointer(&format!("/data/{name}")).unwrap_or(&Value::Null))
                        }
                    })
                    .collect();
                (id, values)
            })
            .collect(),
    )
}

fn sample_rows(visible: &[Value]) -> Vec<Row> {
    (0..SAMPLE_ROWS)
        .map(|row| {
            (
                (100 + row).to_string(),
                visible.iter().map(|field| sample_value(field_name(field), row)).collect(),
            )
        })
        .collect()
}

/// The entries a visitor sees. The other renderings below stand in for screens with sample data and
/// buttons that are off, which would mislead someone who is reading the page rather than building it.
fn render_entries(editor: &PageEditor, visible: &[Value], columns: &[String], cx: &mut Context<PageEditor>) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    let note = |text: &'static str| div().py_4().text_sm().text_color(muted).child(text).test_text(text).into_any_element();
    if fields::visualization(&editor.doc) == "form" {
        return note("Sign in to fill in this form.");
    }
    if editor.preview.error().is_some() {
        return note("These entries can’t be shown without signing in.");
    }
    let Some(entries) = rows(editor, visible) else { return note("Loading entries…") };
    if entries.is_empty() {
        return note("No entries yet.");
    }
    let mut head = TableRow::new();
    for label in columns {
        head = head.child(TableHead::new().child(label.clone()));
    }
    let mut body = TableBody::new();
    for (id, values) in entries {
        let mut line = TableRow::new().id(SharedString::from(format!("entry-{id}")));
        for value in values {
            line = line.child(TableCell::new().child(div().child(value.clone()).test_text(value)));
        }
        body = body.child(line);
    }
    Table::new().child(TableHeader::new().child(head)).child(body).into_any_element()
}

/// The data view as it will look, for the canvas element of a view.
pub(super) fn render(editor: &PageEditor, cx: &mut Context<PageEditor>) -> AnyElement {
    let doc = &editor.doc;
    let kind = fields::visualization(doc);
    let title = doc.get("name").and_then(Value::as_str).unwrap_or("Untitled view").to_owned();
    let source = doc.get("source").and_then(Value::as_str).unwrap_or_default().to_owned();
    let show_description = doc.pointer("/options/showDescription").and_then(Value::as_bool).unwrap_or(false);
    let action = |key: &str, default: bool| {
        doc.pointer(&format!("/options/userActions/{key}")).and_then(Value::as_bool).unwrap_or(default)
    };
    let create_label = doc.pointer("/options/buttons/createLabel").and_then(Value::as_str).unwrap_or("Create").to_owned();
    let muted = cx.theme().muted_foreground;
    let content_fields = pd::content_type_fields(&editor.content_types, &source);
    let visible = pd::visible_fields(doc, &content_fields);
    let columns: Vec<String> = visible.iter().map(|field| field_label(doc, field)).collect();
    if editor.viewing {
        return render_entries(editor, &visible, &columns, cx);
    }

    let header = h_flex()
        .justify_between()
        .items_start()
        .child(
            v_flex()
                .gap_1()
                .child(div().text_xs().text_color(muted).child("LIVE PREVIEW"))
                .child(div().text_lg().font_weight(gpui_kit::FontWeight::SEMIBOLD).child(title))
                .when(show_description, |column| {
                    column.child(div().text_sm().text_color(muted).child(format!("Records from {source}")))
                }),
        )
        .child(div().text_sm().text_color(muted).child(view_kind_label_for(&kind)));

    let toolbar = |create: String| {
        h_flex()
            .gap_2()
            .items_center()
            .when(action("search", true), |row| {
                row.child(div().px_3().py_1().rounded_md().border_1().border_color(cx.theme().border).text_sm().text_color(muted).child("Search records…"))
            })
            .when(action("filter", true), |row| row.child(Button::new("preview-filter").outline().label("Filter").disabled(true)))
            .when(action("sort", true), |row| row.child(Button::new("preview-sort").outline().label("Sort").disabled(true)))
            .child(div().flex_1())
            .child(Button::new("preview-create").primary().label(create).disabled(true))
    };

    let body = match kind.as_str() {
        "grid" => {
            let table_rows: Vec<Row> = match rows(editor, &visible) {
                Some(live) => live,
                None => sample_rows(&visible),
            };
            let mut table = v_flex().w_full().gap_0().child(
                h_flex()
                    .w_full()
                    .py_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .text_sm()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child(div().w_20().child("ID"))
                    .children(columns.iter().map(|label| div().flex_1().min_w_0().child(label.clone())))
                    .child(div().w_20().child("Actions")),
            );
            if let Some(message) = editor.preview.error() {
                table = table.child(div().py_4().text_sm().text_color(cx.theme().danger).child(format!("Could not load preview data: {message}")));
            } else if visible.is_empty() {
                table = table.child(div().py_4().text_sm().text_color(muted).child("Visible fields will appear here."));
            } else if table_rows.is_empty() && editor.preview.value().is_some() {
                table = table.child(div().py_4().text_sm().text_color(muted).child("No entries match this view."));
            } else {
                for (record_id, values) in table_rows {
                    table = table.child(
                        h_flex()
                            .w_full()
                            .py_2()
                            .border_b_1()
                            .border_color(cx.theme().border)
                            .text_sm()
                            .child(div().w_20().child(record_id))
                            .children(values.into_iter().map(|value| div().flex_1().min_w_0().child(value)))
                            .child(div().w_20().child(Button::new("preview-edit").ghost().label("Edit").disabled(true))),
                    );
                }
            }
            let status = match editor.preview.value() {
                Some(records) if records.is_empty() => String::new(),
                Some(records) => format!("Showing {} content entries", records.len()),
                None => "Sample rows · preview data is loading or unavailable".to_owned(),
            };
            v_flex()
                .gap_3()
                .child(toolbar(create_label))
                .child(table)
                .when(!status.is_empty(), |column| column.child(div().text_xs().text_color(muted).child(status)))
                .into_any_element()
        }
        "form" => {
            let mut form = v_flex().gap_3().child(div().font_weight(gpui_kit::FontWeight::SEMIBOLD).child("Create entry"));
            for field in &visible {
                let required = field_required(doc, field);
                let label = field_label(doc, field);
                form = form.child(
                    v_flex()
                        .gap_1()
                        .child(
                            h_flex()
                                .gap_1()
                                .text_sm()
                                .child(label.clone())
                                .when(required, |row| row.child(div().text_color(cx.theme().danger).child("*"))),
                        )
                        .child(div().px_3().py_2().rounded_md().border_1().border_color(cx.theme().border).text_sm().text_color(muted).child(format!("Enter {label}…"))),
                );
            }
            form.child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(Button::new("preview-cancel").outline().label("Cancel").disabled(true))
                    .child(Button::new("preview-submit").primary().label("Create entry").disabled(true)),
            )
            .into_any_element()
        }
        "kanban" => h_flex()
            .gap_3()
            .items_start()
            .children(["Draft", "In review", "Published"].into_iter().map(|status| {
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .p_3()
                    .rounded_md()
                    .bg(cx.theme().muted)
                    .child(div().font_weight(gpui_kit::FontWeight::SEMIBOLD).child(status))
                    .children((1..=2).map(|index| {
                        v_flex()
                            .gap_1()
                            .p_3()
                            .rounded_md()
                            .bg(cx.theme().background)
                            .border_1()
                            .border_color(cx.theme().border)
                            .child(div().font_weight(gpui_kit::FontWeight::SEMIBOLD).child(format!("Sample record {index}")))
                            .child(div().text_xs().text_color(muted).child(format!("Content entry · #{index}")))
                    }))
            }))
            .into_any_element(),
        "gallery" => {
            let theme = doc.pointer("/options/gallery/theme").and_then(Value::as_str).unwrap_or("card").to_owned();
            let cards_per_row = match doc.pointer("/options/gallery/cardsPerRow").and_then(Value::as_str) {
                Some(count) => count.parse::<u16>().unwrap_or(3),
                None => 3,
            };
            let mut grid = div().w_full().grid().grid_cols(cards_per_row).gap_3();
            for index in 1..=4 {
                let mut card = v_flex()
                    .gap_2()
                    .p_3()
                    .rounded_md()
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(if theme == "poster" { cx.theme().muted } else { cx.theme().background })
                    .child(div().h_24().rounded_md().bg(cx.theme().muted))
                    .child(div().font_weight(gpui_kit::FontWeight::SEMIBOLD).child(format!("Sample entry {index}")));
                for label in columns.iter().take(2) {
                    card = card.child(div().text_xs().text_color(muted).child(format!("{label}: Example value")));
                }
                grid = grid.child(card);
            }
            v_flex()
                .gap_3()
                .child(toolbar(create_label))
                .child(grid)
                .into_any_element()
        }
        _ => {
            let days = (1..=35).map(|day| if day <= 30 { day.to_string() } else { String::new() });
            let mut grid = div().w_full().grid().grid_cols(7).gap_1();
            for day in days {
                grid = grid.child(div().h_16().p_1().rounded_sm().border_1().border_color(cx.theme().border).text_xs().child(day));
            }
            v_flex()
                .gap_2()
                .child(div().font_weight(gpui_kit::FontWeight::SEMIBOLD).child("November 2026"))
                .child(grid)
                .into_any_element()
        }
    };

    v_flex().w_full().gap_4().child(header).child(body).into_any_element()
}

fn view_kind_label_for(kind: &str) -> &'static str {
    pd::view_kind_label(kind)
}

/// The data view's visible fields, for tests of the canvas wiring.
#[cfg(test)]
fn visible_columns(doc: &Value, fields: &[Value]) -> Vec<String> {
    pd::visible_fields(doc, fields).iter().map(|field| field_label(doc, field)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_fields_are_not_columns() {
        let fields = vec![serde_json::json!({"name": "title"}), serde_json::json!({"name": "body"})];
        let doc = serde_json::json!({"fields": {"body": {"visible": false}}});
        assert_eq!(visible_columns(&doc, &fields), vec!["title".to_owned()]);
    }

    #[test]
    fn sample_rows_have_one_value_per_column() {
        let visible = vec![serde_json::json!({"name": "price"}), serde_json::json!({"name": "status"})];
        let rows = sample_rows(&visible);
        assert_eq!(rows.len(), SAMPLE_ROWS);
        assert!(rows.iter().all(|(_, values)| values.len() == 2));
    }
}
