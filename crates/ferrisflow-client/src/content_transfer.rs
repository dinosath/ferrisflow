//! Content types and their entries in one file, to move them between Ferrisflow installations.
//!
//! The file holds `contentTypes`, each with its `uid`, `display_name` and `schema`, and `entries`,
//! which lists the rows of each type under its `uid`.

use crate::{Backend, TableImport, table_file, tables};
use serde_json::{Map, Value, json};

const REGISTRY: &str = "/api/content-type-registry";

/// A file that was read and can be imported.
#[derive(Clone, Debug, PartialEq)]
pub struct ContentFile {
    types: Vec<Value>,
    entries: Vec<(String, Vec<Value>)>,
}

/// What an import did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ContentImport {
    pub types_added: usize,
    /// Types that were already here, and were left as they are.
    pub types_kept: usize,
    pub entries: TableImport,
}

impl ContentImport {
    /// What happened, as a sentence.
    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        if self.types_added > 0 {
            parts.push(format!("Added {}.", table_file::counted(self.types_added, "content type", "content types")));
        }
        if self.types_kept > 0 {
            parts.push(format!("Kept {} already here.", table_file::counted(self.types_kept, "content type", "content types")));
        }
        if self.entries != TableImport::default() {
            parts.push(table_file::summary(&self.entries));
        }
        parts.join(" ")
    }
}

fn uid(content_type: &Value) -> &str {
    content_type["uid"].as_str().unwrap_or_default()
}

fn name(content_type: &Value) -> &str {
    content_type["display_name"].as_str().unwrap_or_else(|| uid(content_type))
}

/// Read a content file. Errors say what is wrong with it.
pub fn parse(raw: &str) -> Result<ContentFile, String> {
    let raw = raw.trim_start_matches('\u{feff}').trim();
    if raw.is_empty() {
        return Err("Choose a file or paste its contents first.".to_owned());
    }
    let value: Value = serde_json::from_str(raw).map_err(|error| format!("This isn’t valid JSON: {error}"))?;
    if value.get("manifest").is_some() || value.get("plugin").is_some() {
        return Err("This is a plugin package. Import it from the Plugins page.".to_owned());
    }
    let types = value["contentTypes"]
        .as_array()
        .filter(|types| !types.is_empty())
        .ok_or("There are no content types in this file. To import only entries, open their content type.")?;
    let mut read: Vec<Value> = Vec::new();
    for (index, content_type) in types.iter().enumerate() {
        if uid(content_type).is_empty() || !content_type["schema"]["fields"].is_array() {
            return Err(format!("Content type {} needs a uid and a schema with fields.", index + 1));
        }
        if !tables::is_transferable(uid(content_type)) {
            return Err(format!("“{}” is a name Ferrisflow uses itself.", uid(content_type)));
        }
        if read.iter().any(|earlier| uid(earlier) == uid(content_type)) {
            return Err(format!("The content type “{}” is in this file twice.", uid(content_type)));
        }
        read.push(json!({
            "uid": uid(content_type), "display_name": name(content_type), "schema": content_type["schema"],
        }));
    }
    let mut entries = Vec::new();
    for (table, rows) in value["entries"].as_object().into_iter().flatten() {
        if !read.iter().any(|content_type| uid(content_type) == table) {
            return Err(format!("There are entries for “{table}”, but the file doesn’t define that content type."));
        }
        let rows = rows
            .as_array()
            .filter(|rows| rows.iter().all(Value::is_object))
            .ok_or_else(|| format!("The entries of “{table}” must be a list of objects."))?;
        entries.push((table.clone(), rows.clone()));
    }
    Ok(ContentFile { types: read, entries })
}

/// What a workflow behind a REST route answered, or why it failed.
fn output(response: Value) -> Result<Value, String> {
    if response["success"] == false {
        return Err(response["error"].as_str().unwrap_or("The workflow behind it failed.").to_owned());
    }
    Ok(response["output"].clone())
}

async fn registered(backend: &dyn Backend) -> Result<Vec<Value>, String> {
    let response = backend.api_get(REGISTRY).await.map_err(|error| error.message().to_owned())?;
    Ok(output(response)?.as_array().cloned().unwrap_or_default())
}

/// Every content type as a file, with its entries when `with_entries` is set.
pub async fn export(backend: &dyn Backend, with_entries: bool) -> Result<String, String> {
    let mut types = Vec::new();
    let mut entries = Map::new();
    for content_type in registered(backend).await? {
        let table = uid(&content_type).to_owned();
        if with_entries {
            let records = backend
                .all_table_records(&table)
                .await
                .map_err(|error| format!("Couldn’t read the entries of “{}”. {}", name(&content_type), error.message()))?;
            entries.insert(table, Value::Array(records.rows));
        }
        types.push(json!({
            "uid": uid(&content_type), "display_name": name(&content_type), "schema": content_type["schema"],
        }));
    }
    if types.is_empty() {
        return Err("There are no content types to export yet.".to_owned());
    }
    let mut file = json!({ "contentTypes": types });
    if with_entries {
        file["entries"] = Value::Object(entries);
    }
    serde_json::to_string_pretty(&file).map_err(|error| error.to_string())
}

/// The name and type of each field, which is what the entries depend on.
fn shape(content_type: &Value) -> Vec<(&str, &str)> {
    let fields = content_type["schema"]["fields"].as_array().into_iter().flatten();
    let mut shape: Vec<_> = fields
        .map(|field| (field["name"].as_str().unwrap_or_default(), field["type"].as_str().unwrap_or_default()))
        .collect();
    shape.sort_unstable();
    shape
}

/// Create the content types that are not here yet, then write the entries. A type that is here
/// with other fields stops the import before it changes anything.
pub async fn import(backend: &dyn Backend, file: &ContentFile, replace: bool) -> Result<ContentImport, String> {
    let stored = registered(backend).await?;
    let mut missing = Vec::new();
    for content_type in &file.types {
        match stored.iter().find(|stored| uid(stored) == uid(content_type)) {
            None => missing.push(content_type),
            Some(stored) if shape(stored) != shape(content_type) => {
                return Err(format!(
                    "Nothing was imported. The content type “{}” is already here with different fields.",
                    name(stored)
                ));
            }
            Some(_) => {}
        }
    }
    let mut done = ContentImport { types_kept: file.types.len() - missing.len(), ..Default::default() };
    // What was written before a failure stays, so say so: importing the file again carries on.
    let stopped = |done: &ContentImport, what: String| {
        let progress = ContentImport { types_kept: 0, ..*done }.summary();
        if progress.is_empty() { what } else { format!("{what} Before that: {progress}") }
    };
    for content_type in missing {
        let answer = backend.api_call("POST", REGISTRY, Some(content_type)).await;
        if let Err(reason) = answer.map_err(|error| error.message().to_owned()).and_then(output) {
            let reason = crate::plain_message(&reason);
            return Err(stopped(&done, format!("Couldn’t create the content type “{}”. {reason}", name(content_type))));
        }
        done.types_added += 1;
    }
    for (table, rows) in file.entries.iter().filter(|(_, rows)| !rows.is_empty()) {
        match backend.import_table_records(table, rows, replace).await {
            Ok(written) => {
                done.entries.added += written.added;
                done.entries.replaced += written.replaced;
                done.entries.skipped += written.skipped;
            }
            Err(error) => {
                return Err(stopped(&done, format!("Couldn’t import the entries of “{table}”. {}", error.message())));
            }
        }
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_cannot_be_imported_says_why() {
        let article = r#"{"uid":"article","schema":{"fields":[]}}"#;
        for (raw, reason) in [
            ("", "Choose a file"),
            ("title,pages", "valid JSON"),
            (r#"[{"title":"x"}]"#, "no content types"),
            (r#"{"manifest":{}}"#, "Plugins page"),
            (r#"{"contentTypes":[{"uid":"article"}]}"#, "schema with fields"),
            (r#"{"contentTypes":[{"uid":"users","schema":{"fields":[]}}]}"#, "uses itself"),
            (&format!(r#"{{"contentTypes":[{article},{article}]}}"#), "twice"),
            (&format!(r#"{{"contentTypes":[{article}],"entries":{{"users":[]}}}}"#), "doesn’t define"),
            (&format!(r#"{{"contentTypes":[{article}],"entries":{{"article":[1]}}}}"#), "list of objects"),
        ] {
            let error = parse(raw).unwrap_err();
            assert!(error.contains(reason), "{raw}: {error}");
        }
    }
}
