//! The page editor's inspector: which settings a node or a page shows, what each one holds, and what
//! a change to it does to the page. Nothing here needs a window.
//!
//! A setting is named by a JSON pointer into the JSON of the selected node, or of the page's own
//! settings. An edit rebuilds only that node, so everything else on the page stays shared.

use crate::{WorkflowSummary, page_document as pd};
use gpui_kit_json::binding::display;
use gpui_kit_json::project::rows_of;
use gpui_kit_json::{
    BoxLook, Breakpoint, ButtonLook, ChartColor, ColorRole, ColumnFormat, Columns, Curve, Direction,
    Fit, Height, InputType, Items, Justify, MarkerLook, Node, NodeId, NodeKind, OverlayKind, PageDocument, Rounded, Scope, Scopes,
    Space, TabsLook, TextAlign, TextFormat, TextSize, Text, Tone, Weight, WidgetRegistry, Width,
};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::sync::Arc;

/// What the inspector shows the settings of.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum Subject {
    #[default]
    Page,
    Node(NodeId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tab {
    Content,
    Style,
    Actions,
    Page,
    Data,
    Dialogs,
}

impl Tab {
    pub fn title(self) -> &'static str {
        match self {
            Self::Content => "Content",
            Self::Style => "Style",
            Self::Actions => "Actions",
            Self::Page => "Page",
            Self::Data => "Data",
            Self::Dialogs => "Dialogs",
        }
    }

    pub fn of(subject: &Subject) -> [Self; 3] {
        match subject {
            Subject::Page => [Self::Page, Self::Data, Self::Dialogs],
            Subject::Node(_) => [Self::Content, Self::Style, Self::Actions],
        }
    }
}

/// An entry of a choice: the value it stores and its title. Null stands for the default.
pub type Entry = (Value, String);

/// How a setting is edited.
#[derive(Clone, Debug, PartialEq)]
pub enum Control {
    Line,
    Area,
    /// Any JSON, as text.
    Json,
    Number,
    /// Text that may also be a number, true, false or a list.
    Loose,
    /// Names between commas.
    Names,
    /// A line with values to pick from.
    Suggest(Vec<Entry>),
    Choice(Vec<Entry>),
    /// A choice whose entries replace the whole object, told apart by its `type`.
    Variant(Vec<Entry>),
    /// A workflow, stored as its namespace and name.
    Workflow(Vec<Entry>),
    /// The number of columns at one page size.
    Columns(Breakpoint),
    Toggle,
    /// Whether a list holds this value.
    Member(Value),
}

impl Control {
    /// Whether it is edited by typing, so edits come one letter at a time.
    pub fn is_typed(&self) -> bool {
        matches!(
            self,
            Self::Line | Self::Area | Self::Json | Self::Number | Self::Loose | Self::Names | Self::Suggest(_)
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    Heading(String),
    Setting { key: String, label: String, control: Control },
    /// Adds `item` to the list at `key`.
    Add { key: String, label: String, item: Value },
    /// Takes the item at `key` out of its list.
    Remove { key: String, label: String },
    Note(String),
}

/// What the settings offer to choose from.
#[derive(Clone, Copy, Default)]
pub struct Offers<'a> {
    pub workflows: &'a [WorkflowSummary],
    /// What the page's data sources have loaded, by source. The fields of its rows are offered.
    pub samples: Option<&'a HashMap<Text, Arc<Value>>>,
    pub widgets: Option<&'a WidgetRegistry>,
}

/// How many rows are looked at for their fields. A field may be missing from the first ones.
const SAMPLED: usize = 20;

/// The repeater around a node, whose rows the node reads as `item`.
fn repeater_of<'a>(page: &'a PageDocument, id: &NodeId) -> Option<&'a Arc<Node>> {
    let ancestors = page.ancestors(id);
    ancestors.iter().rev().filter_map(|id| page.node(id)).find(|node| matches!(node.kind, NodeKind::Repeater(_)))
}

/// The first rows a node shows, from what the page has loaded.
fn sample_rows(page: &PageDocument, node: &Node, samples: &HashMap<Text, Arc<Value>>) -> Vec<Value> {
    let Some(binding) = node.kind.rows() else { return Vec::new() };
    let around = (binding.scope() == Scope::Item).then(|| repeater_of(page, &node.id)).flatten();
    let item = around.and_then(|repeater| sample_rows(page, repeater, samples).into_iter().next());
    let scopes = Scopes { item: item.as_ref(), state: Some(&page.state), data: Some(samples), ..Scopes::default() };
    let rows = binding.resolve(&scopes);
    rows.as_deref().and_then(rows_of).into_iter().flatten().take(SAMPLED).cloned().collect()
}

/// The fields rows have, in the order they first appear. What is in an object is offered by its path.
fn fields_in(rows: &[Value]) -> Vec<Entry> {
    fn add(prefix: &str, row: &Value, fields: &mut Vec<Entry>) {
        for (key, value) in row.as_object().into_iter().flatten() {
            let path = if prefix.is_empty() { key.clone() } else { format!("{prefix}.{key}") };
            // A key with a dot in it cannot be told from a path.
            if key.contains('.') || fields.iter().any(|(known, _)| *known == *path) {
                continue;
            }
            match value {
                Value::Object(inner) if !inner.is_empty() => add(&path, value, fields),
                _ => fields.push((path.clone().into(), title_of(&path))),
            }
        }
    }
    let mut fields = Vec::new();
    rows.iter().for_each(|row| add("", row, &mut fields));
    fields
}

/// `finished_on` as `Finished on`.
fn title_of(path: &str) -> String {
    let words = path.replace(['_', '-', '.'], " ");
    let mut letters = words.trim().chars();
    letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

/// The data sources whose rows decide what the settings of a subject offer.
pub fn sources_of<'a>(page: &'a PageDocument, subject: &Subject) -> Vec<&'a Text> {
    let Subject::Node(id) = subject else { return Vec::new() };
    let mut sources = Vec::new();
    let mut at = page.node(id);
    while let Some(rows) = at.and_then(|node| node.kind.rows()) {
        sources.extend(rows.source_id());
        at = at.filter(|_| rows.scope() == Scope::Item).and_then(|node| repeater_of(page, &node.id));
    }
    sources
}

/// Whether the settings of a subject are the same on two versions of a page, so that an edit to
/// something else needs no work. This only compares: nothing is written as JSON.
pub fn same_settings(before: &PageDocument, after: &PageDocument, subject: &Subject) -> bool {
    // What every subject can refer to by name.
    let overlays = before.overlays.len() == after.overlays.len()
        && before.overlays.iter().zip(&after.overlays).all(|(a, b)| a.id == b.id && a.kind == b.kind && a.title == b.title);
    if !overlays || before.data != after.data || before.params != after.params || before.state != after.state {
        return false;
    }
    let Subject::Node(id) = subject else {
        return before.name == after.name && before.host.get("visibility") == after.host.get("visibility");
    };
    let (Some(a), Some(b)) = (before.node(id), after.node(id)) else { return false };
    // An edit inside the node makes a new node, but its own settings stay.
    let own = Arc::ptr_eq(a, b)
        || a.name == b.name && a.visible_when == b.visible_when && a.style == b.style && a.kind == b.kind;
    // Where it is decides whether it can move, and which rows it reads.
    let siblings = |page: &PageDocument| {
        let place = page.place_of(id)?;
        let count = page.node(&place.parent)?.children.len();
        Some((place, count))
    };
    let rows = |page: &PageDocument| repeater_of(page, id).map(|repeater| (repeater.id.clone(), repeater.kind.rows().cloned()));
    own && siblings(before) == siblings(after) && rows(before) == rows(after)
}

struct Rows<'a> {
    rows: Vec<Row>,
    page: &'a PageDocument,
    offers: Offers<'a>,
    json: Value,
}

macro_rules! entries {
    ($kind:ty) => {
        <$kind>::ALL.iter().map(|token| (Value::from(token.name()), spell(token.name()))).collect::<Vec<Entry>>()
    };
}

/// `text_2xl` as `2xl`, `muted_foreground` as `Muted foreground`.
fn spell(name: &str) -> String {
    let name = ["text_", "rounded_"].iter().find_map(|prefix| name.strip_prefix(prefix)).unwrap_or(name);
    let mut text = name.replace('_', " ");
    if let Some(first) = text.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    text
}

fn or_default(entries: Vec<Entry>, default: &str) -> Vec<Entry> {
    std::iter::once((Value::Null, default.to_owned())).chain(entries).collect()
}

fn spaces() -> Vec<Entry> {
    or_default(Space::STEPS.iter().map(|step| (Value::from(*step), step.to_string())).collect(), "Default")
}

/// The JSON the settings of a subject point into.
pub fn settings(page: &PageDocument, subject: &Subject) -> Option<Value> {
    match subject {
        Subject::Node(id) => {
            let mut json = Node { children: Vec::new(), ..(**page.node(id)?).clone() }.to_json();
            if let Some(map) = json.as_object_mut() {
                map.remove("id");
                map.remove("component");
                map.entry("props").or_insert_with(|| json!({}));
            }
            Some(json)
        }
        Subject::Page => {
            let mut json = json!({
                "name": page.name.as_str(),
                "visibility": page.host.get("visibility").cloned().unwrap_or_default(),
                "params": serde_json::to_value(&page.params).unwrap_or_default(),
                "data": serde_json::to_value(&page.data).unwrap_or_default(),
                "state": page.state,
            });
            json["overlays"] = page
                .overlays
                .iter()
                .map(|overlay| json!({ "id": overlay.id.as_str(), "kind": overlay.kind.name(), "title": overlay.title.source().as_str() }))
                .collect();
            Some(json)
        }
    }
}

/// The settings of a tab.
pub fn rows(page: &PageDocument, subject: &Subject, tab: Tab, offers: Offers) -> Vec<Row> {
    let Some(json) = settings(page, subject) else { return Vec::new() };
    let mut rows = Rows { rows: Vec::new(), page, offers, json };
    match (subject, tab) {
        (Subject::Page, Tab::Data) => rows.data(),
        (Subject::Page, Tab::Dialogs) => rows.dialogs(),
        (Subject::Page, _) => rows.page(),
        (Subject::Node(id), tab) => {
            let Some(node) = page.node(id) else { return Vec::new() };
            match tab {
                Tab::Style => rows.style(node),
                Tab::Actions => rows.actions(node),
                _ => rows.content(node),
            }
        }
    }
    rows.rows
}

/// The icons offered for components. Any other icon of GPUI Kit can be typed.
const ICONS: &[&str] = &[
    "plus", "check", "x", "search", "star", "heart", "bell", "book-open", "calendar", "clock", "user", "users", "settings",
    "file-text", "folder", "globe", "info", "triangle-alert", "circle-check", "refresh-cw", "square-pen", "trash", "eye",
    "chart-pie", "arrow-right", "external-link",
];

impl Rows<'_> {
    fn heading(&mut self, title: impl Into<String>) {
        self.rows.push(Row::Heading(title.into()));
    }

    fn note(&mut self, text: impl Into<String>) {
        self.rows.push(Row::Note(text.into()));
    }

    fn setting(&mut self, key: impl Into<String>, label: impl Into<String>, control: Control) {
        self.rows.push(Row::Setting { key: key.into(), label: label.into(), control });
    }

    fn prop(&mut self, name: &str, label: &str, control: Control) {
        self.setting(format!("/props/{name}"), label, control);
    }

    fn icon(&mut self, key: impl Into<String>) {
        let icons = ICONS.iter().map(|name| (Value::from(*name), spell(&name.replace('-', "_")))).collect();
        self.setting(key, "Icon", Control::Suggest(icons));
    }

    fn count(&self, key: &str) -> usize {
        self.json.pointer(key).and_then(Value::as_array).map_or(0, Vec::len)
    }

    fn at(&self, key: &str) -> &Value {
        self.json.pointer(key).unwrap_or(&Value::Null)
    }

    /// The data sources, as expressions for something that shows rows.
    fn sources(&self) -> Vec<Entry> {
        self.page.data.iter().map(|source| (format!("{{{{ data.{} }}}}", source.id).into(), source.id.to_string())).collect()
    }

    fn row_source(&mut self) {
        let sources = self.sources();
        if sources.is_empty() {
            self.note("Add a data source in the page’s Data tab first.");
        }
        self.prop("rows", "Rows", Control::Suggest(sources));
    }

    /// The fields of the rows a node shows, as far as they are loaded.
    fn fields_of(&self, node: &Node) -> Vec<Entry> {
        self.offers.samples.map(|samples| fields_in(&sample_rows(self.page, node, samples))).unwrap_or_default()
    }

    /// The expressions that work in this place.
    fn values(&mut self, node: &Node) {
        let mut values: Vec<String> = self.page.data.iter().map(|source| format!("data.{}", source.id)).collect();
        values.extend(self.page.params.iter().map(|param| format!("params.{}", param.name)));
        values.extend(self.page.state.keys().map(|key| format!("state.{key}")));
        let repeated = repeater_of(self.page, &node.id).is_some();
        if repeated || node.kind.rows().is_some() && node.kind.control().is_none() && node.kind.chart().is_none() {
            values.push("item.<field>".into());
        }
        if !values.is_empty() {
            let list: Vec<String> = values.iter().map(|value| format!("{{{{ {value} }}}}")).collect();
            self.note(format!("Text can hold values: {}", list.join(", ")));
        }
    }

    // The page.

    fn page(&mut self) {
        self.setting("/name", "Title", Control::Line);
        self.setting("/visibility", "Public", Control::Member("public".into()));
        self.note("A public page can be viewed without signing in. Its buttons and forms still need a sign-in.");
        self.heading("Address");
        for index in 0..self.count("/params") {
            self.setting(format!("/params/{index}/name"), "Parameter", Control::Line);
            self.setting(format!("/params/{index}/default"), "Value while editing", Control::Line);
            self.rows.push(Row::Remove { key: format!("/params/{index}"), label: "Remove parameter".into() });
        }
        let next = self.count("/params") + 1;
        self.rows.push(Row::Add { key: "/params".into(), label: "Add parameter".into(), item: json!({ "name": format!("param{next}") }) });
        self.heading("State");
        self.setting("/state", "Starting values (JSON)", Control::Json);
    }

    fn data(&mut self) {
        self.note("Data loads when the page opens. Text, charts and tables read it by name.");
        for index in 0..self.count("/data") {
            let key = format!("/data/{index}");
            let source = self.at(&key).clone();
            let id = source["id"].as_str().unwrap_or_default();
            self.heading(if id.is_empty() { "Data source" } else { id });
            self.setting(format!("{key}/id"), "Name", Control::Line);
            let kinds = vec![
                (json!({ "type": "workflow", "workflow": { "name": "" } }), "Workflow".to_owned()),
                (json!({ "type": "static", "value": [] }), "Fixed values".to_owned()),
            ];
            self.setting(key.clone(), "Kind", Control::Variant(kinds));
            match source["type"].as_str() {
                Some("workflow") => {
                    self.workflow(&format!("{key}/workflow"), true);
                    self.input(&format!("{key}/input"), &source["workflow"]);
                    self.setting(format!("{key}/select"), "Part of the output", Control::Line);
                }
                _ => self.setting(format!("{key}/value"), "Values (JSON)", Control::Json),
            }
            self.rows.push(Row::Remove { key, label: "Remove data source".into() });
        }
        let id = (1..).map(|number| format!("source{number}")).find(|id| self.page.source(id).is_none()).unwrap_or_default();
        self.rows.push(Row::Add {
            key: "/data".into(),
            label: "Add data source".into(),
            item: json!({ "id": id, "type": "workflow", "workflow": { "name": "" } }),
        });
    }

    fn dialogs(&mut self) {
        self.note("A button or a table row opens a dialog or sheet. Select one in Layers to edit what is in it.");
        for index in 0..self.count("/overlays") {
            let key = format!("/overlays/{index}");
            let title = self.at(&format!("{key}/title")).as_str().unwrap_or_default().to_owned();
            self.heading(if title.is_empty() { "Dialog".into() } else { title });
            self.setting(format!("{key}/title"), "Title", Control::Line);
            self.setting(format!("{key}/kind"), "Kind", Control::Choice(entries!(OverlayKind)));
            self.rows.push(Row::Remove { key, label: "Remove dialog".into() });
        }
        let id = (1..).map(|number| format!("dialog-{number}")).find(|id| self.page.overlay(id).is_none()).unwrap_or_default();
        self.rows.push(Row::Add {
            key: "/overlays".into(),
            label: "Add dialog".into(),
            item: json!({ "id": id, "kind": "dialog", "title": "Dialog" }),
        });
    }

    // Workflows and actions.

    fn workflow(&mut self, key: &str, loads: bool) {
        let chosen = workflow_name(self.at(key));
        let mut names: Vec<Entry> = Vec::new();
        for workflow in self.offers.workflows.iter().filter(|workflow| !loads || workflow.loads) {
            let value = Value::from(format!("{}/{}", workflow.namespace, workflow.name));
            if !names.iter().any(|(known, _)| *known == value) {
                names.push((value, workflow.title.clone()));
            }
        }
        // One that is not installed any more stays visible, so nobody replaces it by accident.
        if !chosen.is_empty() && !names.iter().any(|(value, _)| *value == *chosen) {
            names.push((chosen.clone().into(), format!("{chosen} (not available)")));
        }
        names.insert(0, ("".into(), "Choose a workflow".to_owned()));
        self.setting(key, "Workflow", Control::Workflow(names));
    }

    /// The input of a workflow: a line for every input it says it takes, or JSON when it does not say.
    fn input(&mut self, key: &str, workflow: &Value) {
        let reference = serde_json::from_value(workflow.clone()).unwrap_or_default();
        let schema = WorkflowSummary::newest(self.offers.workflows, &reference).and_then(|found| found.input_schema.as_ref());
        let properties = schema.and_then(|schema| schema["properties"].as_object()).cloned().unwrap_or_default();
        let given = self.at(key).clone();
        if properties.is_empty() || !(given.is_null() || given.is_object()) {
            return self.setting(key, "Input (JSON)", Control::Json);
        }
        let required: Vec<&str> =
            schema.and_then(|schema| schema["required"].as_array()).into_iter().flatten().filter_map(Value::as_str).collect();
        let extra: Vec<String> =
            given.as_object().into_iter().flat_map(Map::keys).filter(|name| !properties.contains_key(*name)).cloned().collect();
        for (name, about) in &properties {
            let label = about["title"].as_str().unwrap_or(name);
            let label = if required.contains(&name.as_str()) { format!("{label} (required)") } else { label.to_owned() };
            self.setting(format!("{key}/{}", escape(name)), label, Control::Loose);
        }
        for name in extra {
            self.setting(format!("{key}/{}", escape(&name)), name, Control::Loose);
        }
    }

    fn action(&mut self, key: &str, label: &str) {
        let overlay = self.page.overlays.first().map(|overlay| overlay.id.to_string()).unwrap_or_default();
        let kinds = vec![
            (Value::Null, "Do nothing".to_owned()),
            (json!({ "type": "workflow", "workflow": { "name": "" } }), "Run a workflow".to_owned()),
            (json!({ "type": "open", "overlay": overlay }), "Open a dialog".to_owned()),
            (json!({ "type": "close" }), "Close the dialog".to_owned()),
            (json!({ "type": "navigate", "to": "/" }), "Go to a page".to_owned()),
            (json!({ "type": "setState", "key": "", "value": "" }), "Set a state value".to_owned()),
            (json!({ "type": "refresh" }), "Load data again".to_owned()),
        ];
        self.setting(key, label, Control::Variant(kinds));
        let action = self.at(key).clone();
        match action["type"].as_str() {
            Some("workflow") => {
                self.workflow(&format!("{key}/workflow"), false);
                self.input(&format!("{key}/input"), &action["workflow"]);
                self.setting(format!("{key}/confirm"), "Ask first", Control::Line);
                self.effects(&format!("{key}/then"));
            }
            Some("open") => {
                let overlays = self.page.overlays.iter().map(|overlay| {
                    let title = overlay.title.source();
                    (overlay.id.as_str().into(), if title.is_empty() { overlay.id.to_string() } else { title.to_string() })
                });
                let overlays = std::iter::once(("".into(), "Choose a dialog".to_owned())).chain(overlays).collect();
                self.setting(format!("{key}/overlay"), "Dialog", Control::Choice(overlays));
            }
            _ => self.step(key, &action),
        }
    }

    /// The settings actions and what follows them have in common.
    fn step(&mut self, key: &str, step: &Value) {
        match step["type"].as_str() {
            Some("navigate") => self.setting(format!("{key}/to"), "Address", Control::Line),
            Some("setState") => {
                let names = self.page.state.keys().map(|name| (name.as_str().into(), name.clone())).collect();
                self.setting(format!("{key}/key"), "State", Control::Suggest(names));
                self.setting(format!("{key}/value"), "Value", Control::Loose);
            }
            Some("refresh") => self.setting(format!("{key}/sources"), "Data (all when empty)", Control::Names),
            Some("notify") => {
                self.setting(format!("{key}/message"), "Message", Control::Line);
                self.setting(format!("{key}/tone"), "Tone", Control::Choice(entries!(Tone)));
            }
            Some("showOutput") => self.setting(format!("{key}/title"), "Title", Control::Line),
            _ => {}
        }
    }

    fn effects(&mut self, key: &str) {
        let kinds = vec![
            (json!({ "type": "refresh" }), "Load data again".to_owned()),
            (json!({ "type": "notify", "message": "Saved", "tone": "success" }), "Show a message".to_owned()),
            (json!({ "type": "close" }), "Close the dialog".to_owned()),
            (json!({ "type": "showOutput" }), "Show the output".to_owned()),
            (json!({ "type": "navigate", "to": "/" }), "Go to a page".to_owned()),
            (json!({ "type": "setState", "key": "", "value": "" }), "Set a state value".to_owned()),
            (json!({ "type": "resetForm" }), "Reset the form".to_owned()),
        ];
        for index in 0..self.count(key) {
            let key = format!("{key}/{index}");
            let step = self.at(&key).clone();
            self.setting(key.clone(), if index == 0 { "When it succeeds" } else { "Then" }, Control::Variant(kinds.clone()));
            self.step(&key, &step);
            self.rows.push(Row::Remove { key, label: "Remove step".into() });
        }
        self.rows.push(Row::Add { key: key.into(), label: "Add step after success".into(), item: json!({ "type": "refresh" }) });
    }

    fn actions(&mut self, node: &Node) {
        match &node.kind {
            NodeKind::Button(_) => self.action("/props/onClick", "When pressed"),
            NodeKind::Form(_) => self.action("/props/onSubmit", "When submitted"),
            NodeKind::List(_) => self.action("/props/onClick", "When a row is pressed"),
            NodeKind::DataTable(_) => {
                self.action("/props/onRowClick", "When a row is pressed");
                self.buttons("/props/toolbar", "Toolbar button", "Add toolbar button");
                self.buttons("/props/rowActions", "Row button", "Add row button");
                self.note("One row button shows in the row. More of them go in its … menu, apart from the primary one.");
                self.buttons("/props/bulkActions", "Bulk action", "Add bulk action");
                self.note("{{ item.rows }} holds the selected rows, and {{ item.count }} how many there are.");
            }
            NodeKind::Widget(props) => {
                let template = self.offers.widgets.and_then(|widgets| widgets.get(&props.name)).cloned();
                let actions: Vec<_> = template
                    .iter()
                    .flat_map(|template| &template.inputs)
                    .filter(|input| input.kind == InputType::Action)
                    .map(|input| (input.name.clone(), if input.label.is_empty() { input.name.clone() } else { input.label.clone() }))
                    .collect();
                if actions.is_empty() {
                    self.note("This widget has no actions.");
                }
                for (name, label) in actions {
                    self.action(&format!("/props/inputs/{}", escape(&name)), &label);
                }
            }
            kind if kind.control().is_some() => {
                self.action("/props/onChange", "When changed");
                self.note("{{ value }} is the new value.");
            }
            _ => self.note("This component does nothing when it is used. Buttons, forms, tables, lists and fields can run workflows."),
        }
    }

    fn buttons(&mut self, key: &str, one: &str, add: &str) {
        for index in 0..self.count(key) {
            let key = format!("{key}/{index}");
            self.heading(format!("{one} {}", index + 1));
            self.setting(format!("{key}/label"), "Label", Control::Line);
            self.icon(format!("{key}/icon"));
            self.setting(format!("{key}/look"), "Look", Control::Choice(or_default(entries!(ButtonLook), "Default")));
            self.action(&format!("{key}/onClick"), "When pressed");
            self.rows.push(Row::Remove { key, label: format!("Remove {}", one.to_lowercase()) });
        }
        self.rows.push(Row::Add { key: key.into(), label: add.into(), item: json!({ "label": "Button" }) });
    }

    // Content.

    fn content(&mut self, node: &Node) {
        match &node.kind {
            NodeKind::VFlex(_) | NodeKind::HFlex(_) | NodeKind::Accordion(_) | NodeKind::Slot(_) => {
                self.note("Add components inside it from the palette. The Style tab sets how they are placed.");
            }
            NodeKind::Grid(_) => self.columns(),
            NodeKind::GroupBox(_) => {
                self.prop("title", "Title", Control::Line);
                self.prop("look", "Look", Control::Choice(entries!(BoxLook)));
            }
            NodeKind::Tabs(_) => self.prop("look", "Look", Control::Choice(entries!(TabsLook))),
            NodeKind::Tab(_) => {
                self.prop("title", "Title", Control::Line);
                self.icon("/props/icon");
            }
            NodeKind::AccordionItem(_) | NodeKind::Collapsible(_) => {
                self.prop("title", "Title", Control::Line);
                self.prop("open", "Open at first", Control::Toggle);
            }
            NodeKind::Resizable(_) => self.prop("direction", "Direction", Control::Choice(entries!(Direction))),
            NodeKind::Divider(_) => {
                self.prop("label", "Label", Control::Line);
                self.prop("direction", "Direction", Control::Choice(entries!(Direction)));
            }
            NodeKind::Spacer(_) => {
                let mut sizes = spaces();
                sizes[0].1 = "The room that is left".into();
                self.prop("size", "Size", Control::Choice(sizes));
            }
            NodeKind::Heading(_) | NodeKind::Label(_) => self.prop("text", "Text", Control::Area),
            NodeKind::TextView(_) => {
                self.prop("text", "Text", Control::Area);
                self.prop("format", "Format", Control::Choice(entries!(TextFormat)));
            }
            NodeKind::Image(_) => {
                self.prop("src", "Address", Control::Line);
                self.prop("alt", "Description", Control::Line);
                self.prop("caption", "Caption", Control::Line);
                self.prop("fit", "Fit", Control::Choice(entries!(Fit)));
            }
            NodeKind::Icon(_) => self.icon("/props/name"),
            NodeKind::Badge(_) => {
                self.prop("count", "Count", Control::Loose);
                self.prop("dot", "Only a dot", Control::Toggle);
            }
            NodeKind::Tag(_) => {
                self.prop("text", "Text", Control::Line);
                self.prop("tone", "Tone", Control::Choice(entries!(Tone)));
                self.prop("outline", "Outline", Control::Toggle);
            }
            NodeKind::Marker(_) => {
                self.prop("text", "Text", Control::Line);
                self.icon("/props/icon");
                self.prop("look", "Look", Control::Choice(entries!(MarkerLook)));
            }
            NodeKind::Alert(_) => {
                self.prop("title", "Title", Control::Line);
                self.prop("text", "Text", Control::Area);
                self.prop("tone", "Tone", Control::Choice(entries!(Tone)));
            }
            NodeKind::Progress(_) | NodeKind::ProgressCircle(_) => {
                self.prop("label", "Label", Control::Line);
                self.prop("value", "Value (0 to 100)", Control::Loose);
            }
            NodeKind::DescriptionList(_) => {
                self.prop("columns", "Columns", Control::Number);
                for index in 0..self.count("/props/items") {
                    self.setting(format!("/props/items/{index}/label"), "Label", Control::Line);
                    self.setting(format!("/props/items/{index}/value"), "Value", Control::Line);
                    self.rows.push(Row::Remove { key: format!("/props/items/{index}"), label: "Remove detail".into() });
                }
                self.rows.push(Row::Add {
                    key: "/props/items".into(),
                    label: "Add detail".into(),
                    item: json!({ "label": "Label", "value": "" }),
                });
            }
            NodeKind::Stat(_) => {
                self.prop("label", "Label", Control::Line);
                self.prop("value", "Value", Control::Line);
                self.prop("hint", "Hint", Control::Line);
                self.icon("/props/icon");
                self.prop("tone", "Hint tone", Control::Choice(entries!(Tone)));
            }
            NodeKind::DataTable(props) => {
                self.prop("title", "Title", Control::Line);
                self.row_source();
                let fields = self.fields_of(node);
                self.prop("searchable", "Show search", Control::Toggle);
                self.prop("selectable", "Rows can be selected", Control::Toggle);
                self.setting("/props/rowKey".to_owned(), "Field that tells rows apart", Control::Suggest(fields.clone()));
                self.prop("empty", "Text when empty", Control::Line);
                for index in 0..props.columns.len() {
                    let key = format!("/props/columns/{index}");
                    self.heading(format!("Column {}", index + 1));
                    self.setting(format!("{key}/field"), "Field", Control::Suggest(fields.clone()));
                    self.setting(format!("{key}/label"), "Column title", Control::Line);
                    self.setting(format!("{key}/format"), "Format", Control::Choice(entries!(ColumnFormat)));
                    self.setting(format!("{key}/width"), "Column width", Control::Choice(or_default(entries!(Width), "Default")));
                    self.setting(format!("{key}/sortable"), "Can be sorted", Control::Toggle);
                    self.rows.push(Row::Remove { key, label: "Remove column".into() });
                }
                // The next field that is not shown yet.
                let used: Vec<&str> = props.columns.iter().map(|column| column.field.as_str()).collect();
                let next = fields.iter().find(|(field, _)| field.as_str().is_some_and(|field| !used.contains(&field)));
                let item = next.map_or(json!({ "field": "name" }), |(field, label)| json!({ "field": field, "label": label }));
                self.rows.push(Row::Add { key: "/props/columns".into(), label: "Add column".into(), item });
            }
            NodeKind::List(_) => {
                self.row_source();
                self.prop("title", "Row title", Control::Line);
                self.prop("description", "Row description", Control::Line);
                self.prop("searchable", "Show search", Control::Toggle);
                self.prop("empty", "Text when empty", Control::Line);
            }
            NodeKind::Repeater(_) => {
                self.row_source();
                self.columns();
                self.prop("empty", "Text when empty", Control::Line);
            }
            NodeKind::Form(_) => {
                self.prop("submit", "Submit button", Control::Line);
                self.prop("columns", "Columns", Control::Number);
            }
            NodeKind::Field(_) => {
                self.prop("label", "Label", Control::Line);
                self.prop("description", "Help", Control::Line);
                self.prop("wide", "Whole row", Control::Toggle);
            }
            NodeKind::Button(_) => {
                self.prop("label", "Label", Control::Line);
                self.icon("/props/icon");
                self.prop("look", "Look", Control::Choice(entries!(ButtonLook)));
                self.prop("disabled", "Disabled", Control::Toggle);
            }
            NodeKind::Widget(props) => match self.offers.widgets.and_then(|widgets| widgets.get(&props.name)).cloned() {
                None => self.note(format!("The widget “{}” is not installed.", props.name)),
                Some(template) => {
                    if !template.description.is_empty() {
                        self.note(template.description.to_string());
                    }
                    let sources = self.sources();
                    for input in template.inputs.iter().filter(|input| input.kind != InputType::Action) {
                        let label = if input.label.is_empty() { &input.name } else { &input.label };
                        let control = match input.kind {
                            InputType::Rows => Control::Suggest(sources.clone()),
                            InputType::Boolean => Control::Toggle,
                            InputType::Number => Control::Loose,
                            _ => Control::Line,
                        };
                        self.prop(&format!("inputs/{}", escape(&input.name)), label, control);
                    }
                }
            },
            kind if kind.chart().is_some() => self.chart(node),
            _ => self.form_control(node),
        }
        self.values(node);
        self.heading("Shown when");
        self.setting("/visibleWhen/value", "Value", Control::Line);
        if node.visible_when.is_some() {
            self.setting("/visibleWhen/equals", "Equals (any value when empty)", Control::Loose);
            self.setting("/visibleWhen/not", "The opposite", Control::Toggle);
        }
        self.setting("/name", "Name in Layers", Control::Line);
    }

    fn columns(&mut self) {
        for (size, label) in [
            (Breakpoint::Expanded, "Columns"),
            (Breakpoint::Medium, "Columns on a medium page"),
            (Breakpoint::Compact, "Columns on a compact page"),
        ] {
            self.prop("columns", label, Control::Columns(size));
        }
    }

    fn chart(&mut self, node: &Node) {
        let Some(chart) = node.kind.chart() else { return };
        self.prop("title", "Title", Control::Line);
        self.row_source();
        let fields = self.fields_of(node);
        self.prop("x", "Category field", Control::Suggest(fields.clone()));
        for index in 0..chart.series.len() {
            let key = format!("/props/series/{index}");
            self.heading(format!("Series {}", index + 1));
            self.setting(format!("{key}/field"), "Value field", Control::Suggest(fields.clone()));
            self.setting(format!("{key}/label"), "Series title", Control::Line);
            self.setting(format!("{key}/color"), "Color", Control::Choice(or_default(entries!(ChartColor), "Next in the palette")));
            self.rows.push(Row::Remove { key, label: "Remove series".into() });
        }
        let one = matches!(node.kind, NodeKind::PieChart(_)) && !chart.series.is_empty();
        if !one {
            self.rows.push(Row::Add { key: "/props/series".into(), label: "Add series".into(), item: json!({ "field": "value" }) });
        }
        self.heading("Look");
        if matches!(node.kind, NodeKind::AreaChart(_) | NodeKind::LineChart(_)) {
            self.prop("curve", "Curve", Control::Choice(entries!(Curve)));
        }
        if matches!(node.kind, NodeKind::PieChart(_)) {
            self.prop("donut", "Hole in the middle", Control::Toggle);
        } else {
            self.prop("hideGrid", "Hide the grid", Control::Toggle);
        }
        self.prop("hideLegend", "Hide the legend", Control::Toggle);
        self.prop("empty", "Text when empty", Control::Line);
    }

    fn form_control(&mut self, node: &Node) {
        self.prop("name", "Name in the form", Control::Line);
        self.prop("label", "Label", Control::Line);
        let kind = &node.kind;
        let toggles = matches!(kind, NodeKind::Checkbox(_) | NodeKind::Switch(_));
        if !toggles && !matches!(kind, NodeKind::RadioGroup(_) | NodeKind::TimeField(_) | NodeKind::Slider(_)) {
            self.prop("placeholder", "Placeholder", Control::Line);
        }
        self.prop("default", "Starting value", Control::Loose);
        self.prop("required", "Required", Control::Toggle);
        if matches!(kind, NodeKind::NumberInput(_) | NodeKind::Slider(_)) {
            self.prop("min", "Lowest", Control::Number);
            self.prop("max", "Highest", Control::Number);
            self.prop("step", "Step", Control::Number);
        }
        if matches!(kind, NodeKind::Input(_) | NodeKind::Textarea(_)) {
            self.prop("minLength", "Shortest", Control::Number);
            self.prop("maxLength", "Longest", Control::Number);
        }
        if matches!(kind, NodeKind::Textarea(_)) {
            self.prop("lines", "Lines", Control::Number);
        }
        if matches!(kind, NodeKind::Select(_) | NodeKind::Combobox(_) | NodeKind::RadioGroup(_)) {
            self.heading("Options");
            let sources = self.sources();
            self.prop("optionRows", "Options from data", Control::Suggest(sources));
            if self.at("/props/optionRows").is_string() {
                let fields = self.fields_of(node);
                self.prop("optionValue", "Value field", Control::Suggest(fields.clone()));
                self.prop("optionLabel", "Title field", Control::Suggest(fields));
            } else {
                for index in 0..self.count("/props/options") {
                    self.setting(format!("/props/options/{index}/label"), "Option title", Control::Line);
                    self.setting(format!("/props/options/{index}/value"), "Option value", Control::Loose);
                    self.rows.push(Row::Remove { key: format!("/props/options/{index}"), label: "Remove option".into() });
                }
                let next = self.count("/props/options") + 1;
                self.rows.push(Row::Add {
                    key: "/props/options".into(),
                    label: "Add option".into(),
                    item: json!({ "value": format!("option{next}"), "label": format!("Option {next}") }),
                });
            }
        }
    }

    fn style(&mut self, node: &Node) {
        let mut token = |name: &str, label: &str, entries: Vec<Entry>| {
            self.rows.push(Row::Setting {
                key: format!("/style/{name}"),
                label: label.into(),
                control: Control::Choice(or_default(entries, "Default")),
            });
        };
        let holds = node.spec().accepts != gpui_kit_json::Accepts::Nothing;
        token("width", "Width", entries!(Width));
        token("height", "Height", entries!(Height));
        for (name, label) in [("p", "Padding"), ("px", "Side padding"), ("py", "Top and bottom padding")] {
            token(name, label, spaces().split_off(1));
        }
        if holds {
            token("gap", "Gap", spaces().split_off(1));
            token("items", "Align", entries!(Items));
            token("justify", "Distribute", entries!(Justify));
        }
        token("text", "Text size", entries!(TextSize));
        token("weight", "Text weight", entries!(Weight));
        token("align", "Text align", entries!(TextAlign));
        token("color", "Text color", entries!(ColorRole));
        token("background", "Background", entries!(ColorRole));
        token("rounded", "Corners", entries!(Rounded));
        self.setting("/style/border", "Border", Control::Toggle);
        self.setting("/style/flex_1", "Take the room that is left", Control::Toggle);
        if holds {
            self.setting("/style/wrap", "Wrap", Control::Toggle);
        }
        self.heading("Hide on");
        for size in Breakpoint::ALL {
            let label = format!("{} pages", spell(size.name()));
            self.setting("/style/hide_on", label, Control::Member(size.name().into()));
        }
    }
}

/// A name as part of a JSON pointer.
fn escape(name: &str) -> String {
    name.replace('~', "~0").replace('/', "~1")
}

fn workflow_name(reference: &Value) -> String {
    let part = |key: &str| reference[key].as_str().unwrap_or_default();
    if part("name").is_empty() { String::new() } else { format!("{}/{}", part("namespace"), part("name")) }
}

/// What a setting shows, as text. Toggles read `true` or `false`.
pub fn read(json: &Value, key: &str, control: &Control) -> String {
    let value = json.pointer(key).unwrap_or(&Value::Null);
    match control {
        Control::Json => {
            if value.is_null() { String::new() } else { serde_json::to_string_pretty(value).unwrap_or_default() }
        }
        Control::Names => {
            value.as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")
        }
        Control::Loose => match value {
            // Text that would read back as something else keeps its quotes.
            Value::String(text) if !matches!(loose(text), Value::String(_)) => value.to_string(),
            Value::Object(_) | Value::Array(_) => value.to_string(),
            value => display(value),
        },
        Control::Variant(entries) => {
            let position = entries.iter().position(|(entry, _)| entry["type"] == value["type"]);
            position.unwrap_or_default().to_string()
        }
        Control::Workflow(_) => workflow_name(value),
        Control::Columns(size) => {
            serde_json::from_value::<Columns>(value.clone()).unwrap_or_default().at(*size).to_string()
        }
        Control::Toggle => (value.as_bool() == Some(true)).to_string(),
        Control::Member(member) => {
            (value == member || value.as_array().is_some_and(|items| items.contains(member))).to_string()
        }
        _ => display(value),
    }
}

/// The entries a choice shows as `(text, title)`. The text is what [`read`] gives and [`write`] takes.
pub fn choices(control: &Control) -> Vec<(String, String)> {
    match control {
        Control::Choice(entries) | Control::Workflow(entries) | Control::Suggest(entries) => {
            entries.iter().map(|(value, title)| (display(value), title.clone())).collect()
        }
        Control::Variant(entries) => {
            entries.iter().enumerate().map(|(index, (_, title))| (index.to_string(), title.clone())).collect()
        }
        Control::Columns(_) => (1..=12).map(|count| (count.to_string(), count.to_string())).collect(),
        _ => Vec::new(),
    }
}

/// A typed value: a number, true, false, a list or an object when it reads as one, else text.
fn loose(text: &str) -> Value {
    match serde_json::from_str::<Value>(text) {
        Ok(value) if !value.is_null() => value,
        _ => Value::String(text.to_owned()),
    }
}

/// Puts a value at a pointer, or takes it out when it is null. Objects on the way are made.
fn put(json: &mut Value, key: &str, value: Value) {
    let Some((parent, last)) = key.rsplit_once('/') else { return };
    let last = last.replace("~1", "/").replace("~0", "~");
    if !value.is_null() {
        // Every step up to the last one, from the top.
        for (at, _) in parent.match_indices('/').skip(1).chain(std::iter::once((parent.len(), ""))) {
            if parent[..at].is_empty() {
                continue;
            }
            if json.pointer(&parent[..at]).is_none_or(Value::is_null) {
                put(json, &parent[..at], json!({}));
            }
        }
    }
    match json.pointer_mut(parent) {
        Some(Value::Object(map)) => {
            if value.is_null() {
                map.remove(&last);
            } else {
                map.insert(last, value);
            }
        }
        Some(Value::Array(items)) => {
            if let Some(item) = last.parse::<usize>().ok().and_then(|index| items.get_mut(index)) {
                *item = value;
            }
        }
        _ => {}
    }
}

/// Changes a setting to what was typed or chosen. The page is only changed when the result is valid.
pub fn write(page: &mut PageDocument, subject: &Subject, key: &str, control: &Control, text: &str) -> Result<(), String> {
    let mut json = settings(page, subject).ok_or("It is not on the page any more.")?;
    let now = json.pointer(key).cloned().unwrap_or_default();
    let value = match control {
        Control::Line | Control::Area | Control::Suggest(_) => {
            if text.is_empty() { Value::Null } else { text.into() }
        }
        Control::Json if text.trim().is_empty() => Value::Null,
        Control::Json => serde_json::from_str(text).map_err(|error| format!("This is not valid JSON: {error}."))?,
        Control::Loose if text.is_empty() => Value::Null,
        Control::Loose => loose(text),
        Control::Number if text.trim().is_empty() => Value::Null,
        Control::Number => {
            let number: f64 = text.trim().parse().ok().filter(|number: &f64| number.is_finite()).ok_or("Enter a number.")?;
            gpui_kit_json::binding::json_number(number)
        }
        Control::Names => {
            let names: Vec<&str> = text.split(',').map(str::trim).filter(|name| !name.is_empty()).collect();
            if names.is_empty() { Value::Null } else { json!(names) }
        }
        Control::Choice(entries) => {
            entries.iter().find(|(value, _)| display(value) == text).map(|(value, _)| value.clone()).unwrap_or_default()
        }
        Control::Variant(entries) => {
            let mut value = text.parse::<usize>().ok().and_then(|index| entries.get(index)).map(|(value, _)| value.clone()).unwrap_or_default();
            // A data source keeps its name when its kind changes.
            if let (Some(id), Some(map)) = (now.get("id"), value.as_object_mut()) {
                map.insert("id".into(), id.clone());
            }
            value
        }
        Control::Workflow(_) => {
            let (namespace, name) = text.rsplit_once('/').unwrap_or(("", text));
            if namespace.is_empty() { json!({ "name": name }) } else { json!({ "namespace": namespace, "name": name }) }
        }
        Control::Columns(size) => {
            let mut columns: Columns = serde_json::from_value(now).unwrap_or_default();
            let count = text.parse::<u8>().unwrap_or(1).clamp(1, 12);
            match size {
                // The other sizes follow the widest one until they are set.
                Breakpoint::Expanded if columns == Columns::up_to(columns.expanded) => columns = Columns::up_to(count),
                Breakpoint::Expanded => columns.expanded = count,
                Breakpoint::Medium => columns.medium = count,
                Breakpoint::Compact => columns.compact = count,
            }
            serde_json::to_value(columns).unwrap_or_default()
        }
        Control::Toggle => {
            if text == "true" { true.into() } else { Value::Null }
        }
        Control::Member(member) => match (key, text == "true") {
            ("/visibility", on) => if on { member.clone() } else { Value::Null },
            (_, on) => {
                let mut items = now.as_array().cloned().unwrap_or_default();
                items.retain(|item| item != member);
                if on {
                    items.push(member.clone());
                }
                if items.is_empty() { Value::Null } else { Value::Array(items) }
            }
        },
    };
    put(&mut json, key, value);
    apply(page, subject, json)
}

/// Adds an item to a list.
pub fn add(page: &mut PageDocument, subject: &Subject, key: &str, item: Value) -> Result<(), String> {
    let mut json = settings(page, subject).ok_or("It is not on the page any more.")?;
    let mut items = json.pointer(key).and_then(Value::as_array).cloned().unwrap_or_default();
    items.push(item);
    put(&mut json, key, Value::Array(items));
    apply(page, subject, json)
}

/// Takes the item a pointer names out of its list.
pub fn remove(page: &mut PageDocument, subject: &Subject, key: &str) -> Result<(), String> {
    let mut json = settings(page, subject).ok_or("It is not on the page any more.")?;
    let (list, index) = key.rsplit_once('/').and_then(|(list, index)| Some((list, index.parse::<usize>().ok()?))).ok_or("There is no such item.")?;
    if let Some(items) = json.pointer_mut(list).and_then(Value::as_array_mut) {
        if index < items.len() {
            items.remove(index);
        }
        if items.is_empty() {
            put(&mut json, list, Value::Null);
        }
    }
    apply(page, subject, json)
}

fn part<T: serde::de::DeserializeOwned + Default>(json: &mut Value, key: &str) -> Result<T, String> {
    match json[key].take() {
        Value::Null => Ok(T::default()),
        value => serde_json::from_value(value).map_err(|error| error.to_string()),
    }
}

fn apply(page: &mut PageDocument, subject: &Subject, mut json: Value) -> Result<(), String> {
    if let Subject::Node(id) = subject {
        let component = page.node(id).ok_or("It is not on the page any more.")?.kind.component();
        let props = json["props"].take();
        let condition = &mut json["visibleWhen"];
        // Without a value there is nothing to compare, so the rest of the condition goes too.
        if condition.get("value").is_none() {
            *condition = Value::Null;
        }
        let kind = NodeKind::from_parts(component, if props.is_null() { json!({}) } else { props })?;
        let visible_when = part::<Option<_>>(&mut json, "visibleWhen")?;
        let style = part(&mut json, "style")?;
        let name = json["name"].as_str().unwrap_or_default().into();
        page.edit_node(id, |node| {
            node.kind = kind;
            node.visible_when = visible_when;
            node.style = style;
            node.name = name;
        });
        return Ok(());
    }
    let (params, data, state) = (part(&mut json, "params")?, part(&mut json, "data")?, part(&mut json, "state")?);
    let mut overlays = Vec::new();
    for overlay in json["overlays"].as_array().into_iter().flatten() {
        let id = overlay["id"].as_str().unwrap_or_default();
        let title = gpui_kit_json::Template::parse(overlay["title"].as_str().unwrap_or_default()).map_err(|error| error.to_string())?;
        let kind = overlay["kind"].as_str().and_then(OverlayKind::from_name).unwrap_or(OverlayKind::Dialog);
        let root = match page.overlay(id) {
            Some(known) => known.root.clone(),
            None => Arc::new(page.starter("v_flex").ok_or("The dialog could not be made.")?),
        };
        overlays.push(gpui_kit_json::Overlay { id: id.into(), kind, title, root });
    }
    page.name = json["name"].as_str().unwrap_or_default().into();
    page.params = params;
    page.data = data;
    page.state = state;
    page.overlays = overlays;
    match json["visibility"].take() {
        Value::Null => page.host.remove("visibility"),
        value => page.host.insert("visibility".into(), value),
    };
    Ok(())
}

/// A new page, empty and in the typed format.
pub fn blank_page() -> PageDocument {
    let mut page = PageDocument::blank("core.page.pages.new-page", "New page");
    page.edit_node(&page.root.id.clone(), |root| root.style.gap = Space::new(6));
    for (key, value) in [("source", json!(pd::PAGE_TYPE)), ("type", json!("grid")), ("options", json!({ "showContent": false }))] {
        page.host.insert(key.into(), value);
    }
    page
}

/// The id a page gets from its title, before it is saved.
pub fn page_id(title: &str) -> String {
    format!("{}.pages.{}", pd::PAGE_TYPE, pd::page_slug(title))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit_json::COMPONENTS;

    fn page() -> PageDocument {
        PageDocument::from_json(json!({
            "schemaVersion": 2, "id": "p", "name": "Books", "source": "core.page",
            "data": [{ "id": "books", "type": "workflow", "workflow": { "namespace": "shop", "name": "books" } }],
            "root": { "id": "root", "component": "v_flex", "children": [
                { "id": "title", "component": "heading", "props": { "text": "Books" } },
                { "id": "table", "component": "DataTable", "props": { "rows": "{{ data.books }}" } },
                { "id": "go", "component": "Button", "props": { "label": "Go" } },
                { "id": "grid", "component": "grid" },
            ] },
        }))
        .unwrap()
    }

    fn workflows() -> Vec<WorkflowSummary> {
        vec![serde_json::from_value(json!({
            "id": 1, "title": "Add a book", "namespace": "shop", "name": "add", "version": "1.0.0", "loads": false,
            "inputSchema": { "properties": { "title": { "title": "Title" }, "pages": {} }, "required": ["title"] },
        }))
        .unwrap()]
    }

    fn node(id: &str) -> Subject {
        Subject::Node(id.into())
    }

    fn setting(rows: &[Row], wanted: &str) -> Option<(String, Control)> {
        rows.iter().find_map(|row| match row {
            Row::Setting { key, label, control } if label == wanted => Some((key.clone(), control.clone())),
            _ => None,
        })
    }

    /// Changes a setting by its label, as the inspector does.
    fn change(page: &mut PageDocument, subject: &Subject, tab: Tab, label: &str, text: &str) -> Result<(), String> {
        let workflows = workflows();
        let shown = rows(page, subject, tab, Offers { workflows: &workflows, ..Offers::default() });
        let (key, control) = setting(&shown, label).unwrap_or_else(|| panic!("no setting “{label}” in {shown:?}"));
        write(page, subject, &key, &control, text)?;
        let now = read(&settings(page, subject).unwrap(), &key, &control);
        assert_eq!(now, text, "“{label}” should show what was entered");
        Ok(())
    }

    #[test]
    fn an_edit_only_touches_its_node() {
        let mut page = page();
        let before = page.clone();
        change(&mut page, &node("title"), Tab::Content, "Text", "All books").unwrap();
        change(&mut page, &node("title"), Tab::Style, "Text size", "text_3xl").unwrap();
        assert_eq!(page.node(&"title".into()).unwrap().to_json()["props"], json!({ "text": "All books" }));
        let table = "table".into();
        assert!(Arc::ptr_eq(page.node(&table).unwrap(), before.node(&table).unwrap()));
        change(&mut page, &node("title"), Tab::Style, "Text size", "").unwrap();
        assert_eq!(page.node(&"title".into()).unwrap().to_json().get("style"), None, "the default is not stored");
    }

    #[test]
    fn a_button_is_bound_to_a_workflow_and_its_inputs() {
        let mut page = page();
        let go = node("go");
        change(&mut page, &go, Tab::Actions, "When pressed", "1").unwrap();
        change(&mut page, &go, Tab::Actions, "Workflow", "shop/add").unwrap();
        change(&mut page, &go, Tab::Actions, "Title (required)", "{{ form.title }}").unwrap();
        change(&mut page, &go, Tab::Actions, "pages", "12").unwrap();
        change(&mut page, &go, Tab::Actions, "Ask first", "Sure?").unwrap();
        add(&mut page, &go, "/props/onClick/then", json!({ "type": "refresh" })).unwrap();
        change(&mut page, &go, Tab::Actions, "Data (all when empty)", "books").unwrap();
        assert_eq!(
            page.node(&"go".into()).unwrap().to_json()["props"]["onClick"],
            json!({
                "type": "workflow", "workflow": { "namespace": "shop", "name": "add" },
                "input": { "title": "{{ form.title }}", "pages": 12 }, "confirm": "Sure?",
                "then": [{ "type": "refresh", "sources": ["books"] }],
            })
        );
        assert_eq!(page.issues(), []);
        remove(&mut page, &go, "/props/onClick/then/0").unwrap();
        change(&mut page, &go, Tab::Actions, "When pressed", "0").unwrap();
        assert_eq!(page.node(&"go".into()).unwrap().to_json()["props"], json!({ "label": "Go" }));
    }

    #[test]
    fn a_workflow_that_is_gone_stays_visible() {
        let mut page = page();
        let action = json!({ "type": "workflow", "workflow": { "namespace": "old", "name": "gone" } });
        page.edit_node(&"go".into(), |node| node.kind = NodeKind::from_parts("Button", json!({ "onClick": action })).unwrap());
        let shown = rows(&page, &node("go"), Tab::Actions, Offers::default());
        let (_, control) = setting(&shown, "Workflow").unwrap();
        assert!(choices(&control).contains(&("old/gone".into(), "old/gone (not available)".into())));
    }

    #[test]
    fn a_mistake_is_refused_and_changes_nothing() {
        let mut page = page();
        let before = page.clone();
        assert!(change(&mut page, &node("title"), Tab::Content, "Text", "{{ nope }}").is_err());
        assert_eq!(change(&mut page, &Subject::Page, Tab::Page, "Starting values (JSON)", "{").unwrap_err().split(':').next(), Some("This is not valid JSON"));
        assert!(write(&mut page, &node("gone"), "/name", &Control::Line, "x").is_err());
        assert_eq!(write(&mut page, &node("table"), "/style/p", &Control::Number, "many"), Err("Enter a number.".into()));
        assert_eq!(page, before);
    }

    fn suggested(page: &PageDocument, id: &str, label: &str, samples: &HashMap<Text, Arc<Value>>) -> Vec<String> {
        let shown = rows(page, &node(id), Tab::Content, Offers { samples: Some(samples), ..Offers::default() });
        let (_, control) = setting(&shown, label).unwrap_or_else(|| panic!("no setting “{label}” in {shown:?}"));
        choices(&control).into_iter().map(|(field, _)| field).collect()
    }

    /// The workflow can be anyone's: only what it returned counts.
    #[test]
    fn fields_come_from_the_rows_a_workflow_returned() {
        let mut page = page();
        for child in [
            json!({ "id": "chart", "component": "BarChart", "props": { "rows": "{{ data.books.shelf }}", "x": "", "series": [{ "field": "" }] } }),
            json!({ "id": "pick", "component": "Select", "props": { "name": "pick", "optionRows": "{{ data.books }}" } }),
            json!({ "id": "cards", "component": "Repeater", "props": { "rows": "{{ data.books }}" }, "children": [
                { "id": "loans", "component": "DataTable", "props": { "rows": "{{ item.loans }}", "columns": [{ "field": "" }] } },
            ] }),
        ] {
            let child = Arc::new(Node::from_json(child).unwrap());
            page.edit_node(&page.root.id.clone(), |root| root.children.push(child));
        }
        add(&mut page, &node("table"), "/props/columns", json!({ "field": "" })).unwrap();
        let nothing = HashMap::new();
        assert_eq!(suggested(&page, "table", "Field", &nothing), Vec::<String>::new(), "nothing is loaded yet");

        let output = json!({ "items": [
            { "title": "Dune", "stats": { "pages": 412 }, "loans": [{ "who": "Ada" }] },
            { "title": "Emma", "finished_on": "2026-01-02" },
        ], "shelf": [{ "room": "Attic", "books": 3 }] });
        let samples = HashMap::from([(Text::from("books"), Arc::new(output))]);
        let fields = |id: &str, label: &str| {
            let mut fields = suggested(&page, id, label, &samples);
            fields.sort();
            fields
        };
        let books = ["finished_on", "loans", "stats.pages", "title"];
        assert_eq!(fields("table", "Field"), books);
        assert_eq!(fields("pick", "Value field"), books);
        assert_eq!(fields("pick", "Title field"), books);
        assert_eq!(fields("chart", "Category field"), ["books", "room"]);
        assert_eq!(fields("chart", "Value field"), ["books", "room"]);
        assert_eq!(fields("loans", "Field"), ["who"], "a table on a card reads the row of the card");
        assert_eq!(sources_of(&page, &node("loans")), [&Text::from("books")]);
        assert_eq!(title_of("stats.finished_on"), "Stats finished on");
    }

    #[test]
    fn a_new_column_shows_the_next_field() {
        let mut page = page();
        let rows_loaded = Arc::new(json!([{ "author": "Herbert", "title": "Dune" }]));
        let samples = HashMap::from([(Text::from("books"), rows_loaded)]);
        for (expected, title) in [("author", "Author"), ("title", "Title")] {
            let shown = rows(&page, &node("table"), Tab::Content, Offers { samples: Some(&samples), ..Offers::default() });
            let item = shown.iter().find_map(|row| match row {
                Row::Add { key, item, .. } if key == "/props/columns" => Some(item.clone()),
                _ => None,
            });
            assert_eq!(item, Some(json!({ "field": expected, "label": title })));
            add(&mut page, &node("table"), "/props/columns", item.unwrap()).unwrap();
        }
    }

    #[test]
    fn an_edit_elsewhere_leaves_the_settings_as_they_are() {
        let before = page();
        let edited = |edit: &dyn Fn(&mut PageDocument)| {
            let mut after = before.clone();
            edit(&mut after);
            assert_ne!(after, before);
            after
        };
        let same = |after: &PageDocument, id: &str| same_settings(&before, after, &node(id));
        let retitled = edited(&|page| change(page, &node("title"), Tab::Content, "Text", "All").unwrap());
        assert!(!same(&retitled, "title"));
        assert!(same(&retitled, "table") && same(&retitled, "root") && same_settings(&before, &retitled, &Subject::Page));

        // What these name, and whether the node can move, does show in its settings.
        let source = json!({ "id": "more", "type": "static", "value": [] });
        let bound = edited(&|page| add(page, &Subject::Page, "/data", source.clone()).unwrap());
        assert!(!same(&bound, "title") && !same_settings(&before, &bound, &Subject::Page));
        let shorter = edited(&|page| assert!(page.remove(&"grid".into()).is_some()));
        assert!(!same(&shorter, "go") && !same(&shorter, "grid"));
        let renamed = edited(&|page| page.name = "Shelf".into());
        assert!(same(&renamed, "title") && !same_settings(&before, &renamed, &Subject::Page));
    }

    #[test]
    fn the_page_gets_data_parameters_and_dialogs() {
        let mut page = page();
        let at = Subject::Page;
        change(&mut page, &at, Tab::Page, "Title", "Shelf").unwrap();
        change(&mut page, &at, Tab::Page, "Public", "true").unwrap();
        change(&mut page, &at, Tab::Page, "Starting values (JSON)", "{\n  \"query\": \"\"\n}").unwrap();
        add(&mut page, &at, "/params", json!({ "name": "id" })).unwrap();
        change(&mut page, &at, Tab::Data, "Kind", "1").unwrap();
        assert_eq!(page.data[0].id.as_str(), "books", "changing the kind keeps the name");
        add(&mut page, &at, "/overlays", json!({ "id": "dialog-1", "kind": "sheet", "title": "Add" })).unwrap();
        let root = page.overlays[0].root.id.clone();
        change(&mut page, &at, Tab::Dialogs, "Title", "Add book").unwrap();
        assert_eq!(page.overlays[0].root.id, root, "what is in it stays");
        let stored = page.to_json();
        assert_eq!((&stored["name"], &stored["visibility"], &stored["source"]), (&json!("Shelf"), &json!("public"), &json!("core.page")));
        assert_eq!(page.issues(), []);
        remove(&mut page, &at, "/overlays/0").unwrap();
        change(&mut page, &at, Tab::Page, "Public", "false").unwrap();
        assert!(page.overlays.is_empty() && !page.host.contains_key("visibility"));
    }

    #[test]
    fn grid_columns_follow_the_widest_size_until_they_are_set() {
        let mut page = page();
        let grid = node("grid");
        let columns = |page: &PageDocument| page.node(&"grid".into()).unwrap().to_json()["props"]["columns"].clone();
        change(&mut page, &grid, Tab::Content, "Columns", "4").unwrap();
        assert_eq!(columns(&page), json!(4));
        change(&mut page, &grid, Tab::Content, "Columns on a compact page", "2").unwrap();
        change(&mut page, &grid, Tab::Content, "Columns", "6").unwrap();
        assert_eq!(columns(&page), json!({ "compact": 2, "medium": 2, "expanded": 6 }));
    }

    #[test]
    fn hiding_a_node_on_a_page_size_is_a_list() {
        let mut page = page();
        change(&mut page, &node("title"), Tab::Style, "Compact pages", "true").unwrap();
        change(&mut page, &node("title"), Tab::Style, "Medium pages", "true").unwrap();
        change(&mut page, &node("title"), Tab::Style, "Compact pages", "false").unwrap();
        assert_eq!(page.node(&"title".into()).unwrap().to_json()["style"], json!({ "hide_on": ["medium"] }));
    }

    #[test]
    fn a_condition_goes_when_its_value_does() {
        let mut page = page();
        let title = node("title");
        change(&mut page, &title, Tab::Content, "Value", "{{ data.books }}").unwrap();
        change(&mut page, &title, Tab::Content, "Equals (any value when empty)", "\"3\"").unwrap();
        assert_eq!(page.node(&"title".into()).unwrap().visible_when.as_ref().unwrap().equals, Some(json!("3")), "quotes keep it text");
        change(&mut page, &title, Tab::Content, "Value", "").unwrap();
        assert_eq!(page.node(&"title".into()).unwrap().visible_when, None);
    }

    /// Writing back what each setting shows must not change the page.
    #[test]
    fn every_setting_of_every_component_reads_back_as_it_is() {
        let blank = blank_page();
        for spec in COMPONENTS {
            let mut page = blank.clone();
            let made = page.starter(spec.name).unwrap();
            let id = made.id.clone();
            page.edit_node(&page.root.id.clone(), |root| root.children.push(Arc::new(made)));
            for tab in Tab::of(&Subject::Node(id.clone())) {
                let subject = Subject::Node(id.clone());
                for row in rows(&page, &subject, tab, Offers::default()) {
                    let Row::Setting { key, control, label } = row else { continue };
                    let shown = read(&settings(&page, &subject).unwrap(), &key, &control);
                    if !control.is_typed() && !matches!(control, Control::Toggle | Control::Member(_)) {
                        let offered = choices(&control);
                        assert!(!offered.is_empty(), "{}: {label}", spec.name);
                    }
                    let mut after = page.clone();
                    write(&mut after, &subject, &key, &control, &shown).unwrap_or_else(|error| panic!("{} {label}: {error}", spec.name));
                    // A choice at its default is stored as that default, which the page leaves out.
                    assert_eq!(after.to_json(), page.to_json(), "{} {label}", spec.name);
                }
            }
        }
    }

    #[test]
    fn a_new_page_is_valid_and_named_after_its_title() {
        let page = blank_page();
        assert_eq!(page.issues(), []);
        assert_eq!(page.to_json()["source"], "core.page");
        assert_eq!(page_id("Team Home"), "core.page.pages.team-home");
    }
}
