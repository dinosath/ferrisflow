//! The rows of a table as a file, in JSON or CSV, and back.

use crate::{TableImport, TableRecords};
use serde_json::{Map, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// An array of objects keyed by column.
    Json,
    /// A line of column names, then one line per row.
    Csv,
}

impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Json => "json",
            Self::Csv => "csv",
        }
    }
}

/// The records as a file that [`parse`] reads back.
pub fn write(records: &TableRecords, format: Format) -> String {
    match format {
        Format::Json => serde_json::to_string_pretty(&records.rows).unwrap_or_default(),
        Format::Csv => {
            let mut text = csv_line(records.columns.iter().map(|column| csv_text(column)));
            for row in &records.rows {
                text += &csv_line(records.columns.iter().map(|column| csv_cell(&row[column.as_str()])));
            }
            text
        }
    }
}

fn csv_line(cells: impl Iterator<Item = String>) -> String {
    cells.collect::<Vec<_>>().join(",") + "\r\n"
}

/// An empty cell stands for no value, so an empty text is written as `""`.
fn csv_cell(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => csv_text(text),
        other => csv_text(&other.to_string()),
    }
}

fn csv_text(text: &str) -> String {
    let plain = !text.is_empty() && text.trim() == text && !text.contains(['"', ',', '\n', '\r']);
    if plain { text.to_owned() } else { format!("\"{}\"", text.replace('"', "\"\"")) }
}

/// The rows in a JSON or CSV file. Errors say what is wrong with the file.
pub fn parse(raw: &str) -> Result<Vec<Value>, String> {
    let raw = raw.trim_start_matches('\u{feff}');
    let rows = match raw.trim_start().chars().next() {
        None => return Err("Choose a file or paste its rows first.".to_owned()),
        Some('[' | '{') => json_rows(raw)?,
        Some(_) => csv_rows(raw)?,
    };
    if rows.is_empty() { Err("There are no rows in this file.".to_owned()) } else { Ok(rows) }
}

fn json_rows(raw: &str) -> Result<Vec<Value>, String> {
    let value: Value = serde_json::from_str(raw).map_err(|error| format!("This isn’t valid JSON: {error}"))?;
    if value.get("contentTypes").is_some() {
        return Err("This file holds content types. Import it from the Content types page.".to_owned());
    }
    let Value::Array(rows) = value else {
        return Err("The JSON must be a list of rows, such as [{\"title\": \"First\"}].".to_owned());
    };
    match rows.iter().position(|row| !row.is_object()) {
        Some(index) => Err(format!("Row {} must be an object keyed by column.", index + 1)),
        None => Ok(rows),
    }
}

fn csv_rows(raw: &str) -> Result<Vec<Value>, String> {
    let mut lines = csv_cells(raw)?.into_iter();
    let names: Vec<String> =
        lines.next().unwrap_or_default().into_iter().map(|name| name.unwrap_or_default().trim().to_owned()).collect();
    if names.iter().any(String::is_empty) {
        return Err("Every column in the first line needs a name.".to_owned());
    }
    if let Some(twice) = names.iter().enumerate().find(|(index, name)| names[..*index].contains(name)) {
        return Err(format!("The first line names the column “{}” twice.", twice.1));
    }
    lines
        // A blank line is no row, unless the only column has no value there.
        .filter(|cells| names.len() == 1 || cells.len() > 1 || cells.iter().any(Option::is_some))
        .enumerate()
        .map(|(index, cells)| {
            if cells.len() != names.len() {
                return Err(format!(
                    "Row {} has {} values, but the first line names {} columns.",
                    index + 1,
                    cells.len(),
                    names.len()
                ));
            }
            let row: Map<String, Value> =
                names.iter().cloned().zip(cells.into_iter().map(|cell| cell.map_or(Value::Null, Value::String))).collect();
            Ok(Value::Object(row))
        })
        .collect()
}

/// The cells of each line. A cell with nothing in it is `None`, and `""` is an empty text.
fn csv_cells(raw: &str) -> Result<Vec<Vec<Option<String>>>, String> {
    let mut lines = Vec::new();
    let mut line = Vec::new();
    let mut cell: Option<String> = None;
    let mut chars = raw.chars().peekable();
    while let Some(next) = chars.next() {
        match next {
            '"' if cell.is_none() => {
                let mut text = String::new();
                loop {
                    match chars.next() {
                        Some('"') if chars.peek() == Some(&'"') => {
                            chars.next();
                            text.push('"');
                        }
                        Some('"') => break,
                        Some(other) => text.push(other),
                        None => return Err("A quoted value in this CSV never ends.".to_owned()),
                    }
                }
                cell = Some(text);
            }
            ',' => line.push(cell.take()),
            '\r' if chars.peek() == Some(&'\n') => {}
            '\n' => {
                line.push(cell.take());
                lines.push(std::mem::take(&mut line));
            }
            other => cell.get_or_insert_default().push(other),
        }
    }
    if cell.is_some() || !line.is_empty() {
        line.push(cell);
        lines.push(line);
    }
    Ok(lines)
}

/// "1 entry", "3 entries".
pub fn counted(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

/// What an import did, as a sentence.
pub fn summary(done: &TableImport) -> String {
    let mut parts = Vec::new();
    if done.added > 0 {
        parts.push(format!("Added {}.", counted(done.added, "row", "rows")));
    }
    if done.replaced > 0 {
        parts.push(format!("Replaced {}.", counted(done.replaced, "row", "rows")));
    }
    if done.skipped > 0 {
        parts.push(format!("Skipped {} already here.", counted(done.skipped, "row", "rows")));
    }
    if parts.is_empty() { "No rows to import.".to_owned() } else { parts.join(" ") }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn records() -> TableRecords {
        TableRecords {
            columns: vec!["id".into(), "title".into(), "note".into()],
            rows: vec![
                json!({ "id": 1, "title": "Dune, \"part\" one", "note": "two\r\nlines" }),
                json!({ "id": 2, "title": "", "note": null }),
                json!({ "id": 3, "title": " padded ", "note": "ελληνικά" }),
            ],
            key: None,
        }
    }

    #[test]
    fn json_reads_back_as_it_was_written() {
        assert_eq!(parse(&write(&records(), Format::Json)).unwrap(), records().rows);
    }

    #[test]
    fn csv_keeps_quotes_lines_and_the_difference_between_empty_and_missing() {
        let text = write(&records(), Format::Csv);
        assert!(text.starts_with("id,title,note\r\n1,\"Dune, \"\"part\"\" one\""), "{text}");
        let mut expected = records().rows;
        // CSV has only text; the database reads it as the type of the column.
        for row in &mut expected {
            row["id"] = Value::String(row["id"].to_string());
        }
        assert_eq!(parse(&text).unwrap(), expected);
    }

    #[test]
    fn csv_from_a_spreadsheet_is_read() {
        let rows = parse("\u{feff}title,pages\nDune,412\n\nEmma,").unwrap();
        assert_eq!(rows, [json!({ "title": "Dune", "pages": "412" }), json!({ "title": "Emma", "pages": null })]);
        assert_eq!(parse("title\n\nDune\n").unwrap(), [json!({ "title": null }), json!({ "title": "Dune" })]);
    }

    #[test]
    fn a_file_that_cannot_be_read_says_why() {
        for (raw, reason) in [
            ("  ", "Choose a file"),
            ("[]", "no rows"),
            ("title,pages\n", "no rows"),
            ("[1]", "Row 1 must be an object"),
            ("{\"title\": \"x\"}", "list of rows"),
            ("{\"contentTypes\": []}", "Content types page"),
            ("[{]", "valid JSON"),
            ("title,\nx,y", "needs a name"),
            ("title,title\nx,y", "twice"),
            ("title,pages\nx", "Row 1 has 1 values"),
            ("title\n\"x", "never ends"),
        ] {
            let error = parse(raw).unwrap_err();
            assert!(error.contains(reason), "{raw:?}: {error}");
        }
    }

    #[test]
    fn a_summary_counts_what_happened() {
        assert_eq!(summary(&TableImport { added: 1, replaced: 0, skipped: 2 }), "Added 1 row. Skipped 2 rows already here.");
        assert_eq!(summary(&TableImport { added: 0, replaced: 3, skipped: 0 }), "Replaced 3 rows.");
        assert_eq!(summary(&TableImport::default()), "No rows to import.");
    }
}
