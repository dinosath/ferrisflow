//! A whole page: its tree, data sources, dialogs and starting state.

use crate::style::tokens;
use crate::{Accepts, ActionRef, Binding, DataSourceSpec, Mapping, Node, NodeError, NodeId, NodeKind, Scope, Template, Text};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashSet;
use std::sync::Arc;

/// The version of the format this crate reads and writes.
pub const SCHEMA_VERSION: u64 = 2;

tokens! {
    OverlayKind { Dialog => "dialog", Sheet => "sheet" }
}

/// A dialog or sheet of a page. Controls open it by id.
#[derive(Clone, Debug, PartialEq)]
pub struct Overlay {
    pub id: Text,
    pub kind: OverlayKind,
    pub title: Template,
    pub root: Arc<Node>,
}

/// A parameter the route of a page takes after the page's id, in order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ParamSpec {
    pub name: Text,
    /// The value when the route leaves it out, such as while building the page.
    #[serde(default, skip_serializing_if = "str::is_empty")]
    pub default: Text,
}

/// A page, parsed and checked. Parts are shared, so cloning one is cheap.
#[derive(Clone, Debug, PartialEq)]
pub struct PageDocument {
    pub id: Text,
    pub name: Text,
    pub params: Vec<ParamSpec>,
    pub state: Map<String, Value>,
    pub data: Vec<DataSourceSpec>,
    pub root: Arc<Node>,
    pub overlays: Vec<Overlay>,
    /// What the host stores with a page and this crate does not read. It is written back as it was.
    pub host: Map<String, Value>,
}

/// Why a page could not be read.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum DocumentError {
    #[error("A page must be a JSON object.")]
    NotAnObject,
    #[error("This page uses schema version {0}. This app reads version {SCHEMA_VERSION}.")]
    Version(u64),
    #[error("The page has no schemaVersion.")]
    NoVersion,
    #[error("{0}")]
    Node(#[from] NodeError),
    #[error("{part}: {reason}")]
    Part { part: &'static str, reason: String },
    #[error("{0}")]
    Invalid(Issue),
}

/// Something wrong with a page that parsed.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct Issue {
    /// The node it is about, if it is about one.
    pub node: Option<NodeId>,
    pub message: String,
}

fn part<T: serde::de::DeserializeOwned>(
    map: &mut Map<String, Value>, key: &str, name: &'static str,
) -> Result<Option<T>, DocumentError> {
    match map.remove(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => serde_json::from_value(value)
            .map(Some)
            .map_err(|error| DocumentError::Part { part: name, reason: error.to_string() }),
    }
}

impl PageDocument {
    /// A page with an empty column.
    pub fn blank(id: impl Into<Text>, name: impl Into<Text>) -> Self {
        let mut root = Node::new("root", NodeKind::VFlex(Default::default()));
        root.style.gap = crate::Space::new(6);
        Self {
            id: id.into(),
            name: name.into(),
            params: Vec::new(),
            state: Map::new(),
            data: Vec::new(),
            root: Arc::new(root),
            overlays: Vec::new(),
            host: Map::new(),
        }
    }

    /// Whether JSON says it is a page of this format.
    pub fn is_page(value: &Value) -> bool {
        value.get("schemaVersion").and_then(Value::as_u64) == Some(SCHEMA_VERSION)
    }

    /// Reads and checks a page. The page is rejected when any part of it is not understood.
    pub fn from_json(value: Value) -> Result<Self, DocumentError> {
        let page = Self::parse(value)?;
        match page.issues().into_iter().next() {
            Some(issue) => Err(DocumentError::Invalid(issue)),
            None => Ok(page),
        }
    }

    /// Reads a page that is still being made: [`issues`](Self::issues) says what does not work yet.
    pub fn draft(value: Value) -> Result<Self, DocumentError> {
        Self::parse(value)
    }

    /// Reads a page without checking how its parts fit together.
    fn parse(value: Value) -> Result<Self, DocumentError> {
        let Value::Object(mut map) = value else { return Err(DocumentError::NotAnObject) };
        match map.remove("schemaVersion").map(|version| version.as_u64().unwrap_or_default()) {
            Some(SCHEMA_VERSION) => {}
            Some(version) => return Err(DocumentError::Version(version)),
            None => return Err(DocumentError::NoVersion),
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct RawOverlay {
            id: Text,
            #[serde(default)]
            kind: Option<OverlayKind>,
            #[serde(default)]
            title: Template,
            root: Value,
        }
        let overlays = part::<Vec<RawOverlay>>(&mut map, "overlays", "overlays")?
            .unwrap_or_default()
            .into_iter()
            .map(|raw| {
                Ok(Overlay {
                    root: Arc::new(Node::read(raw.root, &raw.id)?),
                    id: raw.id,
                    kind: raw.kind.unwrap_or(OverlayKind::Dialog),
                    title: raw.title,
                })
            })
            .collect::<Result<_, NodeError>>()?;
        let root = match map.remove("root") {
            Some(root) => Node::read(root, "node")?,
            None => return Err(DocumentError::Part { part: "root", reason: "the page has no root node".into() }),
        };
        Ok(Self {
            id: part(&mut map, "id", "id")?.unwrap_or_default(),
            name: part(&mut map, "name", "name")?.unwrap_or_default(),
            params: part(&mut map, "params", "params")?.unwrap_or_default(),
            state: part(&mut map, "state", "state")?.unwrap_or_default(),
            data: part(&mut map, "data", "data")?.unwrap_or_default(),
            root: Arc::new(root),
            overlays,
            host: map,
        })
    }

    pub fn to_json(&self) -> Value {
        let mut map = Map::new();
        map.insert("schemaVersion".into(), SCHEMA_VERSION.into());
        map.insert("id".into(), self.id.as_str().into());
        map.insert("name".into(), self.name.as_str().into());
        map.extend(self.host.clone());
        let mut list = |key: &str, items: Vec<Value>| {
            if !items.is_empty() {
                map.insert(key.into(), Value::Array(items));
            }
        };
        let json = |value: serde_json::Result<Value>| value.unwrap_or_default();
        list("params", self.params.iter().map(|param| json(serde_json::to_value(param))).collect());
        list("data", self.data.iter().map(|source| json(serde_json::to_value(source))).collect());
        list(
            "overlays",
            self.overlays
                .iter()
                .map(|overlay| {
                    let mut map = Map::new();
                    map.insert("id".into(), overlay.id.as_str().into());
                    map.insert("kind".into(), overlay.kind.name().into());
                    if !overlay.title.is_empty() {
                        map.insert("title".into(), overlay.title.source().as_str().into());
                    }
                    map.insert("root".into(), overlay.root.to_json());
                    Value::Object(map)
                })
                .collect(),
        );
        if !self.state.is_empty() {
            map.insert("state".into(), Value::Object(self.state.clone()));
        }
        map.insert("root".into(), self.root.to_json());
        Value::Object(map)
    }

    /// The top nodes: the page's own, then one for each dialog and sheet.
    pub fn roots(&self) -> impl Iterator<Item = &Arc<Node>> {
        std::iter::once(&self.root).chain(self.overlays.iter().map(|overlay| &overlay.root))
    }

    pub fn walk<'a>(&'a self, visit: &mut dyn FnMut(&'a Arc<Node>)) {
        self.roots().for_each(|root| root.walk(visit));
    }

    pub fn source(&self, id: &str) -> Option<&DataSourceSpec> {
        self.data.iter().find(|source| &*source.id == id)
    }

    pub fn overlay(&self, id: &str) -> Option<&Overlay> {
        self.overlays.iter().find(|overlay| &*overlay.id == id)
    }

    /// The route parameters for the parts of an address after the page's id.
    pub fn route_params(&self, parts: &[&str]) -> Map<String, Value> {
        self.params
            .iter()
            .enumerate()
            .map(|(index, param)| {
                let value = parts.get(index).copied().unwrap_or(&param.default);
                (param.name.to_string(), Value::from(value))
            })
            .collect()
    }

    /// Everything about the page that would not work, such as a chart of a data source that is gone.
    pub fn issues(&self) -> Vec<Issue> {
        let mut issues = Vec::new();
        let sources: HashSet<&str> = self.data.iter().map(|source| &*source.id).collect();
        let overlays: HashSet<&str> = self.overlays.iter().map(|overlay| &*overlay.id).collect();
        if sources.len() != self.data.len() {
            issues.push(Issue { node: None, message: "Two data sources have the same name.".into() });
        }
        for source in &self.data {
            if source.id.is_empty() || Binding::parse(&format!("data.{}", source.id)).is_err() || source.id.contains('.') {
                issues.push(Issue {
                    node: None,
                    message: format!("“{}” is not a data source name. Use letters, digits, - and _.", source.id),
                });
            }
            let scopes = source.input_scopes();
            for scope in [Scope::Item, Scope::Form, Scope::Data, Scope::Result, Scope::Value, Scope::Props] {
                if scopes.contains(scope) {
                    issues.push(Issue {
                        node: None,
                        message: format!("Data source “{}” can read params and state, not {}.", source.id, scope.name()),
                    });
                }
            }
        }
        if overlays.len() != self.overlays.len() {
            issues.push(Issue { node: None, message: "Two dialogs have the same id.".into() });
        }
        let mut widgets = HashSet::new();
        self.walk(&mut |node| {
            if matches!(node.kind, NodeKind::Widget(_)) {
                widgets.insert(node.id.as_str());
            }
        });
        let mut seen = HashSet::new();
        self.walk(&mut |node| {
            let mut issue = |message: String| issues.push(Issue { node: Some(node.id.clone()), message });
            if !seen.insert(&node.id) {
                issue(format!("Two nodes have the id “{}”.", node.id));
            }
            // What widgets draw has ids under the widget's own, so nothing else may.
            if node.id.as_str().split_once('/').is_some_and(|(owner, _)| widgets.contains(owner)) {
                issue(format!("The id “{}” cannot contain a slash.", node.id));
            }
            for child in &node.children {
                if !node.accepts(child.kind.component()) {
                    issue(match node.spec().accepts {
                        Accepts::Only(only) => format!("{} can only hold {only}.", node.spec().label),
                        _ => format!("{} cannot go in {}.", child.spec().label, node.spec().label),
                    });
                }
            }
            if matches!(node.kind, NodeKind::Repeater(_)) {
                for child in &node.children {
                    child.walk(&mut |inside| {
                        if inside.kind.is_stateful() {
                            issue(format!("{} cannot be inside a repeater.", inside.spec().label));
                        }
                    });
                }
            }
            if node.kind.control().is_some_and(|control| control.name.is_empty()) {
                issue(format!("{} needs a name, so forms can use its value.", node.spec().label));
            }
            let mut check = |binding: &Binding| match binding.source_id() {
                Some(source) if !sources.contains(&**source) => {
                    issue(format!("There is no data source “{source}”."));
                }
                _ if binding.scope() == Scope::Props => {
                    issue(format!("{binding} only works inside a widget."));
                }
                _ => {}
            };
            node.visit_bindings(&mut check);
            for (_, action) in node.kind.actions() {
                if let Some(source) = action.named_sources().into_iter().find(|source| !sources.contains(&***source)) {
                    issue(format!("There is no data source “{source}” to refresh."));
                }
                match action {
                    ActionRef::Open { overlay } if !overlays.contains(&**overlay) => {
                        issue(format!("There is no dialog “{overlay}” to open."));
                    }
                    ActionRef::Workflow { workflow, .. } if workflow.name.is_empty() => {
                        issue("Choose the workflow to run.".to_owned());
                    }
                    _ => {}
                }
            }
        });
        issues
    }
}

impl Node {
    /// Calls `visit` for every expression in this node, but not in its children.
    pub fn visit_bindings(&self, visit: &mut dyn FnMut(&Binding)) {
        if let Some(condition) = &self.visible_when {
            visit(&condition.value);
        }
        if let Some(rows) = self.kind.rows() {
            visit(rows);
        }
        if let Some(number) = self.kind.number() {
            number.visit_bindings(visit);
        }
        if let NodeKind::List(props) = &self.kind {
            props.title.bindings().chain(props.description.bindings()).for_each(&mut *visit);
        }
        if let Some(control) = self.kind.control() {
            control.default.visit_bindings(visit);
        }
        self.kind.visit_templates(&mut |_, template| template.bindings().for_each(&mut *visit));
        let mut mapping = |mapping: &Mapping| mapping.visit_bindings(visit);
        for (_, action) in self.kind.actions() {
            match action {
                ActionRef::Workflow { input, .. } => mapping(input),
                ActionRef::SetState { value, .. } => mapping(value),
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    pub(crate) fn page(root: Value) -> Value {
        json!({ "schemaVersion": 2, "id": "p", "name": "Page", "root": root })
    }

    fn message(value: Value) -> String {
        PageDocument::from_json(value).unwrap_err().to_string()
    }

    #[test]
    fn a_page_round_trips_with_what_the_host_keeps_in_it() {
        let source = json!({
            "schemaVersion": 2, "id": "shop", "name": "Shop", "visibility": "public", "options": { "showContent": false },
            "params": [{ "name": "id", "default": "1" }],
            "state": { "q": "" },
            "data": [
                { "id": "rows", "type": "workflow", "workflow": { "namespace": "a", "name": "b" }, "input": { "q": "{{ state.q }}" }, "select": "items" },
                { "id": "fixed", "type": "static", "value": [1, 2] },
                { "id": "books", "type": "workflow", "workflow": { "namespace": "shop", "name": "books" } },
            ],
            "overlays": [{ "id": "edit", "kind": "sheet", "title": "Edit {{ item.name }}", "root": { "id": "e", "component": "v_flex" } }],
            "root": { "id": "root", "component": "v_flex", "style": { "gap": 4 }, "children": [
                { "id": "t", "component": "DataTable", "props": { "rows": "{{ data.rows }}", "columns": [{ "field": "name", "label": "Name", "sortable": true }] } },
                { "id": "c", "component": "LineChart", "visibleWhen": { "value": "{{ data.rows }}" }, "props": { "rows": "{{ data.fixed }}", "x": "a", "series": [{ "field": "b", "color": "chart_2" }] } },
            ] },
        });
        let page = PageDocument::from_json(source.clone()).unwrap();
        assert_eq!(page.to_json(), source);
        assert_eq!(PageDocument::from_json(page.to_json()).unwrap(), page);
    }

    #[test]
    fn other_versions_are_not_guessed_at() {
        assert!(message(json!({ "schemaVersion": 3, "root": {} })).contains("version 3"));
        assert_eq!(PageDocument::from_json(json!({ "modelVersion": 1 })).unwrap_err(), DocumentError::NoVersion);
        assert_eq!(PageDocument::from_json(json!([])).unwrap_err(), DocumentError::NotAnObject);
        assert!(message(json!({ "schemaVersion": 2 })).contains("no root"));
    }

    #[test]
    fn a_page_that_cannot_work_is_refused() {
        let cases = [
            (json!({ "component": "v_flex", "children": [{ "id": "a", "component": "text" }, { "id": "a", "component": "text" }] }), "Two nodes"),
            (json!({ "component": "Tabs", "children": [{ "component": "text" }] }), "can only hold Tab"),
            (json!({ "component": "v_flex", "children": [{ "component": "Tab" }] }), "cannot go in"),
            (json!({ "component": "LineChart", "props": { "rows": "{{ data.gone }}" } }), "no data source “gone”"),
            (json!({ "component": "text", "props": { "text": "{{ data.gone.total }}" } }), "no data source “gone”"),
            (json!({ "component": "Input" }), "needs a name"),
            (json!({ "component": "Button", "props": { "onClick": { "type": "open", "overlay": "x" } } }), "no dialog “x”"),
            (json!({ "component": "Button", "props": { "onClick": { "type": "refresh", "sources": ["x"] } } }), "to refresh"),
            (json!({ "component": "Button", "props": { "onClick": { "type": "workflow", "workflow": { "name": "" } } } }), "Choose the workflow"),
            (json!({ "component": "text", "props": { "text": "{{ props.x }}" } }), "only works inside a widget"),
        ];
        for (root, expected) in cases {
            let message = message(page(root));
            assert!(message.contains(expected), "{message:?} should mention {expected:?}");
        }
    }

    #[test]
    fn a_data_source_cannot_read_a_row() {
        let mut source = page(json!({ "component": "v_flex" }));
        source["data"] = json!([{ "id": "a", "type": "workflow", "workflow": { "name": "x" }, "input": "{{ item.id }}" }]);
        assert!(message(source).contains("not item"));
    }

    #[test]
    fn route_parts_become_params() {
        let mut source = page(json!({ "component": "v_flex" }));
        source["params"] = json!([{ "name": "id" }, { "name": "tab", "default": "all" }]);
        let page = PageDocument::from_json(source).unwrap();
        assert_eq!(Value::Object(page.route_params(&["7"])), json!({ "id": "7", "tab": "all" }));
    }
}
