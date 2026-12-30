//! Reading pages made before the typed page format. A page in the old format is turned into a typed one
//! when it is opened, and stored in the new format when someone saves it.
//!
//! Old pages mapped workflow input with jq. The mappings the old editor wrote are understood; a page
//! with a hand-written one is left as it is, and the old viewer keeps showing it.

use crate::page_document as pd;
use gpui_kit_json::{PageDocument, SCHEMA_VERSION, Space};
use serde_json::{Map, Value, json};

/// Why an old page cannot be turned into a typed one.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum MigrationError {
    /// It shows a content type's entries, which the view editor handles.
    #[error("This is a data view of a content type.")]
    DataView,
    #[error("The workflow input of “{0}” uses a jq mapping.")]
    Mapping(String),
    #[error("{0}")]
    Invalid(String),
}

/// What the old format kept next to its components and the new one has its own place for.
const REPLACED: [&str; 5] = ["modelVersion", "components", "layout", "workflows", "query"];

/// Whether a stored document is a page of its own, not a view of a content type's entries.
pub fn is_standalone(doc: &Value) -> bool {
    doc.get("source").and_then(Value::as_str) == Some(pd::PAGE_TYPE)
}

/// Reads a stored page in either format.
pub fn read_page(doc: Value) -> Result<PageDocument, MigrationError> {
    let doc = if doc.get("schemaVersion").is_some() { doc } else { migrate(doc)? };
    PageDocument::from_json(doc).map_err(|error| MigrationError::Invalid(error.to_string()))
}

/// Turns a page in the old format into the JSON of a typed one.
pub fn migrate(doc: Value) -> Result<Value, MigrationError> {
    if !is_standalone(&doc) {
        return Err(MigrationError::DataView);
    }
    let doc = pd::normalize(doc);
    pd::validate(&doc).map_err(MigrationError::Invalid)?;
    let mut data = Vec::new();
    let mut children = Vec::new();
    for id in pd::canvas_order(&doc).iter().filter(|id| *id != pd::CONTENT_ID) {
        children.push(component(&doc, id, &mut data)?);
    }
    let mut page: Map<String, Value> = doc.as_object().cloned().unwrap_or_default();
    page.retain(|key, _| !REPLACED.contains(&key.as_str()));
    page.insert("schemaVersion".into(), SCHEMA_VERSION.into());
    page.insert("data".into(), Value::Array(data));
    page.insert(
        "root".into(),
        json!({ "id": "root", "component": "v_flex", "style": { "gap": 6 }, "children": children }),
    );
    Ok(Value::Object(page))
}

/// The old format's texts had no expressions, so braces in them must stay text.
fn literal(text: &str) -> String {
    text.replace("{{", "{\u{200b}{")
}

/// The input of a slot when it is one the old editor wrote: the event itself, or fixed JSON.
fn slot_input(slot: &Value, id: &str, event: Value) -> Result<Value, MigrationError> {
    fn has_jq(value: &Value) -> bool {
        match value {
            Value::String(text) => text.trim_start().starts_with("${"),
            Value::Object(map) => map.values().any(has_jq),
            Value::Array(items) => items.iter().any(has_jq),
            _ => false,
        }
    }
    let compact = |value: Option<&Value>| value.and_then(Value::as_str).map(|text| text.replace(' ', ""));
    let output = slot.pointer("/output/as");
    if output.is_some() && compact(output).as_deref() != Some("${.}") {
        return Err(MigrationError::Mapping(id.to_owned()));
    }
    match slot.pointer("/input/from") {
        None => Ok(event),
        from if compact(from).as_deref() == Some("${$event}") => Ok(event),
        Some(from) if !has_jq(from) => Ok(from.clone()),
        Some(_) => Err(MigrationError::Mapping(id.to_owned())),
    }
}

fn component(doc: &Value, id: &str, data: &mut Vec<Value>) -> Result<Value, MigrationError> {
    let kind = pd::component_kind_of(doc, id).unwrap_or_default();
    let property = |name: &str| pd::component_property(doc, id, name);
    let text = |name: &str| literal(property(name).as_str().unwrap_or_default());
    Ok(match kind.as_str() {
        "heading" => json!({ "id": id, "component": "heading", "props": { "text": text("text") } }),
        "text" => json!({ "id": id, "component": "text", "props": { "text": text("text") } }),
        "html" => json!({ "id": id, "component": "TextView", "props": { "text": text("html"), "format": "html" } }),
        "image" => json!({ "id": id, "component": "image", "props": {
            "src": text("src"), "alt": text("alt"), "caption": text("caption"), "fit": property("fit"),
        } }),
        "divider" => json!({ "id": id, "component": "divider" }),
        "spacer" => {
            let height = property("height").as_f64().unwrap_or(24.) as f32 / 16.;
            let step = Space::STEPS
                .iter()
                .filter_map(|step| Space::new(*step))
                .min_by(|a, b| (a.rems() - height).abs().total_cmp(&(b.rems() - height).abs()));
            json!({ "id": id, "component": "spacer", "props": { "size": step } })
        }
        "button" => button(doc, id)?,
        "list" => list(doc, id, data)?,
        other => return Err(MigrationError::Invalid(format!("There is no component “{other}”."))),
    })
}

fn button(doc: &Value, id: &str) -> Result<Value, MigrationError> {
    let property = |name: &str| pd::component_property(doc, id, name);
    let text = |name: &str| property(name).as_str().unwrap_or_default().to_owned();
    let look = if text("variant") == "quiet" { "outline" } else { "primary" };
    let mut props = json!({ "label": literal(&text("label")), "look": look });
    match text("action").as_str() {
        "link" if !text("href").is_empty() => {
            props["onClick"] = json!({ "type": "navigate", "to": literal(&text("href")) });
        }
        "workflow" => {
            let slot = &doc["workflows"]["pageAction"];
            let event = serde_json::from_str(&text("eventJson")).unwrap_or_else(|_| json!({}));
            props["onClick"] = json!({
                "type": "workflow", "workflow": slot["workflow"], "input": slot_input(slot, id, event)?,
                "then": [{ "type": "showOutput" }],
            });
        }
        _ => props["disabled"] = json!(true),
    }
    Ok(json!({ "id": id, "component": "Button", "props": props }))
}

fn list(doc: &Value, id: &str, data: &mut Vec<Value>) -> Result<Value, MigrationError> {
    let property = |name: &str| pd::component_property(doc, id, name);
    let label = property("itemLabel").as_str().filter(|label| !label.is_empty()).unwrap_or("name").to_owned();
    if property("sourceMode") == "workflow" {
        let slot = &doc["workflows"][format!("component-{id}")];
        let event = json!({ "uid": pd::PAGE_TYPE, "filters": {}, "sort": [], "page": { "size": 50 } });
        // The default path also found rows elsewhere, which the new format does without a path.
        let path = property("itemsPath").as_str().unwrap_or("items").trim_start_matches(['$', '.', '/']).replace('/', ".");
        let select = if path == "items" { String::new() } else { path };
        data.push(json!({
            "id": id, "type": "workflow", "workflow": slot["workflow"], "input": slot_input(slot, id, event)?,
            "select": select,
        }));
    } else {
        let items = pd::static_items(property("itemsJson").as_str().unwrap_or("[]")).map_err(MigrationError::Invalid)?;
        // Items could be texts or objects. Rows are objects, so a text becomes the label of one.
        let items: Vec<Value> = items
            .into_iter()
            .map(|item| if item.is_object() { item } else { json!({ (label.as_str()): pd::list_item_text(&item, &label) }) })
            .collect();
        data.push(json!({ "id": id, "type": "static", "value": items }));
    }
    let title = literal(property("title").as_str().unwrap_or_default());
    Ok(json!({ "id": format!("{id}-section"), "component": "v_flex", "style": { "gap": 2 }, "children": [
        { "id": format!("{id}-title"), "component": "text", "style": { "weight": "semibold" }, "props": { "text": title } },
        { "id": id, "component": "List", "props": {
            "rows": format!("{{{{ data.{id} }}}}"), "title": format!("{{{{ item.{label} }}}}"),
            "searchable": property("showSearch"),
        } },
    ] }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit_json::{ActionRef, NodeKind, SourceKind};

    fn old_page() -> Value {
        json!({
            "modelVersion": 1, "id": "core.page.pages.home", "source": "core.page", "type": "grid", "extends": null,
            "name": "Home", "visibility": "public", "options": { "showContent": false },
            "layout": { "order": ["go", "title", "todo"] },
            "components": [
                { "id": "title", "component": "ferrisflow/heading", "inputs": { "text": "Use {{ braces }}" } },
                { "id": "todo", "component": "ferrisflow/list", "inputs": { "itemsJson": "[\"One\", {\"name\": \"Two\"}]", "showSearch": true } },
                { "id": "feed", "component": "ferrisflow/list", "inputs": { "sourceMode": "workflow", "itemsPath": "result.items", "itemLabel": "headline" } },
                { "id": "gap", "component": "ferrisflow/spacer", "inputs": { "height": 30 } },
                { "id": "body", "component": "ferrisflow/html" },
                { "id": "go", "component": "ferrisflow/button", "inputs": { "label": "Go", "variant": "quiet", "action": "workflow", "eventJson": "{\"a\": 1}" } },
                { "id": "docs", "type": "button", "props": { "href": "https://example.com" } },
            ],
            "workflows": {
                "pageAction": { "workflow": { "namespace": "demo", "name": "go", "version": "^1.0" }, "input": { "from": "${ $event }" }, "output": { "as": "${ . }" } },
                "component-feed": { "workflow": { "namespace": "demo", "name": "feed", "version": "^1.0" }, "input": { "from": { "page": 2 } }, "output": { "as": "${ . }" } },
            },
        })
    }

    fn kind<'a>(page: &'a PageDocument, id: &str) -> &'a NodeKind {
        &page.node(&id.into()).unwrap_or_else(|| panic!("no node {id}")).kind
    }

    #[test]
    fn an_old_page_keeps_its_content_order_and_envelope() {
        let page = read_page(old_page()).unwrap();
        let order: Vec<&str> = page.root.children.iter().map(|node| node.id.as_str()).collect();
        assert_eq!(order, ["go", "title", "todo-section", "feed-section", "gap", "body", "docs"]);
        assert_eq!((&*page.id, &*page.name), ("core.page.pages.home", "Home"));
        let stored = page.to_json();
        assert_eq!(stored["visibility"], "public");
        assert_eq!(stored["source"], "core.page");
        assert_eq!(stored["options"]["showContent"], false);
        assert!(stored.get("components").is_none() && stored.get("workflows").is_none());
        assert_eq!(read_page(stored.clone()).unwrap().to_json(), stored, "a migrated page is not migrated again");
    }

    #[test]
    fn old_buttons_and_lists_run_the_same_workflows() {
        let page = read_page(old_page()).unwrap();
        let NodeKind::Button(go) = kind(&page, "go") else { panic!() };
        let (workflow, input) = go.on_click.as_ref().unwrap().workflow_call(&Default::default()).unwrap();
        assert_eq!((&*workflow.namespace, &*workflow.name, input), ("demo", "go", json!({ "a": 1 })));
        let NodeKind::Button(docs) = kind(&page, "docs") else { panic!() };
        assert!(matches!(docs.on_click, Some(ActionRef::Navigate { .. })));
        let feed = page.source("feed").unwrap();
        assert_eq!(&*feed.select, "result.items");
        assert!(matches!(&feed.kind, SourceKind::Workflow { input, .. } if input.to_json() == json!({ "page": 2 })));
        let todo = page.source("todo").unwrap();
        assert!(matches!(&todo.kind, SourceKind::Static { value } if *value == json!([{ "name": "One" }, { "name": "Two" }])));
        assert!(matches!(kind(&page, "todo"), NodeKind::List(list) if list.searchable));
    }

    #[test]
    fn braces_in_old_text_stay_text() {
        let page = read_page(old_page()).unwrap();
        assert!(matches!(kind(&page, "title"), NodeKind::Heading(props) if !props.text.is_bound()));
    }

    #[test]
    fn a_page_that_cannot_be_converted_says_why() {
        let mut jq = old_page();
        jq["workflows"]["pageAction"]["input"]["from"] = json!({ "id": "${ $event.id }" });
        assert_eq!(migrate(jq), Err(MigrationError::Mapping("go".into())));
        let mut view = old_page();
        view["source"] = json!("article");
        assert_eq!(migrate(view), Err(MigrationError::DataView));
        assert!(matches!(read_page(json!({ "schemaVersion": 9 })), Err(MigrationError::Invalid(_))));
    }

    #[test]
    fn a_blank_old_page_becomes_a_blank_page() {
        assert!(read_page(pd::blank_page()).unwrap().root.children.is_empty());
    }
}
