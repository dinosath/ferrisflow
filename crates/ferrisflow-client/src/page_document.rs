//! Page documents: the JSON a page or data view is stored as, and the edits the page builder
//! makes to it.
//!
//! Every edit takes the document and returns the edited copy, so the builder replaces the
//! whole document at once and nothing here needs a window. Only changed values are kept: a
//! setting equal to its default is removed, so a stored page holds its overrides and nothing
//! else.

use crate::types::Workflow;
use serde_json::{Map, Value, json};
use std::collections::HashSet;

/// Standalone pages belong to this content type. They cannot show a data view.
pub const PAGE_TYPE: &str = "core.page";

/// The id of the built-in content element that every data view shows on its canvas.
pub const CONTENT_ID: &str = "content";

/// The kinds of component a page can hold, in the order the add menu lists them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ComponentSpec {
    pub kind: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    pub mark: &'static str,
}

/// The component catalog. Only these kinds can be saved into a page document.
pub const COMPONENTS: &[ComponentSpec] = &[
    ComponentSpec { kind: "list", label: "List", description: "Static items or workflow output", mark: "☷" },
    ComponentSpec { kind: "html", label: "Rich text", description: "Formatted text and simple HTML", mark: "T" },
    ComponentSpec { kind: "image", label: "Image", description: "Image with alternative text and caption", mark: "▧" },
    ComponentSpec { kind: "heading", label: "Heading", description: "Title text", mark: "H" },
    ComponentSpec { kind: "text", label: "Text", description: "Paragraph", mark: "T" },
    ComponentSpec { kind: "button", label: "Button", description: "Styled action", mark: "●" },
    ComponentSpec { kind: "divider", label: "Divider", description: "Section separator", mark: "—" },
    ComponentSpec { kind: "spacer", label: "Spacer", description: "Vertical space", mark: "↕" },
];

/// The name of a catalog component, e.g. "list" → "List".
pub fn component_label(kind: &str) -> &'static str {
    COMPONENTS.iter().find(|spec| spec.kind == kind).map(|spec| spec.label).unwrap_or("Component")
}

/// The name of a data view's visualization, e.g. "kanban" → "Content board".
pub fn view_kind_label(kind: &str) -> &'static str {
    match kind {
        "form" => "Content form",
        "kanban" => "Content board",
        "gallery" => "Content gallery",
        "calendar" => "Content calendar",
        _ => "Content table",
    }
}

/// The document a new standalone page starts from.
pub fn blank_page() -> Value {
    json!({
        "modelVersion": 1,
        "id": "core.page.pages.new-page",
        "source": PAGE_TYPE,
        "type": "grid",
        "extends": null,
        "name": "New page",
        "workflows": {},
        "options": { "showContent": false },
        "components": []
    })
}

/// The document a new data view of `content_type` starts from. `content_type` is a registry
/// entry, with `uid` and `display_name`.
pub fn default_view(content_type: &Value) -> Value {
    let source = content_type.get("uid").and_then(Value::as_str).unwrap_or_default();
    let title = content_type.get("display_name").and_then(Value::as_str).unwrap_or(source);
    json!({
        "modelVersion": 1,
        "id": format!("{source}.pages.{}", page_slug(title)),
        "source": source,
        "type": "grid",
        "extends": format!("{source}#base"),
        "name": format!("{title} page"),
        "workflows": {},
        "components": []
    })
}

/// A lowercase, dash-separated id part for a title. Falls back to "page".
pub fn page_slug(title: &str) -> String {
    let slug = title
        .chars()
        .map(|character| if character.is_ascii_alphanumeric() { character.to_ascii_lowercase() } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    if slug.is_empty() { "page".into() } else { slug }
}

/// The value a component property has when the page does not override it.
pub fn component_default(kind: &str, property: &str) -> Value {
    match (kind, property) {
        ("heading", "text") => json!("Page heading"),
        ("text", "text") => json!("Add your text here"),
        ("button", "label") => json!("Button"),
        ("button", "variant") => json!("primary"),
        ("button", "href") => json!(""),
        ("button", "action") => json!("none"),
        ("button", "eventJson") => json!("{}"),
        ("spacer", "height") => json!(24),
        ("list", "title") => json!("List"),
        ("list", "sourceMode") => json!("static"),
        ("list", "itemsJson") => json!("[\"First item\", \"Second item\", \"Third item\"]"),
        ("list", "itemsPath") => json!("items"),
        ("list", "itemLabel") => json!("name"),
        ("list", "showSearch") => json!(false),
        ("html", "html") => json!("<h2>Welcome</h2>\n<p>Write your page content here.</p>"),
        ("image", "src" | "alt" | "caption") => json!(""),
        ("image", "fit") => json!("cover"),
        _ => Value::Null,
    }
}

/// The catalog kind of a stored component. Older documents used `type` and `props`, and
/// `workflow-list` / `workflow-button` names; those still read.
pub fn component_kind(component: &Value) -> Option<&str> {
    component
        .get("component")
        .and_then(Value::as_str)
        .or_else(|| component.get("type").and_then(Value::as_str))
        .map(|name| name.strip_prefix("ferrisflow/").unwrap_or(name))
        .map(|name| match name {
            "workflow-list" => "list",
            "workflow-button" => "button",
            other => other,
        })
}

fn component_inputs(component: &Value) -> Option<&Value> {
    component.get("inputs").or_else(|| component.get("props"))
}

/// Brings an older document up to the current shape. Documents already in that shape come back
/// unchanged.
pub fn normalize(mut doc: Value) -> Value {
    if !doc.is_object() {
        return doc;
    }
    doc["modelVersion"] = Value::from(1);
    if let Some(components) = doc.get_mut("components").and_then(Value::as_array_mut) {
        for component in components {
            if let Some(kind) = component.get("type").and_then(Value::as_str).map(str::to_owned) {
                if component.get("component").is_none() {
                    let kind = kind.strip_prefix("ferrisflow/").unwrap_or(&kind);
                    let kind = match kind {
                        "workflow-list" => "list",
                        "workflow-button" => "button",
                        other => other,
                    };
                    component["component"] = Value::String(format!("ferrisflow/{kind}"));
                }
                if let Some(object) = component.as_object_mut() {
                    object.remove("type");
                }
            }
            if let Some(name) = component.get("component").and_then(Value::as_str).map(str::to_owned) {
                match name.as_str() {
                    "ferrisflow/workflow-list" => component["component"] = json!("ferrisflow/list"),
                    "ferrisflow/workflow-button" => component["component"] = json!("ferrisflow/button"),
                    _ => {}
                }
            }
            if component.get("inputs").is_none() {
                if let Some(props) = component.get("props").cloned() {
                    component["inputs"] = props;
                    if let Some(object) = component.as_object_mut() {
                        object.remove("props");
                    }
                }
            }
            let kind = component_kind(component).map(str::to_owned);
            if kind.as_deref() == Some("list") {
                if component.pointer("/inputs/sourceMode").is_none() {
                    component["inputs"]["sourceMode"] = json!("static");
                }
                if component.pointer("/inputs/showSearch").is_none() {
                    component["inputs"]["showSearch"] = json!(false);
                }
                let legacy = component
                    .get("id")
                    .and_then(Value::as_str)
                    .is_some_and(|id| id.starts_with("workflow-list-"));
                if legacy && component.pointer("/inputs/itemsJson").is_none() {
                    component["inputs"]["itemsJson"] = json!("[]");
                }
            }
            if kind.as_deref() == Some("button") {
                if component.pointer("/inputs/action").is_none() {
                    let legacy_workflow = component
                        .get("id")
                        .and_then(Value::as_str)
                        .is_some_and(|id| id.starts_with("workflow-button-"));
                    let old_link = component
                        .pointer("/inputs/href")
                        .and_then(Value::as_str)
                        .is_some_and(|href| !href.is_empty());
                    let action = if legacy_workflow {
                        "workflow"
                    } else if old_link {
                        "link"
                    } else {
                        "none"
                    };
                    component["inputs"]["action"] = json!(action);
                }
                if let Some(input) = component.pointer("/inputs/inputJson").cloned() {
                    component["inputs"]["eventJson"] = input;
                    if let Some(inputs) = component.get_mut("inputs").and_then(Value::as_object_mut) {
                        inputs.remove("inputJson");
                    }
                }
            }
        }
    }
    doc
}

/// Why a document cannot be saved, phrased for the person editing it. Paths point at the field.
pub fn validate(doc: &Value) -> Result<(), String> {
    let Some(components) = doc.get("components") else {
        return Ok(());
    };
    let Some(components) = components.as_array() else {
        return Err("/components: expected an array".into());
    };
    let mut ids = HashSet::new();
    for (index, component) in components.iter().enumerate() {
        let pointer = format!("/components/{index}");
        let id = component
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("{pointer}/id: component needs a stable id"))?;
        if !ids.insert(id) {
            return Err(format!("{pointer}/id: duplicate component id `{id}`"));
        }
        let kind = component_kind(component)
            .ok_or_else(|| format!("{pointer}/component: component name is required"))?;
        if !COMPONENTS.iter().any(|spec| spec.kind == kind) {
            return Err(format!("{pointer}/component: `{kind}` is not in the page component catalog"));
        }
        let Some(inputs) = component_inputs(component) else {
            continue;
        };
        let Some(inputs_map) = inputs.as_object() else {
            return Err(format!("{pointer}/inputs: expected an object"));
        };
        let allowed: &[(&str, &str)] = match kind {
            "list" => &[
                ("title", "string"),
                ("sourceMode", "string"),
                ("itemsJson", "string"),
                ("itemsPath", "string"),
                ("itemLabel", "string"),
                ("showSearch", "boolean"),
            ],
            "html" => &[("html", "string")],
            "image" => &[("src", "string"), ("alt", "string"), ("caption", "string"), ("fit", "string")],
            "heading" | "text" => &[("text", "string")],
            "button" => &[
                ("label", "string"),
                ("variant", "string"),
                ("action", "string"),
                ("href", "string"),
                ("eventJson", "string"),
            ],
            "spacer" => &[("height", "number")],
            _ => &[],
        };
        for (key, value) in inputs_map {
            let Some((_, expected)) = allowed.iter().find(|(name, _)| name == key) else {
                return Err(format!("{pointer}/inputs/{key}: input is not supported by `{kind}`"));
            };
            let valid = match *expected {
                "string" => value.is_string(),
                "boolean" => value.is_boolean(),
                "number" => value.as_u64().is_some(),
                _ => false,
            };
            if !valid {
                return Err(format!("{pointer}/inputs/{key}: expected {expected}"));
            }
        }
        if kind == "image" {
            if let Some(fit) = inputs_map.get("fit").and_then(Value::as_str) {
                if !["cover", "contain"].contains(&fit) {
                    return Err(format!("{pointer}/inputs/fit: expected `cover` or `contain`"));
                }
            }
        }
        if kind == "button" {
            if let Some(variant) = inputs_map.get("variant").and_then(Value::as_str) {
                if !["primary", "quiet"].contains(&variant) {
                    return Err(format!("{pointer}/inputs/variant: expected `primary` or `quiet`"));
                }
            }
        }
        if kind == "list" {
            let mode = inputs_map.get("sourceMode").and_then(Value::as_str).unwrap_or("static");
            if !["static", "workflow"].contains(&mode) {
                return Err(format!("{pointer}/inputs/sourceMode: expected `static` or `workflow`"));
            }
            if mode == "static" {
                let items = inputs_map.get("itemsJson").and_then(Value::as_str).unwrap_or("[]");
                if serde_json::from_str::<Vec<Value>>(items).is_err() {
                    return Err(format!("{pointer}/inputs/itemsJson: expected a JSON array"));
                }
            } else if doc.pointer(&format!("/workflows/component-{id}/workflow")).is_none() {
                return Err(format!("{pointer}/inputs/sourceMode: choose a workflow for this list"));
            }
        }
        if kind == "button" {
            let action = inputs_map.get("action").and_then(Value::as_str).unwrap_or("none");
            if !["none", "link", "workflow"].contains(&action) {
                return Err(format!("{pointer}/inputs/action: unsupported button action"));
            }
            if action == "workflow" && doc.pointer("/workflows/pageAction/workflow").is_none() {
                return Err(format!("{pointer}/inputs/action: choose a page workflow in Page properties"));
            }
            if let Some(input) = inputs_map.get("eventJson").and_then(Value::as_str) {
                serde_json::from_str::<Value>(input)
                    .map_err(|parse| format!("{pointer}/inputs/eventJson: {parse}"))?;
            }
        }
    }
    Ok(())
}

/// The stored kind of the component with `id`.
pub fn component_kind_of(doc: &Value, id: &str) -> Option<String> {
    find_component(doc, id).and_then(component_kind).map(str::to_owned)
}

fn find_component<'a>(doc: &'a Value, id: &str) -> Option<&'a Value> {
    doc.get("components")?.as_array()?.iter().find(|component| component.get("id").and_then(Value::as_str) == Some(id))
}

/// A component property as the builder shows it: the override when there is one, otherwise the
/// default for the component's kind. `Null` when the component does not exist.
pub fn component_property(doc: &Value, id: &str, property: &str) -> Value {
    let Some(component) = find_component(doc, id) else {
        return Value::Null;
    };
    component_inputs(component)
        .and_then(|inputs| inputs.get(property))
        .cloned()
        .unwrap_or_else(|| component_default(component_kind(component).unwrap_or_default(), property))
}

/// The top-to-bottom order of the canvas: the content element first when the view shows its
/// data, then the components. A saved `layout.order` wins, with unknown ids appended.
pub fn canvas_order(doc: &Value) -> Vec<String> {
    let order = default_order(doc);
    let Some(saved) = doc.pointer("/layout/order").and_then(Value::as_array) else {
        return order;
    };
    let valid: HashSet<&String> = order.iter().collect();
    let mut resolved: Vec<String> = Vec::new();
    for id in saved.iter().filter_map(Value::as_str) {
        let owned = id.to_owned();
        if valid.contains(&owned) && !resolved.contains(&owned) {
            resolved.push(owned);
        }
    }
    for id in order {
        if !resolved.contains(&id) {
            resolved.push(id);
        }
    }
    resolved
}

fn default_order(doc: &Value) -> Vec<String> {
    let mut order = if doc.pointer("/options/showContent").and_then(Value::as_bool).unwrap_or(true) {
        vec![CONTENT_ID.to_owned()]
    } else {
        Vec::new()
    };
    order.extend(
        doc.get("components")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|component| component.get("id").and_then(Value::as_str).map(str::to_owned)),
    );
    order
}

/// Stores `order` as the canvas layout, or removes the layout when it is the default order.
fn set_canvas_order(mut doc: Value, order: &[String]) -> Value {
    if order == default_order(&doc) {
        let layout_empty = match doc.get_mut("layout").and_then(Value::as_object_mut) {
            Some(layout) => {
                layout.remove("order");
                layout.is_empty()
            }
            None => false,
        };
        if layout_empty {
            if let Some(object) = doc.as_object_mut() {
                object.remove("layout");
            }
        }
    } else {
        if !doc.get("layout").is_some_and(Value::is_object) {
            doc["layout"] = json!({});
        }
        doc["layout"]["order"] = json!(order);
    }
    doc
}

/// Adds a component of `kind` at canvas position `index`. Returns the new document and the
/// new component's id.
pub fn add_component(doc: Value, kind: &str, index: usize) -> (Value, String) {
    let mut next = doc;
    let mut components = next.get("components").and_then(Value::as_array).cloned().unwrap_or_default();
    let mut suffix = components.len() + 1;
    let id = loop {
        let candidate = format!("{kind}-{suffix}");
        if components.iter().all(|component| component.get("id").and_then(Value::as_str) != Some(candidate.as_str())) {
            break candidate;
        }
        suffix += 1;
    };
    components.push(json!({ "id": id, "component": format!("ferrisflow/{kind}") }));
    next["components"] = Value::Array(components);
    let mut order = canvas_order(&next);
    let current = order.iter().position(|item| item == &id).unwrap_or(order.len().saturating_sub(1));
    let moved = order.remove(current);
    order.insert(index.min(order.len()), moved);
    (set_canvas_order(next, &order), id)
}

/// Moves a canvas element to position `target`. Unknown ids leave the document unchanged.
pub fn move_component(doc: Value, id: &str, target: usize) -> Value {
    let mut order = canvas_order(&doc);
    let Some(current) = order.iter().position(|item| item == id) else {
        return doc;
    };
    let item = order.remove(current);
    order.insert(target.min(order.len()), item);
    set_canvas_order(doc, &order)
}

/// Removes a component and its place in the layout.
pub fn remove_component(mut doc: Value, id: &str) -> Value {
    if let Some(components) = doc.get_mut("components").and_then(Value::as_array_mut) {
        components.retain(|component| component.get("id").and_then(Value::as_str) != Some(id));
        if components.is_empty() {
            if let Some(object) = doc.as_object_mut() {
                object.remove("components");
            }
        }
    }
    let order: Vec<String> = canvas_order(&doc).into_iter().filter(|item| item != id).collect();
    set_canvas_order(doc, &order)
}

/// Sets a component property. A value equal to the default removes the override.
pub fn set_component_property(mut doc: Value, id: &str, property: &str, value: Value) -> Value {
    let Some(components) = doc.get_mut("components").and_then(Value::as_array_mut) else {
        return doc;
    };
    let Some(component) =
        components.iter_mut().find(|component| component.get("id").and_then(Value::as_str) == Some(id))
    else {
        return doc;
    };
    let kind = component_kind(component).unwrap_or_default().to_owned();
    if value == component_default(&kind, property) {
        for key in ["inputs", "props"] {
            if let Some(props) = component.get_mut(key).and_then(Value::as_object_mut) {
                props.remove(property);
            }
            if component.get(key).and_then(Value::as_object).is_some_and(Map::is_empty) {
                if let Some(object) = component.as_object_mut() {
                    object.remove(key);
                }
            }
        }
    } else {
        component["inputs"][property] = value;
        if let Some(object) = component.as_object_mut() {
            object.remove("props");
        }
    }
    doc
}

/// Removes the value at a JSON pointer, then any object above it that this left empty.
fn remove_json_pointer(doc: &mut Value, pointer: &str) {
    let segments: Vec<&str> = pointer.split('/').skip(1).collect();
    if segments.is_empty() {
        return;
    }
    for depth in (1..=segments.len()).rev() {
        let path = format!("/{}", segments[..depth].join("/"));
        let empty = doc.pointer(&path).and_then(Value::as_object).is_some_and(Map::is_empty);
        if depth == segments.len() || empty {
            let parent_path = if depth == 1 { String::new() } else { format!("/{}", segments[..depth - 1].join("/")) };
            let key = segments[depth - 1];
            let parent = if parent_path.is_empty() { Some(&mut *doc) } else { doc.pointer_mut(&parent_path) };
            if let Some(object) = parent.and_then(Value::as_object_mut) {
                object.remove(key);
            }
        }
    }
}

/// Sets a page or view setting at a JSON pointer. A value equal to `default` removes it.
pub fn set_sparse_setting(mut doc: Value, pointer: &str, value: Value, default: Value) -> Value {
    if value == default {
        remove_json_pointer(&mut doc, pointer);
        return doc;
    }
    let segments: Vec<&str> = pointer.split('/').skip(1).collect();
    let Some((last, parents)) = segments.split_last() else {
        return doc;
    };
    let mut target = &mut doc;
    for segment in parents {
        if !target.get(*segment).is_some_and(Value::is_object) {
            target[*segment] = json!({});
        }
        target = &mut target[*segment];
    }
    target[*last] = value;
    doc
}

/// The text the JSON editor shows: the document without the columns the server adds.
pub fn document_text(doc: &Value) -> String {
    let mut doc = doc.clone();
    if let Some(object) = doc.as_object_mut() {
        object.remove("recordId");
        object.remove("updatedAt");
    }
    serde_json::to_string_pretty(&doc).unwrap_or_default()
}

/// A workflow a view or page may run, as the drop-downs list it.
#[derive(Clone, Debug, PartialEq)]
pub struct WorkflowChoice {
    /// `namespace/name`, which is how the drop-down identifies it.
    pub key: String,
    pub label: String,
    /// The reference stored in the document.
    pub reference: Value,
}

/// The active workflows that are exposed to views, excluding page workflows, sorted by label.
pub fn workflow_choices(workflows: &[Workflow]) -> Vec<WorkflowChoice> {
    let mut choices: Vec<WorkflowChoice> = workflows
        .iter()
        .filter(|workflow| workflow.active)
        .filter_map(|workflow| {
            let definition: Value = serde_json::from_str(&workflow.definition_json).ok()?;
            if definition.pointer("/document/metadata/ferrisflow/contentType").and_then(Value::as_str) == Some(PAGE_TYPE) {
                return None;
            }
            let exposed = definition
                .pointer("/document/metadata/exposedTo")
                .and_then(Value::as_array)
                .is_some_and(|targets| targets.iter().any(|target| target.as_str() == Some("view")));
            if !exposed {
                return None;
            }
            let document = definition.get("document")?;
            let namespace = document.get("namespace")?.as_str()?;
            let name = document.get("name")?.as_str()?;
            let version = document.get("version")?.as_str()?;
            let mut parts = version.split('.');
            let major = parts.next()?;
            let minor = parts.next().unwrap_or("0");
            Some(WorkflowChoice {
                key: format!("{namespace}/{name}"),
                label: format!("{} · {namespace}/{name} · v{version}", workflow.name),
                reference: json!({
                    "namespace": namespace,
                    "name": name,
                    "version": format!("^{major}.{minor}"),
                }),
            })
        })
        .collect();
    choices.sort_by(|left, right| left.label.cmp(&right.label));
    choices
}

/// The `namespace/name` of the workflow stored at `reference`, or "" when there is none.
pub fn reference_key(reference: Option<&Value>) -> String {
    reference
        .and_then(|reference| {
            Some(format!("{}/{}", reference.get("namespace")?.as_str()?, reference.get("name")?.as_str()?))
        })
        .unwrap_or_default()
}

/// The `namespace/name` of the workflow a slot runs, or "".
pub fn slot_workflow_key(doc: &Value, slot: &str) -> String {
    reference_key(doc.pointer(&format!("/workflows/{slot}/workflow")))
}

/// Default workflow wiring for a slot that has none yet.
fn default_slot_config(slot: &str) -> Value {
    if slot == "dataSource" {
        json!({
            "input": { "from": { "uid": "${ $view.source }", "filters": "${ $filters }", "sort": "${ $sort }", "page": "${ $page }" } },
            "output": { "as": { "rows": "${ .rows }", "total": "${ .total }" } }
        })
    } else if slot.starts_with("component-") {
        json!({ "input": { "from": "${ $event }" }, "output": { "as": "${ . }" } })
    } else {
        json!({
            "input": { "from": { "uid": "${ $view.source }", "data": "${ $form }" } },
            "output": { "as": "${ . }" }
        })
    }
}

/// Points a workflow slot at the chosen workflow. An empty `selected` clears the slot.
pub fn set_associated_workflow(mut doc: Value, slot: &str, selected: &str, choices: &[WorkflowChoice]) -> Value {
    if selected.is_empty() {
        if let Some(config) = doc.pointer_mut(&format!("/workflows/{slot}")).and_then(Value::as_object_mut) {
            config.remove("workflow");
        }
        return doc;
    }
    let Some(choice) = choices.iter().find(|choice| choice.key == selected) else {
        return doc;
    };
    let config = &mut doc["workflows"][slot];
    if !config.is_object() {
        *config = default_slot_config(slot);
    }
    config["workflow"] = choice.reference.clone();
    doc
}

/// Sets the workflow of a list component. Choosing one switches the list to workflow output;
/// clearing it switches back to static items.
pub fn set_component_workflow(doc: Value, component_id: &str, selected: &str, choices: &[WorkflowChoice]) -> Value {
    let slot = format!("component-{component_id}");
    let mut next = set_associated_workflow(doc, &slot, selected, choices);
    if selected.is_empty() {
        if let Some(workflows) = next.get_mut("workflows").and_then(Value::as_object_mut) {
            workflows.remove(&slot);
        }
    }
    set_component_property(
        next,
        component_id,
        "sourceMode",
        Value::String(if selected.is_empty() { "static" } else { "workflow" }.into()),
    )
}

/// Sets the input mapping a list's workflow receives.
pub fn set_component_workflow_input(mut doc: Value, component_id: &str, mapping: Value) -> Value {
    doc["workflows"][format!("component-{component_id}")]["input"]["from"] = mapping;
    doc
}

/// Sets the page-level workflow that buttons run. An empty `selected` clears it.
pub fn set_page_action_workflow(mut doc: Value, selected: &str, choices: &[WorkflowChoice]) -> Value {
    if selected.is_empty() {
        if let Some(workflows) = doc.get_mut("workflows").and_then(Value::as_object_mut) {
            workflows.remove("pageAction");
        }
        return doc;
    }
    let Some(choice) = choices.iter().find(|choice| choice.key == selected) else {
        return doc;
    };
    doc["workflows"]["pageAction"] = json!({
        "workflow": choice.reference,
        "input": { "from": "${ $event }" },
        "output": { "as": "${ . }" }
    });
    doc
}

/// The fields of a content type from the registry, or none when the type is unknown.
pub fn content_type_fields(content_types: &[Value], uid: &str) -> Vec<Value> {
    content_types
        .iter()
        .find(|item| item.get("uid").and_then(Value::as_str) == Some(uid))
        .and_then(|item| item.pointer("/schema/fields"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

/// The name of a field, or "" when it has none.
pub fn field_name(field: &Value) -> &str {
    field.get("name").and_then(Value::as_str).unwrap_or_default()
}

/// The label a view shows for a field: the view's override, then the field's own label, then
/// the name.
pub fn field_label(doc: &Value, field: &Value) -> String {
    let name = field_name(field);
    doc.pointer(&format!("/fields/{name}/label"))
        .and_then(Value::as_str)
        .or_else(|| field.get("label").and_then(Value::as_str))
        .unwrap_or(name)
        .to_owned()
}

/// The fields a view shows, in its chosen order, without the ones it hides.
pub fn visible_fields(doc: &Value, fields: &[Value]) -> Vec<Value> {
    let mut visible: Vec<Value> = fields
        .iter()
        .filter(|field| doc.pointer(&format!("/fields/{}/visible", field_name(field))).and_then(Value::as_bool) != Some(false))
        .cloned()
        .collect();
    visible.sort_by_key(|field| {
        doc.pointer(&format!("/fields/{}/order", field_name(field))).and_then(Value::as_u64).unwrap_or(u64::MAX)
    });
    visible
}

/// Whether a field must be filled in on a form view.
pub fn field_required(doc: &Value, field: &Value) -> bool {
    doc.pointer(&format!("/fields/{}/required", field_name(field)))
        .and_then(Value::as_bool)
        .unwrap_or_else(|| field.get("required").and_then(Value::as_bool).unwrap_or(false))
}

/// A stored value as the preview tables show it.
pub fn preview_value(value: &Value) -> String {
    match value {
        Value::Null => "—".into(),
        Value::String(text) => text.clone(),
        Value::Bool(true) => "Yes".into(),
        Value::Bool(false) => "No".into(),
        Value::Number(number) => number.to_string(),
        other => other.to_string(),
    }
}

/// A placeholder value for a field in a preview that has no records yet.
pub fn sample_value(field_name: &str, row: usize) -> String {
    let key = field_name.to_lowercase();
    if key.contains("price") || key.contains("amount") {
        format!("€{}.00", 19 + row * 5)
    } else if key.contains("email") {
        format!("editor{}@example.com", row + 1)
    } else if key.contains("status") {
        if row % 2 == 0 { "Published".into() } else { "Draft".into() }
    } else {
        format!("Sample {} {}", field_name, row + 1)
    }
}

/// Reads a dotted path (`author.name`) from a list item, falling back to a top-level key.
fn list_item_value<'a>(item: &'a Value, field: &str) -> Option<&'a Value> {
    let pointer = format!(
        "/{}",
        field.split('.').map(|part| part.replace('~', "~0").replace('/', "~1")).collect::<Vec<_>>().join("/")
    );
    item.pointer(&pointer).or_else(|| item.get(field))
}

/// The text a list shows for one item.
pub fn list_item_text(item: &Value, field: &str) -> String {
    list_item_value(item, field)
        .map(preview_value)
        .or_else(|| item.as_str().map(str::to_owned))
        .unwrap_or_else(|| item.to_string())
}

/// The items whose shown text contains `query`, ignoring case. A blank query keeps every item.
pub fn filter_items(items: Vec<Value>, field: &str, query: &str) -> Vec<Value> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return items;
    }
    items.into_iter().filter(|item| list_item_text(item, field).to_lowercase().contains(&query)).collect()
}

/// The items a static list holds, from its JSON array text.
pub fn static_items(items_json: &str) -> Result<Vec<Value>, String> {
    serde_json::from_str::<Vec<Value>>(items_json).map_err(|parse| format!("Static list must be a JSON array: {parse}"))
}

/// The items inside a workflow's output: the output itself when it is an array, otherwise the
/// array at `items_path`, or at `rows` or `items`.
pub fn workflow_items(output: &Value, items_path: &str) -> Result<Vec<Value>, String> {
    if let Some(items) = output.as_array() {
        return Ok(items.clone());
    }
    let pointer = if items_path.starts_with('/') {
        items_path.to_owned()
    } else {
        format!("/{}", items_path.split('.').collect::<Vec<_>>().join("/"))
    };
    output
        .pointer(&pointer)
        .and_then(Value::as_array)
        .or_else(|| output.get("rows").and_then(Value::as_array))
        .or_else(|| output.get("items").and_then(Value::as_array))
        .cloned()
        .ok_or_else(|| format!("Workflow output must be an array or contain an array at `{items_path}`."))
}

/// The error a workflow execution reports, or the fallback when it gives none.
pub fn execution_error(payload: &Value, fallback: &str) -> String {
    payload
        .pointer("/execution/error/detail")
        .and_then(Value::as_str)
        .unwrap_or(fallback)
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workflow(name: &str, active: bool, exposed: bool, extra: Value) -> Workflow {
        let mut metadata = json!({});
        if exposed {
            metadata["exposedTo"] = json!(["view"]);
        }
        metadata["ferrisflow"] = extra;
        let definition = json!({
            "document": {
                "namespace": "acme", "name": name, "version": "1.2.0",
                "metadata": metadata
            }
        });
        Workflow {
            id: 1,
            name: name.into(),
            description: None,
            active,
            version: 1,
            definition_json: definition.to_string(),
            created_at: String::new(),
            last_updated: String::new(),
        }
    }

    fn with_list(doc: Value) -> Value {
        set_component_property(doc, "list-1", "title", json!("Team"))
    }

    #[test]
    fn a_list_search_keeps_the_items_whose_text_matches() {
        let items = vec![json!({ "name": "Ada Lovelace" }), json!({ "name": "Grace Hopper" }), json!({ "name": "ada b" })];
        let names = |found: Vec<Value>| found.iter().map(|item| list_item_text(item, "name")).collect::<Vec<_>>();
        assert_eq!(names(filter_items(items.clone(), "name", "  ")), vec!["Ada Lovelace", "Grace Hopper", "ada b"]);
        assert_eq!(names(filter_items(items.clone(), "name", "ADA")), vec!["Ada Lovelace", "ada b"]);
        assert_eq!(names(filter_items(items.clone(), "name", "hopper")), vec!["Grace Hopper"]);
        assert!(filter_items(items, "name", "nobody").is_empty());
    }

    #[test]
    fn a_new_page_has_the_catalog_defaults() {
        assert_eq!(component_default("heading", "text"), json!("Page heading"));
        assert_eq!(component_default("spacer", "height"), json!(24));
        assert_eq!(component_default("divider", "anything"), Value::Null);
        assert_eq!(blank_page()["source"], PAGE_TYPE);
    }

    #[test]
    fn slugs_and_default_views_follow_the_content_type() {
        assert_eq!(page_slug("Hello, World!"), "hello-world");
        assert_eq!(page_slug("!!!"), "page");
        let view = default_view(&json!({"uid": "article", "display_name": "Articles"}));
        assert_eq!(view["id"], "article.pages.articles");
        assert_eq!(view["name"], "Articles page");
        assert_eq!(view["extends"], "article#base");
    }

    #[test]
    fn view_kinds_have_titles() {
        assert_eq!(view_kind_label("kanban"), "Content board");
        assert_eq!(view_kind_label("unknown"), "Content table");
        assert_eq!(component_label("list"), "List");
        assert_eq!(component_label("nope"), "Component");
    }

    #[test]
    fn adding_components_appends_and_inserts_at_the_index() {
        let (doc, first) = add_component(blank_page(), "heading", 0);
        assert_eq!(first, "heading-1");
        let (doc, second) = add_component(doc, "text", 1);
        assert_eq!(second, "text-2");
        assert_eq!(canvas_order(&doc), vec!["heading-1", "text-2"]);
        let (doc, third) = add_component(doc, "divider", 0);
        assert_eq!(canvas_order(&doc), vec![third.as_str(), "heading-1", "text-2"]);
        assert!(doc.get("layout").is_some());
    }

    #[test]
    fn a_view_shows_its_content_element_first() {
        let view = default_view(&json!({"uid": "article", "display_name": "Articles"}));
        let (doc, _) = add_component(view, "heading", 1);
        assert_eq!(canvas_order(&doc), vec![CONTENT_ID, "heading-1"]);
        let (doc, _) = add_component(doc, "text", 0);
        assert_eq!(canvas_order(&doc), vec!["text-2", CONTENT_ID, "heading-1"]);
    }

    #[test]
    fn moving_and_removing_keep_the_layout_consistent() {
        let (doc, _) = add_component(blank_page(), "heading", 0);
        let (doc, _) = add_component(doc, "text", 1);
        let (doc, _) = add_component(doc, "divider", 2);
        let moved = move_component(doc, "divider-3", 0);
        assert_eq!(canvas_order(&moved), vec!["divider-3", "heading-1", "text-2"]);
        let removed = remove_component(moved, "heading-1");
        assert_eq!(canvas_order(&removed), vec!["divider-3", "text-2"]);
        assert!(component_kind_of(&removed, "heading-1").is_none());
        let unknown = move_component(removed.clone(), "missing", 0);
        assert_eq!(unknown, removed);
    }

    #[test]
    fn removing_the_last_component_drops_the_list_and_the_layout() {
        let (doc, id) = add_component(blank_page(), "text", 0);
        let doc = remove_component(doc, &id);
        assert!(doc.get("components").is_none());
        assert!(doc.get("layout").is_none());
    }

    #[test]
    fn defaults_are_not_stored_as_overrides() {
        let (doc, id) = add_component(blank_page(), "heading", 0);
        let doc = set_component_property(doc, &id, "text", json!("Welcome"));
        assert_eq!(doc["components"][0]["inputs"]["text"], "Welcome");
        let doc = set_component_property(doc, &id, "text", json!("Page heading"));
        assert!(doc["components"][0].get("inputs").is_none());
        assert_eq!(component_property(&doc, &id, "text"), json!("Page heading"));
    }

    #[test]
    fn reads_older_documents_and_their_props() {
        let legacy = json!({
            "components": [
                {"id": "workflow-list-1", "type": "workflow-list", "props": {"title": "Old"}},
                {"id": "workflow-button-2", "type": "ferrisflow/workflow-button", "props": {"label": "Go", "inputJson": "{}"}}
            ]
        });
        let doc = normalize(legacy);
        assert_eq!(component_kind_of(&doc, "workflow-list-1").as_deref(), Some("list"));
        assert_eq!(component_property(&doc, "workflow-list-1", "title"), json!("Old"));
        assert_eq!(component_property(&doc, "workflow-list-1", "sourceMode"), json!("static"));
        assert_eq!(component_property(&doc, "workflow-button-2", "action"), json!("workflow"));
        assert_eq!(component_property(&doc, "workflow-button-2", "eventJson"), json!("{}"));
        assert!(doc["components"][1].get("props").is_none());
        assert!(doc["components"][0].get("type").is_none());
    }

    #[test]
    fn sparse_settings_drop_out_when_they_return_to_default() {
        let doc = set_sparse_setting(json!({}), "/options/gallery/theme", json!("poster"), json!("card"));
        assert_eq!(doc["options"]["gallery"]["theme"], "poster");
        let doc = set_sparse_setting(doc, "/options/gallery/theme", json!("card"), json!("card"));
        assert_eq!(doc, json!({}));
        let doc = set_sparse_setting(json!({"query": {"pageSize": 5}}), "/query/pageSize", json!(20), json!(20));
        assert_eq!(doc, json!({}));
    }

    #[test]
    fn a_setting_can_be_set_under_nested_objects() {
        let doc = set_sparse_setting(json!({"fields": {"a": {}}}), "/fields/a/visible", json!(false), json!(true));
        assert_eq!(doc["fields"]["a"]["visible"], false);
        assert_eq!(set_sparse_setting(json!({}), "", json!(1), json!(0)), json!({}));
    }

    #[test]
    fn validation_names_the_field_that_is_wrong() {
        assert!(validate(&blank_page()).is_ok());
        let bad_id = json!({"components": [{"component": "ferrisflow/text"}]});
        assert!(validate(&bad_id).unwrap_err().contains("stable id"));
        let duplicate = json!({"components": [{"id": "a", "component": "ferrisflow/text"}, {"id": "a", "component": "ferrisflow/text"}]});
        assert!(validate(&duplicate).unwrap_err().contains("duplicate"));
        let unknown = json!({"components": [{"id": "a", "component": "ferrisflow/video"}]});
        assert!(validate(&unknown).unwrap_err().contains("catalog"));
        let stray = json!({"components": [{"id": "a", "component": "ferrisflow/text", "inputs": {"color": "red"}}]});
        assert!(validate(&stray).unwrap_err().contains("not supported"));
        let wrong_type = json!({"components": [{"id": "a", "component": "ferrisflow/spacer", "inputs": {"height": "tall"}}]});
        assert!(validate(&wrong_type).unwrap_err().contains("expected number"));
        let fit = json!({"components": [{"id": "a", "component": "ferrisflow/image", "inputs": {"fit": "stretch"}}]});
        assert!(validate(&fit).unwrap_err().contains("cover"));
    }

    #[test]
    fn a_list_needs_a_workflow_or_a_json_array() {
        let (doc, id) = add_component(blank_page(), "list", 0);
        let doc = set_component_property(doc, &id, "itemsJson", json!("{not an array"));
        assert!(validate(&doc).unwrap_err().contains("JSON array"));
        let doc = set_component_property(doc, &id, "sourceMode", json!("workflow"));
        assert!(validate(&doc).unwrap_err().contains("choose a workflow"));
    }

    #[test]
    fn a_button_that_runs_a_workflow_needs_a_page_workflow() {
        let (doc, id) = add_component(blank_page(), "button", 0);
        let doc = set_component_property(doc, &id, "action", json!("workflow"));
        assert!(validate(&doc).unwrap_err().contains("page workflow"));
        let choices = vec![WorkflowChoice { key: "acme/a".into(), label: "A".into(), reference: json!({"namespace": "acme", "name": "a", "version": "^1.0"}) }];
        let doc = set_page_action_workflow(doc, "acme/a", &choices);
        assert!(validate(&doc).is_ok());
        let doc = set_component_property(doc, &id, "eventJson", json!("[oops"));
        assert!(validate(&doc).unwrap_err().contains("eventJson"));
    }

    #[test]
    fn only_active_view_workflows_are_offered() {
        let choices = workflow_choices(&[
            workflow("list-articles", true, true, json!({})),
            workflow("private", true, false, json!({})),
            workflow("inactive", false, true, json!({})),
            workflow("page-only", true, true, json!({"contentType": PAGE_TYPE})),
        ]);
        assert_eq!(choices.len(), 1);
        assert_eq!(choices[0].key, "acme/list-articles");
        assert_eq!(choices[0].label, "list-articles · acme/list-articles · v1.2.0");
        assert_eq!(choices[0].reference, json!({"namespace": "acme", "name": "list-articles", "version": "^1.2"}));
    }

    #[test]
    fn a_slot_gets_its_default_wiring_when_a_workflow_is_chosen() {
        let choices = workflow_choices(&[workflow("list-articles", true, true, json!({}))]);
        let doc = set_associated_workflow(json!({"workflows": {}}), "dataSource", "acme/list-articles", &choices);
        assert_eq!(slot_workflow_key(&doc, "dataSource"), "acme/list-articles");
        assert_eq!(doc["workflows"]["dataSource"]["output"]["as"]["rows"], "${ .rows }");
        let cleared = set_associated_workflow(doc, "dataSource", "", &choices);
        assert_eq!(slot_workflow_key(&cleared, "dataSource"), "");
        assert!(cleared["workflows"]["dataSource"].get("input").is_some());
    }

    #[test]
    fn choosing_a_workflow_for_a_list_switches_it_to_workflow_output() {
        let choices = workflow_choices(&[workflow("list-articles", true, true, json!({}))]);
        let (doc, id) = add_component(blank_page(), "list", 0);
        let doc = set_component_workflow(doc, &id, "acme/list-articles", &choices);
        assert_eq!(component_property(&doc, &id, "sourceMode"), json!("workflow"));
        assert_eq!(slot_workflow_key(&doc, &format!("component-{id}")), "acme/list-articles");
        let doc = set_component_workflow_input(doc, &id, json!({"page": 2}));
        assert_eq!(doc["workflows"][format!("component-{id}")]["input"]["from"], json!({"page": 2}));
        let doc = set_component_workflow(doc, &id, "", &choices);
        assert_eq!(component_property(&doc, &id, "sourceMode"), json!("static"));
        assert!(doc.get("workflows").and_then(|workflows| workflows.get(format!("component-{id}"))).is_none());
    }

    #[test]
    fn list_titles_are_stored_as_overrides() {
        let view = with_list(add_component(blank_page(), "list", 0).0);
        assert_eq!(view["components"][0]["inputs"]["title"], "Team");
    }

    #[test]
    fn content_fields_respect_visibility_and_order() {
        let fields = vec![
            json!({"name": "title", "label": "Title"}),
            json!({"name": "body", "label": "Body"}),
            json!({"name": "slug"}),
        ];
        let doc = json!({
            "fields": {
                "body": {"visible": false},
                "title": {"order": 2, "label": "Headline", "required": true},
                "slug": {"order": 1}
            }
        });
        let visible = visible_fields(&doc, &fields);
        let names: Vec<&str> = visible.iter().map(field_name).collect();
        assert_eq!(names, vec!["slug", "title"]);
        assert_eq!(field_label(&doc, &fields[0]), "Headline");
        assert!(field_required(&doc, &fields[0]));
        assert_eq!(field_label(&json!({}), &fields[2]), "slug");
        assert_eq!(content_type_fields(&[json!({"uid": "x", "schema": {"fields": fields}})], "x").len(), 3);
        assert!(content_type_fields(&[], "x").is_empty());
    }

    #[test]
    fn list_items_read_dotted_paths_and_plain_strings() {
        let item = json!({"author": {"name": "Ada"}, "n": 3});
        assert_eq!(list_item_text(&item, "author.name"), "Ada");
        assert_eq!(list_item_text(&item, "n"), "3");
        assert!(list_item_text(&item, "missing").starts_with('{'));
        assert_eq!(list_item_text(&json!("plain"), "name"), "plain");
        assert_eq!(static_items("[\"a\"]").unwrap().len(), 1);
        assert!(static_items("{}").unwrap_err().contains("JSON array"));
    }

    #[test]
    fn workflow_output_yields_its_items() {
        assert_eq!(workflow_items(&json!([1, 2]), "items").unwrap().len(), 2);
        assert_eq!(workflow_items(&json!({"data": {"list": [1]}}), "data.list").unwrap().len(), 1);
        assert_eq!(workflow_items(&json!({"rows": [1, 2, 3]}), "items").unwrap().len(), 3);
        assert!(workflow_items(&json!({"other": 1}), "items").unwrap_err().contains("`items`"));
        assert_eq!(execution_error(&json!({"execution": {"error": {"detail": "boom"}}}), "fallback"), "boom");
        assert_eq!(execution_error(&json!({}), "fallback"), "fallback");
    }

    #[test]
    fn sample_values_are_plausible_for_the_field() {
        assert_eq!(sample_value("price", 1), "€24.00");
        assert_eq!(sample_value("email", 0), "editor1@example.com");
        assert_eq!(sample_value("status", 1), "Draft");
        assert_eq!(sample_value("title", 2), "Sample title 3");
        assert_eq!(preview_value(&json!(true)), "Yes");
        assert_eq!(preview_value(&Value::Null), "—");
    }

    #[test]
    fn document_text_hides_server_columns() {
        let text = document_text(&json!({"name": "A", "recordId": 4, "updatedAt": "now"}));
        assert!(text.contains("\"name\""));
        assert!(!text.contains("recordId"));
        assert!(!text.contains("updatedAt"));
    }

    #[test]
    fn normalize_leaves_current_documents_alone() {
        let doc = blank_page();
        assert_eq!(normalize(doc.clone()), doc);
        assert_eq!(normalize(json!([1])), json!([1]));
    }
}
