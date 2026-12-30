//! Reusable parts a host offers, such as a plugin's. A widget is a tree with inputs; placing one draws
//! the tree with the inputs filled in.

use crate::{Node, NodeError, NodeId, NodeKind, PageDocument, Template, Text};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::sync::Arc;

/// What kind of value a widget's input takes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum InputType {
    #[default]
    Text,
    Number,
    Boolean,
    /// Rows, given as an expression such as `{{ data.sales }}`.
    Rows,
    /// An action, as an object.
    Action,
}

impl InputType {
    fn accepts(self, value: &Value) -> bool {
        match value {
            Value::Null => true,
            // Any input can be bound to a value that is only known later.
            Value::String(text) if text.contains("{{") => self != Self::Action,
            value => match self {
                Self::Text => value.is_string() || value.is_number(),
                Self::Number => value.is_number(),
                Self::Boolean => value.is_boolean(),
                Self::Rows => false,
                Self::Action => serde_json::from_value::<crate::ActionRef>(value.clone()).is_ok(),
            },
        }
    }

    fn describe(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Number => "a number",
            Self::Boolean => "true or false",
            Self::Rows => "rows, such as {{ data.sales }}",
            Self::Action => "an action",
        }
    }
}

/// An input of a widget. Inside the widget `{{ props.<name> }}` reads it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WidgetInput {
    pub name: Text,
    #[serde(default)]
    pub label: Text,
    #[serde(rename = "type", default)]
    pub kind: InputType,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub default: Value,
}

/// A widget template. Its tree may hold a `Slot`, which shows what is placed inside the widget.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WidgetTemplate {
    pub id: Text,
    #[serde(default)]
    pub name: Text,
    #[serde(default)]
    pub description: Text,
    #[serde(default)]
    pub icon: Text,
    #[serde(default)]
    pub inputs: Vec<WidgetInput>,
    root: Value,
}

/// Why a widget cannot be used.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("Widget “{widget}”: {reason}")]
pub struct WidgetError {
    pub widget: Text,
    pub reason: String,
}

/// Fills `{{ props.x }}` in all texts of a tree. A text that is only the expression becomes the value.
fn fill(value: &mut Value, inputs: &Map<String, Value>) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(|item| fill(item, inputs)),
        Value::Object(map) => map.values_mut().for_each(|item| fill(item, inputs)),
        Value::String(text) if text.contains("{{") => {
            let mut filled = String::new();
            let mut rest = text.as_str();
            while let Some(start) = rest.find("{{") {
                let Some(length) = rest[start..].find("}}").map(|length| length + 2) else { break };
                let expression = &rest[start..start + length];
                let name = expression[2..length - 2].trim().strip_prefix("props.").map(str::trim);
                let given = name.map(|name| inputs.get(name).unwrap_or(&Value::Null));
                if let (Some(given), true) = (given, expression.len() == text.trim().len()) {
                    *value = given.clone();
                    return;
                }
                filled.push_str(&rest[..start]);
                match given {
                    Some(given) => filled.push_str(&crate::binding::display(given)),
                    None => filled.push_str(expression),
                }
                rest = &rest[start + length..];
            }
            filled.push_str(rest);
            *text = filled;
        }
        _ => {}
    }
}

/// Drops settings that a missing input left null, so they keep their defaults.
fn drop_nulls(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.retain(|_, value| !value.is_null());
            map.values_mut().for_each(drop_nulls);
        }
        Value::Array(items) => items.iter_mut().for_each(drop_nulls),
        _ => {}
    }
}

impl WidgetTemplate {
    /// Reads and checks a template.
    pub fn from_json(value: Value) -> Result<Self, WidgetError> {
        let id = Text::from(value.get("id").and_then(Value::as_str).unwrap_or("?"));
        let fail = |reason: String| WidgetError { widget: id.clone(), reason };
        let template: Self = serde_json::from_value(value).map_err(|error| fail(error.to_string()))?;
        if template.id.is_empty() || template.id.contains('/') {
            return Err(fail("the id cannot be empty or contain a slash".into()));
        }
        for input in &template.inputs {
            if !input.kind.accepts(&input.default) {
                return Err(fail(format!("the default of “{}” must be {}", input.name, input.kind.describe())));
            }
        }
        // Drawn once with its defaults, so a broken template is found when it is installed.
        template.tree(&Map::new()).map_err(|error| fail(error.to_string()))?;
        Ok(template)
    }

    /// The template's tree with these inputs, and defaults for the others.
    fn tree(&self, inputs: &Map<String, Value>) -> Result<Node, NodeError> {
        let mut filled: Map<String, Value> =
            self.inputs.iter().map(|input| (input.name.to_string(), input.default.clone())).collect();
        filled.extend(inputs.clone());
        let mut root = self.root.clone();
        fill(&mut root, &filled);
        drop_nulls(&mut root);
        Node::from_json(root)
    }

    /// What is wrong with the inputs someone gave.
    fn check(&self, inputs: &Map<String, Value>) -> Result<(), String> {
        for (name, value) in inputs {
            let Some(input) = self.inputs.iter().find(|input| *input.name == **name) else {
                return Err(format!("it has no input “{name}”"));
            };
            if !input.kind.accepts(value) {
                return Err(format!("“{name}” must be {}", input.kind.describe()));
            }
        }
        Ok(())
    }

    /// What to call it.
    pub fn title(&self) -> &Text {
        if self.name.is_empty() { &self.id } else { &self.name }
    }
}

/// The widgets a host offers, by the name pages use.
#[derive(Clone, Debug, Default)]
pub struct WidgetRegistry {
    widgets: BTreeMap<Text, Arc<WidgetTemplate>>,
}

impl WidgetRegistry {
    pub fn insert(&mut self, name: impl Into<Text>, template: WidgetTemplate) {
        self.widgets.insert(name.into(), Arc::new(template));
    }

    /// Adds what one provider offers, as `provider/id`. Templates that cannot be used are returned.
    pub fn insert_all(&mut self, provider: &str, templates: &Value) -> Vec<WidgetError> {
        let mut problems = Vec::new();
        for template in templates.as_array().into_iter().flatten() {
            match WidgetTemplate::from_json(template.clone()) {
                Ok(template) => self.insert(format!("{provider}/{}", template.id), template),
                Err(error) => problems.push(error),
            }
        }
        problems
    }

    pub fn get(&self, name: &str) -> Option<&Arc<WidgetTemplate>> {
        self.widgets.get(name)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&Text, &Arc<WidgetTemplate>)> {
        self.widgets.iter()
    }

    pub fn is_empty(&self) -> bool {
        self.widgets.is_empty()
    }
}

/// How deep widgets may use other widgets, which stops one that uses itself.
const MAX_DEPTH: usize = 8;

/// Copies a template's node into the page: its ids are put under the widget's, and slots are filled.
fn adopt(node: &Node, owner: &NodeId, slot: &[Arc<Node>]) -> Node {
    let mut copy = node.clone();
    copy.id = owner.nested(&node.id);
    copy.children = Vec::new();
    for child in &node.children {
        if matches!(child.kind, NodeKind::Slot(_)) {
            copy.children.extend(slot.iter().cloned());
        } else {
            copy.children.push(Arc::new(adopt(child, owner, slot)));
        }
    }
    copy
}

fn expand(node: &Arc<Node>, registry: &WidgetRegistry, depth: usize) -> Arc<Node> {
    let children: Vec<Arc<Node>> = node.children.iter().map(|child| expand(child, registry, depth)).collect();
    if let NodeKind::Widget(props) = &node.kind {
        let problem = |message: String| {
            let mut alert = Node::new(node.id.clone(), NodeKind::Alert(Default::default()));
            if let NodeKind::Alert(props) = &mut alert.kind {
                props.text = Template::plain(message);
                props.tone = crate::Tone::Warning;
            }
            Arc::new(alert)
        };
        let Some(template) = registry.get(&props.name) else {
            return problem(format!("The widget “{}” is not installed.", props.name));
        };
        if depth >= MAX_DEPTH {
            return problem(format!("The widget “{}” uses itself.", props.name));
        }
        let tree = template.check(&props.inputs).and_then(|()| template.tree(&props.inputs).map_err(|e| e.to_string()));
        return match tree {
            Ok(tree) => {
                let mut wrapper = Node::new(node.id.clone(), NodeKind::VFlex(Default::default()));
                wrapper.style = node.style.clone();
                wrapper.hidden = node.hidden;
                wrapper.visible_when = node.visible_when.clone();
                wrapper.children = vec![expand(&Arc::new(adopt(&tree, &node.id, &children)), registry, depth + 1)];
                Arc::new(wrapper)
            }
            Err(reason) => problem(format!("The widget “{}” cannot be shown: {reason}.", props.name)),
        };
    }
    // Most pages have few widgets, so a tree without any is shared as it is.
    if children.iter().zip(&node.children).all(|(new, old)| Arc::ptr_eq(new, old)) {
        return node.clone();
    }
    Arc::new(Node { children, ..(**node).clone() })
}

impl PageDocument {
    /// The page with its widgets replaced by what they draw. A widget that cannot be drawn becomes a
    /// notice, so the rest of the page still works.
    pub fn expanded(&self, registry: &WidgetRegistry) -> PageDocument {
        let mut page = self.clone();
        page.root = expand(&self.root, registry, 0);
        for overlay in &mut page.overlays {
            overlay.root = expand(&overlay.root, registry, 0);
        }
        page
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn registry() -> WidgetRegistry {
        let mut registry = WidgetRegistry::default();
        let card = WidgetTemplate::from_json(json!({
            "id": "card", "name": "Card",
            "inputs": [
                { "name": "title", "label": "Title", "default": "Untitled" },
                { "name": "rows", "type": "rows" },
                { "name": "goal", "type": "number", "default": 10 },
                { "name": "press", "type": "action" },
            ],
            "root": { "id": "box", "component": "GroupBox", "props": { "title": "{{ props.title }} ({{ props.goal }})" }, "children": [
                { "id": "table", "component": "DataTable", "props": { "rows": "{{ props.rows }}" } },
                { "id": "slot", "component": "Slot" },
                { "id": "go", "component": "Button", "props": { "label": "Go {{ item.x }}", "onClick": "{{ props.press }}" } },
            ] },
        }))
        .unwrap();
        registry.insert("acme/card", card);
        registry
    }

    fn page(inputs: Value) -> PageDocument {
        PageDocument::from_json(json!({ "schemaVersion": 2, "id": "p", "data": [{ "id": "a", "type": "static", "value": [] }],
            "root": { "id": "root", "component": "v_flex", "children": [
                { "id": "one", "component": "Widget", "props": { "name": "acme/card", "inputs": inputs },
                  "children": [{ "id": "mine", "component": "text", "props": { "text": "Inside" } }] },
                { "id": "after", "component": "text" },
            ] } }))
        .unwrap()
    }

    #[test]
    fn a_widget_is_drawn_with_its_inputs_and_what_is_in_it() {
        let source = page(json!({ "title": "Sales", "rows": "{{ data.a }}", "press": { "type": "refresh" } }));
        let page = source.expanded(&registry());
        let group = page.node(&"one/box".into()).unwrap();
        assert!(matches!(&group.kind, NodeKind::GroupBox(props) if &**props.title.source() == "Sales (10)"));
        let inside: Vec<&str> = group.children.iter().map(|child| child.id.as_str()).collect();
        assert_eq!(inside, ["one/table", "mine", "one/go"]);
        assert_eq!(page.node(&"one/table".into()).unwrap().kind.rows().unwrap().to_string(), "{{ data.a }}");
        assert_eq!(page.node(&"one/go".into()).unwrap().kind.actions().len(), 1);
        assert_eq!(NodeId::from("one/box").placed(), "one".into());
        assert!(Arc::ptr_eq(source.node(&"after".into()).unwrap(), page.node(&"after".into()).unwrap()));
    }

    #[test]
    fn missing_inputs_use_their_defaults() {
        let page = page(json!({})).expanded(&registry());
        assert!(page.node(&"one/table".into()).unwrap().kind.rows().is_none());
        assert!(page.node(&"one/go".into()).unwrap().kind.actions().is_empty());
    }

    #[test]
    fn a_widget_that_cannot_be_drawn_says_why() {
        let shown = |page: PageDocument, registry: &WidgetRegistry| match &page.expanded(registry).node(&"one".into()).unwrap().kind {
            NodeKind::Alert(props) => props.text.source().to_string(),
            other => panic!("expected a notice, got {other:?}"),
        };
        assert!(shown(page(json!({})), &WidgetRegistry::default()).contains("not installed"));
        assert!(shown(page(json!({ "goal": "many" })), &registry()).contains("must be a number"));
        assert!(shown(page(json!({ "colour": "red" })), &registry()).contains("no input “colour”"));
    }

    #[test]
    fn a_widget_that_uses_itself_stops() {
        let mut registry = WidgetRegistry::default();
        let looping = json!({ "id": "loop", "root": { "component": "Widget", "props": { "name": "acme/card" } } });
        registry.insert("acme/card", WidgetTemplate::from_json(looping).unwrap());
        let mut notices = 0;
        page(json!({})).expanded(&registry).walk(&mut |node| notices += usize::from(matches!(node.kind, NodeKind::Alert(_))));
        assert_eq!(notices, 1);
    }

    #[test]
    fn a_broken_template_is_refused() {
        let error = |value: Value| WidgetTemplate::from_json(value).unwrap_err().to_string();
        assert!(error(json!({ "id": "a", "root": { "component": "Nope" } })).contains("Nope"));
        assert!(error(json!({ "id": "a/b", "root": { "component": "text" } })).contains("slash"));
        let input = json!([{ "name": "n", "type": "number", "default": "x" }]);
        assert!(error(json!({ "id": "a", "inputs": input, "root": { "component": "text" } })).contains("must be a number"));
    }
}
