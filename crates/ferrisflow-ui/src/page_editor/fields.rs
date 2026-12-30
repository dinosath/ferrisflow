//! The inspector's controls: which ones a selected element shows, what each one reads from the
//! document, and the document it writes back. Nothing here needs a window, so it is tested
//! on its own.
//!
//! Keys name a property of the selected element. The same key can mean different properties
//! for different elements; `selected` decides which.

use ferrisflow_client::page_document::{
    self as pd, WorkflowChoice, blank_page, component_kind_of, component_property, default_view, field_name,
    set_associated_workflow, set_component_property, set_component_workflow,
    set_component_workflow_input, set_page_action_workflow, set_sparse_setting, slot_workflow_key,
};
use serde_json::{Value, json};

/// The page settings, shown when nothing is selected.
pub const PAGE: &str = "page";
/// The built-in content element of a data view.
pub const CONTENT: &str = "content";

/// How a control takes its value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// One line of text.
    Line,
    /// Several lines of text, such as JSON or HTML.
    Area,
    /// One of a fixed or data-driven list of options.
    Choice,
}

/// One control in the inspector.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Control {
    pub key: String,
    pub kind: Kind,
    pub label: &'static str,
}

fn control(key: impl Into<String>, kind: Kind, label: &'static str) -> Control {
    Control { key: key.into(), kind, label }
}

/// The controls for the selected element. Switches and buttons are drawn by the inspector
/// itself, because they carry no text.
pub fn controls(doc: &Value, selected: &str) -> Vec<Control> {
    if selected == PAGE {
        return page_controls(doc);
    }
    if selected == CONTENT {
        let mut controls = Vec::new();
        if doc.get("type").and_then(Value::as_str).unwrap_or("grid") == "grid" {
            controls.push(control("rows", Kind::Line, "Rows per page"));
        }
        return controls;
    }
    match component_kind_of(doc, selected).as_deref() {
        Some("list") => {
            let mut controls = vec![control("title", Kind::Line, "Title"), control("sourceMode", Kind::Choice, "Source")];
            if component_property(doc, selected, "sourceMode").as_str() == Some("workflow") {
                controls.push(control("workflow", Kind::Choice, "Workflow"));
                controls.push(control("itemsPath", Kind::Line, "Items in output"));
                controls.push(control("workflowInput", Kind::Area, "Workflow input mapping (JSON)"));
            } else {
                controls.push(control("itemsJson", Kind::Area, "Items (JSON array)"));
            }
            controls.push(control("itemLabel", Kind::Line, "Item label field"));
            controls
        }
        Some("html") => vec![control("html", Kind::Area, "HTML")],
        Some("image") => vec![
            control("src", Kind::Line, "Image URL"),
            control("alt", Kind::Line, "Alternative text"),
            control("caption", Kind::Line, "Caption"),
            control("fit", Kind::Choice, "Fit"),
        ],
        Some("heading" | "text") => vec![control("text", Kind::Area, "Text")],
        Some("button") => {
            let mut controls = vec![
                control("label", Kind::Line, "Label"),
                control("variant", Kind::Choice, "Style"),
                control("action", Kind::Choice, "Action"),
            ];
            match component_property(doc, selected, "action").as_str() {
                Some("link") => controls.push(control("href", Kind::Line, "Link URL")),
                Some("workflow") => controls.push(control("eventJson", Kind::Area, "Workflow input (JSON)")),
                _ => {}
            }
            controls
        }
        Some("spacer") => vec![control("height", Kind::Line, "Height")],
        _ => Vec::new(),
    }
}

fn page_controls(doc: &Value) -> Vec<Control> {
    let mut controls = vec![control("title", Kind::Line, "Title"), control("source", Kind::Choice, "Source")];
    if show_content(doc) {
        controls.push(control("workflow", Kind::Choice, "Workflow"));
        controls.push(control("filters", Kind::Area, "Filter conditions (JSON)"));
    }
    controls.push(control("visualization", Kind::Choice, "Visualization"));
    match visualization(doc).as_str() {
        "gallery" => {
            controls.push(control("galleryTheme", Kind::Choice, "Theme"));
            controls.push(control("galleryCover", Kind::Choice, "Cover field"));
            controls.push(control("galleryColumns", Kind::Choice, "Cards per row"));
        }
        _ => {}
    }
    controls.push(control("createLabel", Kind::Line, "Create button"));
    controls.push(control("pageAction", Kind::Choice, "Page action"));
    let filter_count = doc.get("userFilters").and_then(Value::as_array).map_or(0, Vec::len);
    for index in 0..filter_count {
        controls.push(control(format!("userFilter.{index}"), Kind::Choice, "Filter field"));
    }
    controls
}

/// Whether the view shows its content data. Standalone pages never do, unless they say so.
pub fn show_content(doc: &Value) -> bool {
    doc.pointer("/options/showContent").and_then(Value::as_bool).unwrap_or(true)
}

/// The visualization of a view: grid, gallery, kanban, calendar or form.
pub fn visualization(doc: &Value) -> String {
    doc.get("type").and_then(Value::as_str).unwrap_or("grid").to_owned()
}

/// The workflow slot a view's data comes from: forms submit, other views load.
pub fn view_slot(doc: &Value) -> &'static str {
    if visualization(doc) == "form" { "onSubmit" } else { "dataSource" }
}

/// The text a line or area control shows.
pub fn text_value(doc: &Value, selected: &str, key: &str) -> String {
    let text = if selected == PAGE {
        match key {
            "title" => doc.get("name").and_then(Value::as_str).map(str::to_owned),
            "createLabel" => doc
                .pointer("/options/buttons/createLabel")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .or(Some("Create".into())),
            "filters" => {
                let filters = doc.pointer("/query/filters").cloned().unwrap_or_else(|| json!({}));
                Some(serde_json::to_string_pretty(&filters).unwrap_or_else(|_| "{}".into()))
            }
            _ => None,
        }
    } else if selected == CONTENT {
        match key {
            "rows" => Some(doc.pointer("/query/pageSize").and_then(Value::as_u64).unwrap_or(20).to_string()),
            _ => None,
        }
    } else {
        match key {
            "workflowInput" => {
                let mapping = doc
                    .pointer(&format!("/workflows/component-{selected}/input/from"))
                    .cloned()
                    .unwrap_or_else(|| json!("${ $event }"));
                Some(serde_json::to_string_pretty(&mapping).unwrap_or_else(|_| "\"${ $event }\"".into()))
            }
            "eventJson" => Some(prop_text(doc, selected, "eventJson")),
            "itemsPath" | "itemsJson" | "itemLabel" | "title" | "html" | "text" | "src" | "alt" | "caption"
            | "label" | "href" => Some(prop_text(doc, selected, key)),
            "height" => Some(
                component_property(doc, selected, "height").as_u64().unwrap_or(24).to_string(),
            ),
            _ => None,
        }
    };
    text.unwrap_or_default()
}

fn prop_text(doc: &Value, selected: &str, property: &str) -> String {
    match component_property(doc, selected, property) {
        Value::String(text) => text,
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// Writes the text of a line or area control. Returns `None` when the text cannot be used,
/// such as a number that does not parse, so the document keeps its last good value.
pub fn write_text(doc: &Value, selected: &str, key: &str, text: &str, editing: bool) -> Option<Value> {
    if selected == PAGE {
        return match key {
            "title" => {
                let mut next = doc.clone();
                next["name"] = json!(text);
                if !editing {
                    let source = doc.get("source").and_then(Value::as_str).unwrap_or_default();
                    next["id"] = json!(format!("{source}.pages.{}", pd::page_slug(text)));
                }
                Some(next)
            }
            "createLabel" => Some(set_sparse_setting(
                doc.clone(),
                "/options/buttons/createLabel",
                json!(text),
                json!("Create"),
            )),
            "filters" => serde_json::from_str::<Value>(text)
                .ok()
                .map(|filters| set_sparse_setting(doc.clone(), "/query/filters", filters, json!({}))),
            _ => None,
        };
    }
    if selected == CONTENT {
        return match key {
            "rows" => Some(match text.trim().parse::<u64>() {
                Ok(size) => set_sparse_setting(doc.clone(), "/query/pageSize", json!(size.clamp(1, 200)), json!(20)),
                Err(_) => set_sparse_setting(doc.clone(), "/query/pageSize", json!(20), json!(20)),
            }),
            _ => None,
        };
    }
    match key {
        "workflowInput" => serde_json::from_str::<Value>(text)
            .ok()
            .map(|mapping| set_component_workflow_input(doc.clone(), selected, mapping)),
        "height" => text
            .trim()
            .parse::<u64>()
            .ok()
            .map(|height| set_component_property(doc.clone(), selected, "height", json!(height.clamp(8, 160)))),
        "itemsPath" | "itemsJson" | "itemLabel" | "title" | "html" | "text" | "src" | "alt" | "caption" | "label"
        | "href" | "eventJson" => Some(set_component_property(doc.clone(), selected, key_property(key), json!(text))),
        _ => None,
    }
}

/// The stored property a component control writes. Most match their key; the others are named
/// differently in the document.
fn key_property(key: &str) -> &str {
    match key {
        "workflowInput" => "input",
        other => other,
    }
}

/// The options a choice control offers, as `(value, title)` pairs.
pub fn choice_options(
    doc: &Value, selected: &str, key: &str, content_types: &[Value], workflows: &[WorkflowChoice],
) -> Vec<(String, String)> {
    let workflow_options = |empty: &str| {
        std::iter::once((String::new(), empty.to_owned()))
            .chain(workflows.iter().map(|choice| (choice.key.clone(), choice.label.clone())))
            .collect::<Vec<_>>()
    };
    let pairs = |items: &[(&str, &str)]| items.iter().map(|(v, t)| ((*v).to_owned(), (*t).to_owned())).collect();
    match (selected, key) {
        (PAGE, "source") => std::iter::once((pd::PAGE_TYPE.to_owned(), "Blank page".to_owned()))
            .chain(content_types.iter().map(|item| {
                let uid = item.get("uid").and_then(Value::as_str).unwrap_or_default();
                let label = item.get("display_name").and_then(Value::as_str).unwrap_or(uid);
                (uid.to_owned(), label.to_owned())
            }))
            .collect(),
        (PAGE, "workflow") => workflow_options("Select workflow"),
        (PAGE, "pageAction") => workflow_options("No workflow"),
        (PAGE, "visualization") => pairs(&[
            ("grid", "Grid"),
            ("gallery", "Gallery"),
            ("kanban", "Kanban"),
            ("calendar", "Calendar"),
            ("form", "Form"),
        ]),
        (PAGE, "galleryTheme") => pairs(&[("card", "Card"), ("poster", "Poster"), ("minimal", "Minimal"), ("simple", "Simple")]),
        (PAGE, "galleryColumns") => std::iter::once(("auto".to_owned(), "Auto".to_owned()))
            .chain((1..=6).map(|count| (count.to_string(), count.to_string())))
            .collect(),
        (PAGE, "galleryCover") => std::iter::once((String::new(), "None".to_owned()))
            .chain(content_type_field_pairs(doc, content_types))
            .collect(),
        (PAGE, key) if key.starts_with("userFilter.") => std::iter::once((String::new(), "Choose field".to_owned()))
            .chain(content_type_field_pairs(doc, content_types))
            .collect(),
        (_, "sourceMode") => pairs(&[("static", "Static items"), ("workflow", "Workflow output")]),
        (_, "workflow") => workflow_options("Select workflow"),
        (_, "fit") => pairs(&[("cover", "Cover"), ("contain", "Contain")]),
        (_, "variant") => pairs(&[("primary", "Primary"), ("quiet", "Quiet")]),
        (_, "action") => pairs(&[("none", "No action"), ("link", "Open URL"), ("workflow", "Run page workflow")]),
        _ => Vec::new(),
    }
}

/// The fields of the view's content type, as `(name, label)` pairs.
fn content_type_field_pairs(doc: &Value, content_types: &[Value]) -> Vec<(String, String)> {
    let source = doc.get("source").and_then(Value::as_str).unwrap_or_default();
    pd::content_type_fields(content_types, source)
        .iter()
        .map(|field| {
            let name = field_name(field).to_owned();
            let label = field.get("label").and_then(Value::as_str).unwrap_or(&name).to_owned();
            (name, label)
        })
        .collect()
}

/// The value a choice control shows as selected.
pub fn choice_value(doc: &Value, selected: &str, key: &str) -> String {
    if selected == PAGE {
        return match key {
            "source" => doc.get("source").and_then(Value::as_str).unwrap_or(pd::PAGE_TYPE).to_owned(),
            "workflow" => slot_workflow_key(doc, view_slot(doc)),
            "pageAction" => slot_workflow_key(doc, "pageAction"),
            "visualization" => visualization(doc),
            "galleryTheme" => doc.pointer("/options/gallery/theme").and_then(Value::as_str).unwrap_or("card").to_owned(),
            "galleryCover" => doc.pointer("/options/gallery/coverField").and_then(Value::as_str).unwrap_or_default().to_owned(),
            "galleryColumns" => doc
                .pointer("/options/gallery/cardsPerRow")
                .and_then(Value::as_str)
                .unwrap_or("auto")
                .to_owned(),
            other => match other.strip_prefix("userFilter.").and_then(|index| index.parse::<usize>().ok()) {
                Some(index) => doc
                    .pointer(&format!("/userFilters/{index}/field"))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                None => String::new(),
            },
        };
    }
    if selected == CONTENT {
        return String::new();
    }
    match key {
        "workflow" => slot_workflow_key(doc, &format!("component-{selected}")),
        other => match component_property(doc, selected, other) {
            Value::String(text) => text,
            _ => String::new(),
        },
    }
}

/// Writes the value of a choice control. `None` means the document already holds it.
pub fn write_choice(
    doc: &Value, selected: &str, key: &str, value: &str, content_types: &[Value], workflows: &[WorkflowChoice],
) -> Option<Value> {
    if selected == PAGE {
        return match key {
            "source" => Some(if value == pd::PAGE_TYPE {
                blank_page()
            } else {
                match content_types.iter().find(|item| item.get("uid").and_then(Value::as_str) == Some(value)) {
                    Some(content_type) => default_view(content_type),
                    None => return None,
                }
            }),
            "workflow" => Some(set_associated_workflow(doc.clone(), view_slot(doc), value, workflows)),
            "pageAction" => Some(set_page_action_workflow(doc.clone(), value, workflows)),
            "visualization" => Some({
                let mut next = doc.clone();
                next["type"] = json!(value);
                next
            }),
            "galleryTheme" => Some(set_sparse_setting(
                doc.clone(),
                "/options/gallery/theme",
                json!(value),
                json!("card"),
            )),
            "galleryCover" => Some(set_sparse_setting(
                doc.clone(),
                "/options/gallery/coverField",
                json!(value),
                json!(""),
            )),
            "galleryColumns" => Some(set_sparse_setting(
                doc.clone(),
                "/options/gallery/cardsPerRow",
                json!(value),
                json!("auto"),
            )),
            other => {
                let index = other.strip_prefix("userFilter.")?.parse::<usize>().ok()?;
                let mut next = doc.clone();
                let filter = next.pointer_mut(&format!("/userFilters/{index}"))?;
                filter["field"] = json!(value);
                Some(next)
            }
        };
    }
    if selected == CONTENT {
        return None;
    }
    match key {
        "workflow" => Some(set_component_workflow(doc.clone(), selected, value, workflows)),
        "sourceMode" => {
            let mut next = set_component_property(doc.clone(), selected, "sourceMode", json!(value));
            if value != "workflow" {
                if let Some(workflows) = next.get_mut("workflows").and_then(Value::as_object_mut) {
                    workflows.remove(&format!("component-{selected}"));
                }
            }
            Some(next)
        }
        "fit" | "variant" | "action" => Some(set_component_property(doc.clone(), selected, key, json!(value))),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferrisflow_client::page_document::add_component;

    fn choice() -> WorkflowChoice {
        WorkflowChoice {
            key: "acme/list".into(),
            label: "List · acme/list · v1.0".into(),
            reference: json!({"namespace": "acme", "name": "list", "version": "^1.0"}),
        }
    }

    fn content_types() -> Vec<Value> {
        vec![json!({
            "uid": "article",
            "display_name": "Article",
            "schema": {"fields": [{"name": "title", "label": "Title"}, {"name": "body"}]}
        })]
    }

    #[test]
    fn a_standalone_page_offers_no_data_controls() {
        let keys: Vec<String> = controls(&blank_page(), PAGE).into_iter().map(|control| control.key).collect();
        assert_eq!(keys, vec!["title", "source", "visualization", "createLabel", "pageAction"]);
    }

    #[test]
    fn a_data_view_offers_its_data_and_visualization_controls() {
        let view = default_view(&content_types()[0]);
        let keys: Vec<String> = controls(&view, PAGE).into_iter().map(|control| control.key).collect();
        assert!(keys.contains(&"workflow".to_owned()));
        assert!(keys.contains(&"filters".to_owned()));
        let gallery = json!({"type": "gallery", "source": "article"});
        assert!(controls(&gallery, PAGE).iter().any(|control| control.key == "galleryTheme"));
        assert!(!controls(&json!({"type": "grid"}), PAGE).iter().any(|control| control.key == "galleryTheme"));
    }

    #[test]
    fn the_title_of_a_new_page_sets_its_id() {
        let doc = blank_page();
        let next = write_text(&doc, PAGE, "title", "Team Home", false).unwrap();
        assert_eq!(next["name"], "Team Home");
        assert_eq!(next["id"], "core.page.pages.team-home");
        let saved = write_text(&doc, PAGE, "title", "Team Home", true).unwrap();
        assert_eq!(saved["id"], doc["id"]);
    }

    #[test]
    fn a_filter_is_saved_only_when_it_is_json() {
        let doc = json!({"source": "article"});
        assert!(write_text(&doc, PAGE, "filters", "{not json", true).is_none());
        let next = write_text(&doc, PAGE, "filters", "{\"status\":\"Published\"}", true).unwrap();
        assert_eq!(next["query"]["filters"]["status"], "Published");
    }

    #[test]
    fn rows_per_page_are_clamped_and_default_is_not_stored() {
        let doc = json!({"type": "grid"});
        assert_eq!(write_text(&doc, CONTENT, "rows", "500", true).unwrap()["query"]["pageSize"], 200);
        assert_eq!(write_text(&doc, CONTENT, "rows", "20", true).unwrap(), json!({"type": "grid"}));
        let garbage = write_text(&json!({"query": {"pageSize": 5}}), CONTENT, "rows", "many", true).unwrap();
        assert_eq!(garbage, json!({}));
    }

    #[test]
    fn choosing_a_source_starts_from_its_default_document() {
        let types = content_types();
        let next = write_choice(&blank_page(), PAGE, "source", "article", &types, &[]).unwrap();
        assert_eq!(next["source"], "article");
        assert_eq!(next["extends"], "article#base");
        let back = write_choice(&next, PAGE, "source", pd::PAGE_TYPE, &types, &[]).unwrap();
        assert_eq!(back["source"], pd::PAGE_TYPE);
        assert!(write_choice(&next, PAGE, "source", "missing", &types, &[]).is_none());
    }

    #[test]
    fn a_form_submits_through_its_submit_slot() {
        let doc = json!({"type": "form", "source": "article"});
        assert_eq!(view_slot(&doc), "onSubmit");
        let next = write_choice(&doc, PAGE, "workflow", "acme/list", &[], &[choice()]).unwrap();
        assert!(next.pointer("/workflows/onSubmit/workflow").is_some());
        assert_eq!(choice_value(&next, PAGE, "workflow"), "acme/list");
    }

    #[test]
    fn workflow_options_start_with_an_empty_choice() {
        let options = choice_options(&json!({}), PAGE, "workflow", &[], &[choice()]);
        assert_eq!(options[0], (String::new(), "Select workflow".to_owned()));
        assert_eq!(options[1].0, "acme/list");
        let page_action = choice_options(&json!({}), PAGE, "pageAction", &[], &[choice()]);
        assert_eq!(page_action[0].1, "No workflow");
    }

    #[test]
    fn a_list_switches_between_static_items_and_a_workflow() {
        let (doc, id) = add_component(blank_page(), "list", 0);
        assert!(controls(&doc, &id).iter().any(|control| control.key == "itemsJson"));
        let doc = write_choice(&doc, &id, "sourceMode", "workflow", &[], &[choice()]).unwrap();
        assert!(controls(&doc, &id).iter().any(|control| control.key == "workflowInput"));
        assert!(!controls(&doc, &id).iter().any(|control| control.key == "itemsJson"));
        let doc = write_choice(&doc, &id, "workflow", "acme/list", &[], &[choice()]).unwrap();
        assert_eq!(choice_value(&doc, &id, "workflow"), "acme/list");
        let back = write_choice(&doc, &id, "sourceMode", "static", &[], &[choice()]).unwrap();
        assert_eq!(choice_value(&back, &id, "workflow"), "");
    }

    #[test]
    fn a_workflow_input_must_be_json_to_be_written() {
        let (doc, id) = add_component(blank_page(), "list", 0);
        assert!(write_text(&doc, &id, "workflowInput", "{oops", true).is_none());
        let next = write_text(&doc, &id, "workflowInput", "{\"page\":2}", true).unwrap();
        assert_eq!(next["workflows"][format!("component-{id}")]["input"]["from"]["page"], 2);
        assert!(text_value(&next, &id, "workflowInput").contains("\"page\""));
    }

    #[test]
    fn a_button_shows_the_field_its_action_needs() {
        let (doc, id) = add_component(blank_page(), "button", 0);
        assert!(!controls(&doc, &id).iter().any(|control| control.key == "href"));
        let linked = write_choice(&doc, &id, "action", "link", &[], &[]).unwrap();
        assert!(controls(&linked, &id).iter().any(|control| control.key == "href"));
        let run = write_choice(&doc, &id, "action", "workflow", &[], &[]).unwrap();
        assert!(controls(&run, &id).iter().any(|control| control.key == "eventJson"));
    }

    #[test]
    fn a_height_is_clamped_and_a_bad_one_is_ignored() {
        let (doc, id) = add_component(blank_page(), "spacer", 0);
        let tall = write_text(&doc, &id, "height", "900", true).unwrap();
        assert_eq!(component_property(&tall, &id, "height"), json!(160));
        assert!(write_text(&doc, &id, "height", "tall", true).is_none());
        assert_eq!(text_value(&doc, &id, "height"), "24");
    }

    #[test]
    fn a_text_element_reads_its_default_then_its_override() {
        let (doc, id) = add_component(blank_page(), "heading", 0);
        assert_eq!(text_value(&doc, &id, "text"), "Page heading");
        let next = write_text(&doc, &id, "text", "Welcome", true).unwrap();
        assert_eq!(text_value(&next, &id, "text"), "Welcome");
    }

    #[test]
    fn gallery_cover_and_user_filter_fields_come_from_the_content_type() {
        let view = json!({"source": "article", "type": "gallery", "userFilters": [{"type": "dropdown"}]});
        let cover = choice_options(&view, PAGE, "galleryCover", &content_types(), &[]);
        assert_eq!(cover[0].1, "None");
        assert_eq!(cover[1], ("title".to_owned(), "Title".to_owned()));
        let filter = choice_options(&view, PAGE, "userFilter.0", &content_types(), &[]);
        assert_eq!(filter.len(), 3);
        let set = write_choice(&view, PAGE, "userFilter.0", "body", &content_types(), &[]).unwrap();
        assert_eq!(choice_value(&set, PAGE, "userFilter.0"), "body");
    }

    #[test]
    fn a_gallery_setting_at_its_default_is_not_stored() {
        let view = json!({"type": "gallery"});
        let themed = write_choice(&view, PAGE, "galleryTheme", "poster", &[], &[]).unwrap();
        assert_eq!(choice_value(&themed, PAGE, "galleryTheme"), "poster");
        assert_eq!(write_choice(&themed, PAGE, "galleryTheme", "card", &[], &[]).unwrap(), view);
    }

    #[test]
    fn element_ids_resolve_to_their_kinds() {
        let (doc, id) = add_component(blank_page(), "divider", 0);
        assert!(controls(&doc, &id).is_empty());
        assert!(controls(&doc, "missing").is_empty());
        assert_eq!(field_name(&json!({"name": "a"})), "a");
    }
}
