//! What a component looks like when it has just been added.

use crate::{Node, NodeKind, StyleTokens};
use serde_json::{Value, json};
use std::sync::Arc;

pub(crate) fn props(component: &str) -> Value {
    match component {
        "heading" => json!({ "text": "Heading" }),
        "text" => json!({ "text": "Add your text here" }),
        "TextView" => json!({ "text": "Write **Markdown** here." }),
        "GroupBox" => json!({ "title": "Section" }),
        "grid" => json!({ "columns": 2 }),
        "Tab" => json!({ "title": "Tab" }),
        "AccordionItem" | "Collapsible" => json!({ "title": "Section", "open": true }),
        "Stat" => json!({ "label": "Total", "value": "0" }),
        "Icon" => json!({ "name": "star" }),
        "Badge" => json!({ "count": 1 }),
        "Tag" => json!({ "text": "Tag" }),
        "Marker" => json!({ "text": "Note" }),
        "Alert" => json!({ "text": "Something to know", "tone": "info" }),
        "Progress" | "ProgressCircle" => json!({ "value": 40 }),
        "DescriptionList" => json!({ "items": [{ "label": "Name", "value": "Value" }] }),
        "List" => json!({ "title": "{{ item.name }}" }),
        "Button" => json!({ "label": "Button" }),
        "Form" => json!({ "submit": "Save" }),
        "Field" => json!({ "label": "Label" }),
        "Input" | "Textarea" => json!({ "name": "text", "label": "Text" }),
        "NumberInput" => json!({ "name": "number", "label": "Number" }),
        "Select" | "Combobox" | "RadioGroup" => json!({
            "name": "choice", "label": "Choice",
            "options": [{ "value": "a", "label": "Option A" }, { "value": "b", "label": "Option B" }],
        }),
        "Checkbox" | "Switch" => json!({ "name": "enabled", "label": "Enabled" }),
        "DatePicker" => json!({ "name": "date", "label": "Date" }),
        "TimeField" => json!({ "name": "time", "label": "Time" }),
        "Slider" => json!({ "name": "amount", "label": "Amount", "min": 0, "max": 100 }),
        _ => json!({}),
    }
}

pub(crate) fn style(component: &str) -> StyleTokens {
    let style = match component {
        "v_flex" | "h_flex" | "grid" => json!({ "gap": 4 }),
        _ => json!({}),
    };
    serde_json::from_value(style).unwrap_or_default()
}

/// What is inside it. The ids are placeholders: the page replaces them.
pub(crate) fn children(component: &str) -> Vec<Arc<Node>> {
    let child = |component: &str, extra: Value| {
        let mut props = props(component);
        if let (Some(props), Some(extra)) = (props.as_object_mut(), extra.as_object()) {
            props.extend(extra.clone());
        }
        NodeKind::from_parts(component, props).ok().map(|kind| Arc::new(Node::new("new", kind)))
    };
    let children = match component {
        "Tabs" => vec![child("Tab", json!({ "title": "First" })), child("Tab", json!({ "title": "Second" }))],
        "Accordion" => vec![child("AccordionItem", json!({}))],
        "Resizable" => vec![child("v_flex", json!({})), child("v_flex", json!({}))],
        "Repeater" => vec![child("text", json!({ "text": "{{ item.name }}" }))],
        "Form" => vec![child("Input", json!({}))],
        "Field" => vec![child("Input", json!({ "label": "" }))],
        _ => Vec::new(),
    };
    children.into_iter().flatten().collect()
}
