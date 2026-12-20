//! The node canvas of a workflow definition: its tasks as nodes, the connections between them,
//! and where each node sits.
//!
//! Everything the canvas knows is stored in the definition itself, under
//! `document.metadata.ferrisflow.canvas`, so the same document opens in every editor. These
//! functions take a definition and return the next one; they never touch the screen.

use serde_json::{Map, Value, json};
use std::collections::HashSet;

/// The task kinds a node can be, in the order the editor offers them.
pub const TASK_KINDS: [&str; 12] =
    ["call", "do", "emit", "for", "fork", "listen", "raise", "run", "set", "switch", "try", "wait"];

/// Where the first node goes; later nodes without a saved position follow it to the right.
const FIRST_POSITION: (f64, f64) = (40.0, 60.0);
const NODE_SPACING: f64 = 230.0;
/// Where a duplicate appears, relative to the node it copies.
const DUPLICATE_OFFSET: (f64, f64) = (40.0, 40.0);

/// One task of the definition, as the canvas shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub name: String,
    pub kind: String,
    pub disabled: bool,
    pub position: (f64, f64),
}

/// The problems of a failed check, matched to the node each names: validation messages start
/// with the path of the thing at fault, such as `/do/save/then: …`, where the segment after
/// `/do/` is a step's name (for a step nested in another, the outer one). Problems that name no
/// step are left out; the editor shows them in its alert.
pub fn issues_by_node(message: &str, doc: &Value) -> Vec<(String, String)> {
    let steps: Vec<String> = doc["do"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|step| step.as_object()?.keys().next().cloned())
        .collect();
    message
        .split("; ")
        .filter_map(|issue| {
            let (path, text) = issue.split_once(": ")?;
            let name = path.strip_prefix("/do/")?.split('/').next()?;
            steps.iter().any(|step| step == name).then(|| (name.to_owned(), text.to_owned()))
        })
        .collect()
}

/// Reads a definition, which must be an object with `document` metadata and a `do` task list.
pub fn parse(raw: &str) -> Result<Value, String> {
    let value: Value = serde_json::from_str(raw).map_err(|error| error.to_string())?;
    if !value["document"].is_object() || !value["do"].is_array() {
        return Err("A workflow definition needs document metadata and a do task list.".into());
    }
    Ok(value)
}

/// The text of a definition, indented the way the editor shows it.
pub fn to_text(doc: &Value) -> String {
    serde_json::to_string_pretty(doc).unwrap_or_else(|_| "{}".into())
}

/// What a kind of node does, in a few words.
pub fn node_description(kind: &str) -> &'static str {
    match kind {
        "set" => "Set or transform workflow data",
        "call" => "Call an operation or service",
        "fork" => "Run multiple task branches in parallel",
        "listen" => "Wait for an external event",
        "raise" => "Raise a workflow error",
        "run" => "Run a script, command, container, or workflow",
        "wait" => "Pause for a duration or event",
        "emit" => "Publish a workflow event",
        "switch" => "Choose a path based on conditions",
        "for" => "Repeat steps for each item",
        "do" => "Run a group of steps in sequence",
        "try" => "Run steps with error handling",
        _ => "Add a workflow step",
    }
}

/// The nodes of a definition, in task order, each with its position and disabled flag.
pub fn nodes(doc: &Value) -> Vec<Node> {
    tasks(doc)
        .iter()
        .enumerate()
        .filter_map(|(index, task)| {
            let name = task_name(task)?;
            let kind = task_kind(task).to_owned();
            let saved = &canvas(doc)["positions"][&name];
            let position = match (saved["x"].as_f64(), saved["y"].as_f64()) {
                (Some(x), Some(y)) => (x.max(0.0), y.max(0.0)),
                _ => default_position(index),
            };
            let disabled = canvas(doc)["disabled_nodes"][&name].as_bool().unwrap_or(false);
            Some(Node { name, kind, disabled, position })
        })
        .collect()
}

/// The connections between nodes as `(from, to)` pairs of node names. A definition that has no
/// saved connections is read as a chain through its tasks, as the old editor did.
pub fn connections(doc: &Value) -> Vec<(String, String)> {
    let all = tasks(doc);
    if let Some(saved) = canvas(doc)["connections"].as_array() {
        return saved
            .iter()
            .filter_map(|edge| {
                let from = edge["from"].as_str()?;
                let to = edge["to"].as_str()?;
                let exists = |name: &str| all.iter().any(|task| task_name(task).as_deref() == Some(name));
                (exists(connection_source_node(from)) && exists(to)).then(|| (from.to_owned(), to.to_owned()))
            })
            .collect();
    }
    all.windows(2).filter_map(|pair| Some((task_name(&pair[0])?, task_name(&pair[1])?))).collect()
}

/// The triggers a definition starts from: its `metadata.triggers`, in order.
pub fn triggers(doc: &Value) -> Vec<Value> {
    doc["document"]["metadata"]["triggers"].as_array().cloned().unwrap_or_default()
}

/// Adds a database trigger, which starts with no table and every event on.
pub fn add_database_trigger(doc: &Value) -> Value {
    let mut next = doc.clone();
    let mut list = triggers(&next);
    list.push(json!({"type": "database", "name": "Database Trigger", "table": "", "events": ["INSERT", "UPDATE", "DELETE"]}));
    write_triggers(&mut next, list);
    next
}

/// Replaces one trigger.
pub fn set_trigger(doc: &Value, index: usize, trigger: Value) -> Result<Value, String> {
    let mut list = triggers(doc);
    let slot = list.get_mut(index).ok_or("No such trigger.")?;
    *slot = trigger;
    let mut next = doc.clone();
    write_triggers(&mut next, list);
    Ok(next)
}

/// Removes one trigger.
pub fn remove_trigger(doc: &Value, index: usize) -> Result<Value, String> {
    let mut list = triggers(doc);
    if index >= list.len() {
        return Err("No such trigger.".into());
    }
    list.remove(index);
    let mut next = doc.clone();
    write_triggers(&mut next, list);
    Ok(next)
}

fn write_triggers(doc: &mut Value, list: Vec<Value>) {
    if !doc["document"]["metadata"].is_object() {
        doc["document"]["metadata"] = json!({});
    }
    doc["document"]["metadata"]["triggers"] = Value::Array(list);
}

/// Adds a task of `kind` at the end, named after its kind. It starts with no connections.
pub fn add_node(doc: &Value, kind: &str) -> Result<(Value, String), String> {
    if !TASK_KINDS.contains(&kind) {
        return Err(format!("Unknown kind of node: {kind}"));
    }
    let mut next = materialize(doc);
    let existing = names(&next);
    let mut index = existing.len() + 1;
    let mut name = format!("{kind}-{index}");
    while existing.contains(&name) {
        index += 1;
        name = format!("{kind}-{index}");
    }
    let mut task = Map::new();
    task.insert(name.clone(), default_definition(kind));
    push_task(&mut next, Value::Object(task));
    let position = default_position(existing.len());
    write_position(&mut next, &name, position);
    Ok((next, name))
}

/// Adds a node of `kind` between two connected nodes: the link `from → to` becomes
/// `from → new → to`.
pub fn insert_node(doc: &Value, kind: &str, from: &str, to: &str) -> Result<(Value, String), String> {
    if !connections(doc).iter().any(|(a, b)| a == from && b == to) {
        return Err("Those nodes are not connected.".into());
    }
    let (next, name) = add_node(doc, kind)?;
    let next = disconnect(&next, from, to);
    let next = connect(&next, from, &name)?;
    let next = connect(&next, &name, to)?;
    Ok((next, name))
}

/// Moves a node. Negative positions are kept on the canvas edge.
pub fn move_node(doc: &Value, name: &str, position: (f64, f64)) -> Value {
    let mut next = materialize(doc);
    write_position(&mut next, name, (position.0.max(0.0), position.1.max(0.0)));
    next
}

/// Renames a node and every connection and setting that names it.
pub fn rename_node(doc: &Value, old: &str, new: &str) -> Result<Value, String> {
    let new = new.trim();
    if new.is_empty() {
        return Err("Name the node to keep it.".into());
    }
    if old == new {
        return Ok(doc.clone());
    }
    if names(doc).iter().any(|name| name == new) {
        return Err(format!("A node named {new} already exists."));
    }
    let mut next = materialize(doc);
    // Read the links before the tasks change name, since a link is only kept while both ends exist.
    let renamed: Vec<(String, String)> = connections(&next)
        .into_iter()
        .map(|(from, to)| {
            let (source, output) = split_connection_source(&from);
            let from = if source == old { connection_source_id(new, output) } else { from };
            (from, if to == old { new.to_owned() } else { to })
        })
        .collect();
    for task in tasks_mut(&mut next) {
        if task_name(task).as_deref() == Some(old) {
            let definition = task_definition(task).unwrap_or(Value::Null);
            *task = json!({ (new): definition });
        }
    }
    write_connections(&mut next, &renamed);
    let positions = canvas_object(&mut next, "positions");
    if let Some(position) = positions.remove(old) {
        positions.insert(new.to_owned(), position);
    }
    let disabled = canvas_object(&mut next, "disabled_nodes");
    if let Some(flag) = disabled.remove(old) {
        disabled.insert(new.to_owned(), flag);
    }
    Ok(next)
}

/// Copies a node's definition into a new node placed just after it. Its connections are not copied.
pub fn duplicate_node(doc: &Value, name: &str) -> Result<(Value, String), String> {
    let mut next = materialize(doc);
    let index = names(&next).iter().position(|existing| existing == name).ok_or("No such node.")?;
    let original = tasks(&next)[index].clone();
    let definition = task_definition(&original).ok_or("The node has no definition.")?;
    let existing = names(&next);
    let base = format!("{name}-copy");
    let mut copy = base.clone();
    let mut suffix = 2;
    while existing.contains(&copy) {
        copy = format!("{base}-{suffix}");
        suffix += 1;
    }
    let mut task = Map::new();
    task.insert(copy.clone(), definition);
    tasks_mut(&mut next).insert(index + 1, Value::Object(task));
    let (x, y) = node_position(&next, name);
    write_position(&mut next, &copy, (x + DUPLICATE_OFFSET.0, y + DUPLICATE_OFFSET.1));
    Ok((next, copy))
}

/// Turns a node off or back on. A disabled node stays on the canvas but does not run.
pub fn set_disabled(doc: &Value, name: &str, disabled: bool) -> Value {
    let mut next = materialize(doc);
    canvas_object(&mut next, "disabled_nodes").insert(name.to_owned(), Value::Bool(disabled));
    next
}

/// Removes a node. Whatever flowed into it is joined to whatever it flowed into.
pub fn delete_node(doc: &Value, name: &str) -> Result<Value, String> {
    let mut next = materialize(doc);
    if !names(&next).iter().any(|existing| existing == name) {
        return Err("No such node.".into());
    }
    let current = connections(&next);
    let incoming: Vec<String> = current.iter().filter(|(_, to)| to == name).map(|(from, _)| from.clone()).collect();
    let outgoing: Vec<String> = current
        .iter()
        .filter(|(from, _)| connection_source_node(from) == name)
        .map(|(_, to)| to.clone())
        .collect();
    let mut remaining: Vec<(String, String)> = current
        .into_iter()
        .filter(|(from, to)| connection_source_node(from) != name && to != name)
        .collect();
    for from in &incoming {
        for to in &outgoing {
            if from != to && !remaining.iter().any(|edge| edge.0 == *from && edge.1 == *to) {
                remaining.push((from.clone(), to.clone()));
            }
        }
    }
    tasks_mut(&mut next).retain(|task| task_name(task).as_deref() != Some(name));
    write_connections(&mut next, &remaining);
    canvas_object(&mut next, "positions").remove(name);
    canvas_object(&mut next, "disabled_nodes").remove(name);
    Ok(next)
}

/// Connects one node's output to another node. A node cannot feed itself, a pair is connected
/// once, and no connection may close a loop.
pub fn connect(doc: &Value, from: &str, to: &str) -> Result<Value, String> {
    let source = connection_source_node(from);
    let known = names(doc);
    if !known.iter().any(|name| name == source) || !known.iter().any(|name| name == to) {
        return Err("Both nodes must exist to connect them.".into());
    }
    if source == to {
        return Err("A node can't connect to itself.".into());
    }
    let mut current = connections(doc);
    if current.iter().any(|(a, b)| a == from && b == to) {
        return Err("Those nodes are already connected.".into());
    }
    // Walking forward from the target must never reach the source, or the flow would loop.
    let mut pending = vec![to.to_owned()];
    let mut visited = HashSet::new();
    while let Some(current_node) = pending.pop() {
        if current_node == source {
            return Err("That connection would make a loop.".into());
        }
        if visited.insert(current_node.clone()) {
            pending.extend(
                current
                    .iter()
                    .filter(|(a, _)| connection_source_node(a) == current_node)
                    .map(|(_, b)| b.clone()),
            );
        }
    }
    let mut next = materialize(doc);
    current.push((from.to_owned(), to.to_owned()));
    write_connections(&mut next, &current);
    Ok(next)
}

/// Removes one connection.
pub fn disconnect(doc: &Value, from: &str, to: &str) -> Value {
    let mut next = materialize(doc);
    let remaining: Vec<(String, String)> =
        connections(&next).into_iter().filter(|(a, b)| !(a == from && b == to)).collect();
    write_connections(&mut next, &remaining);
    next
}

/// The definition of one node, as text for its settings.
pub fn node_definition_text(doc: &Value, name: &str) -> Option<String> {
    tasks(doc)
        .iter()
        .find(|task| task_name(task).as_deref() == Some(name))
        .and_then(task_definition)
        .map(|definition| to_text(&definition))
}

/// Replaces the definition of one node. The definition must be a JSON object.
pub fn set_node_definition(doc: &Value, name: &str, definition: Value) -> Result<Value, String> {
    if !definition.is_object() {
        return Err("The node definition must be a JSON object.".into());
    }
    let mut next = materialize(doc);
    let task = tasks_mut(&mut next)
        .iter_mut()
        .find(|task| task_name(task).as_deref() == Some(name))
        .ok_or("No such node.")?;
    *task = json!({ (name): definition });
    Ok(next)
}

/// The source id of a node's output: the node name for the first output, `name::n` for others.
pub fn connection_source_id(name: &str, output_index: usize) -> String {
    if output_index == 0 { name.to_owned() } else { format!("{name}::{output_index}") }
}

/// The node name and output index a connection source names.
pub fn split_connection_source(source: &str) -> (&str, usize) {
    source
        .rsplit_once("::")
        .and_then(|(name, index)| index.parse::<usize>().ok().map(|index| (name, index)))
        .unwrap_or((source, 0))
}

fn connection_source_node(source: &str) -> &str {
    split_connection_source(source).0
}

fn default_position(index: usize) -> (f64, f64) {
    (FIRST_POSITION.0 + index as f64 * NODE_SPACING, FIRST_POSITION.1)
}

/// The saved position of a node, or its default when it has none.
fn node_position(doc: &Value, name: &str) -> (f64, f64) {
    nodes(doc).into_iter().find(|node| node.name == name).map_or(FIRST_POSITION, |node| node.position)
}

fn default_definition(kind: &str) -> Value {
    match kind {
        "set" => json!({"set": {"value": ""}}),
        "call" => json!({"call": "core.noop"}),
        "wait" => json!({"wait": {"duration": "PT1S"}}),
        "emit" => json!({"emit": {"event": {"type": "workflow.event"}}}),
        "switch" => json!({"switch": [{"when": "${ true }", "then": ""}]}),
        "for" => json!({"for": {"each": "item", "in": "${ .items }", "do": []}}),
        "do" => json!({"do": []}),
        "fork" => json!({"fork": {"branches": []}}),
        "listen" => json!({"listen": {"to": {"any": []}}}),
        "raise" => json!({"raise": {"error": {"type": "about:blank", "status": 500}}}),
        "run" => json!({"run": {"script": {"language": "js", "code": ""}}}),
        "try" => json!({"try": [], "catch": {}}),
        _ => json!({"set": {"value": ""}}),
    }
}

/// Writes out every node's position and the connections, so that a definition without saved
/// canvas data keeps its layout once it is edited.
fn materialize(doc: &Value) -> Value {
    let mut next = doc.clone();
    let positions: Vec<(String, (f64, f64))> =
        nodes(doc).into_iter().map(|node| (node.name, node.position)).collect();
    for (name, position) in positions {
        write_position(&mut next, &name, position);
    }
    let current = connections(doc);
    write_connections(&mut next, &current);
    next
}

fn write_position(doc: &mut Value, name: &str, position: (f64, f64)) {
    canvas_object(doc, "positions").insert(name.to_owned(), json!({"x": position.0, "y": position.1}));
}

fn write_connections(doc: &mut Value, connections: &[(String, String)]) {
    let edges = connections.iter().map(|(from, to)| json!({"from": from, "to": to})).collect();
    canvas_root(doc)["connections"] = Value::Array(edges);
}

/// The canvas metadata object, read only.
fn canvas(doc: &Value) -> &Value {
    &doc["document"]["metadata"]["ferrisflow"]["canvas"]
}

/// The canvas metadata object, created when missing, for writing.
fn canvas_root(doc: &mut Value) -> &mut Value {
    let mut at = &mut *doc;
    for key in ["document", "metadata", "ferrisflow", "canvas"] {
        if !at[key].is_object() {
            at[key] = json!({});
        }
        at = &mut at[key];
    }
    at
}

/// One object inside the canvas metadata, created when missing.
fn canvas_object<'a>(doc: &'a mut Value, key: &str) -> &'a mut Map<String, Value> {
    let root = canvas_root(doc);
    if !root[key].is_object() {
        root[key] = json!({});
    }
    root[key].as_object_mut().expect("just made an object")
}

fn tasks(doc: &Value) -> Vec<Value> {
    doc["do"].as_array().cloned().unwrap_or_default()
}

fn tasks_mut(doc: &mut Value) -> &mut Vec<Value> {
    if !doc["do"].is_array() {
        doc["do"] = json!([]);
    }
    doc["do"].as_array_mut().expect("just made an array")
}

fn push_task(doc: &mut Value, task: Value) {
    tasks_mut(doc).push(task);
}

fn names(doc: &Value) -> Vec<String> {
    tasks(doc).iter().filter_map(task_name).collect()
}

fn task_name(task: &Value) -> Option<String> {
    task.as_object()?.keys().next().cloned()
}

fn task_definition(task: &Value) -> Option<Value> {
    task.get(task_name(task)?).cloned()
}

fn task_kind(task: &Value) -> &str {
    let Some(definition) = task_definition(task) else { return "" };
    TASK_KINDS
        .iter()
        .find(|kind| definition.get(**kind).is_some())
        .copied()
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_problem_is_matched_to_the_step_its_path_names() {
        let doc = serde_json::json!({ "document": {}, "do": [{ "first": { "set": {} } }, { "second": { "switch": [] } }] });
        let issues = super::issues_by_node(
            "/do/second/then: no such task; /document/name: is required; /do/ghost: gone; /do/second: needs a case",
            &doc,
        );
        assert_eq!(
            issues,
            vec![("second".to_owned(), "no such task".to_owned()), ("second".to_owned(), "needs a case".to_owned())]
        );
        assert!(super::issues_by_node("not a path", &doc).is_empty());
    }

    use super::*;

    fn blank() -> Value {
        json!({
            "document": {"dsl": "1.0.0", "name": "daily", "version": "0.1.0"},
            "do": [{"start": {"set": {"message": "hi"}}}, {"finish": {"call": "core.noop"}}]
        })
    }

    fn names_of(doc: &Value) -> Vec<String> {
        nodes(doc).into_iter().map(|node| node.name).collect()
    }

    #[test]
    fn a_document_without_canvas_data_is_read_as_a_chain() {
        let doc = blank();
        assert_eq!(connections(&doc), vec![("start".into(), "finish".into())]);
        let kinds: Vec<String> = nodes(&doc).into_iter().map(|node| node.kind).collect();
        assert_eq!(kinds, vec!["set", "call"]);
    }

    #[test]
    fn parse_needs_metadata_and_a_task_list() {
        assert!(parse(r#"{"document": {}, "do": []}"#).is_ok());
        assert!(parse(r#"{"do": []}"#).is_err());
        assert!(parse("not json").is_err());
    }

    #[test]
    fn adding_a_node_names_it_after_its_kind_and_skips_taken_names() {
        let (doc, name) = add_node(&blank(), "wait").unwrap();
        assert_eq!(name, "wait-3");
        assert_eq!(names_of(&doc), vec!["start", "finish", "wait-3"]);
        let (doc, second) = add_node(&doc, "wait").unwrap();
        assert_eq!(second, "wait-4");
        assert_eq!(names_of(&doc).len(), 4);
        assert!(add_node(&blank(), "bogus").is_err());
    }

    #[test]
    fn adding_a_node_keeps_the_layout_of_the_others() {
        let doc = move_node(&blank(), "finish", (500.0, 200.0));
        let (doc, _) = add_node(&doc, "set").unwrap();
        let finish = nodes(&doc).into_iter().find(|node| node.name == "finish").unwrap();
        assert_eq!(finish.position, (500.0, 200.0));
        // The chain is written out, so the existing link survives the edit.
        assert_eq!(connections(&doc), vec![("start".into(), "finish".into())]);
    }

    #[test]
    fn moving_a_node_keeps_it_on_the_canvas() {
        let doc = move_node(&blank(), "start", (-20.0, 90.0));
        let start = nodes(&doc).into_iter().find(|node| node.name == "start").unwrap();
        assert_eq!(start.position, (0.0, 90.0));
    }

    #[test]
    fn renaming_carries_connections_and_layout() {
        let doc = move_node(&blank(), "start", (300.0, 80.0));
        let doc = rename_node(&doc, "start", "begin").unwrap();
        assert_eq!(names_of(&doc), vec!["begin", "finish"]);
        assert_eq!(connections(&doc), vec![("begin".into(), "finish".into())]);
        let begin = nodes(&doc).into_iter().find(|node| node.name == "begin").unwrap();
        assert_eq!(begin.position, (300.0, 80.0));
    }

    #[test]
    fn renaming_refuses_blank_and_taken_names() {
        assert!(rename_node(&blank(), "start", "  ").is_err());
        assert!(rename_node(&blank(), "start", "finish").is_err());
        assert_eq!(rename_node(&blank(), "start", "start").unwrap(), blank());
    }

    #[test]
    fn duplicating_copies_the_definition_next_to_the_original() {
        let (doc, copy) = duplicate_node(&blank(), "start").unwrap();
        assert_eq!(copy, "start-copy");
        assert_eq!(names_of(&doc), vec!["start", "start-copy", "finish"]);
        assert_eq!(task_definition(&tasks(&doc)[1]), task_definition(&tasks(&doc)[0]));
        let (doc, again) = duplicate_node(&doc, "start").unwrap();
        assert_eq!(again, "start-copy-2");
        assert!(duplicate_node(&doc, "missing").is_err());
    }

    #[test]
    fn disabling_is_remembered_and_reversible() {
        let doc = set_disabled(&blank(), "finish", true);
        assert!(nodes(&doc).into_iter().find(|node| node.name == "finish").unwrap().disabled);
        let doc = set_disabled(&doc, "finish", false);
        assert!(!nodes(&doc).into_iter().find(|node| node.name == "finish").unwrap().disabled);
    }

    #[test]
    fn deleting_a_node_joins_its_neighbours() {
        // start → middle → finish, with the direct link taken out.
        let (doc, middle) = add_node(&blank(), "set").unwrap();
        let doc = disconnect(&doc, "start", "finish");
        let doc = connect(&doc, "start", &middle).unwrap();
        let doc = connect(&doc, &middle, "finish").unwrap();
        let removed = delete_node(&doc, &middle).unwrap();
        assert_eq!(names_of(&removed), vec!["start", "finish"]);
        assert_eq!(connections(&removed), vec![("start".into(), "finish".into())]);
        assert!(delete_node(&removed, "missing").is_err());
    }

    #[test]
    fn connections_refuse_self_loops_duplicates_and_cycles() {
        let doc = materialize(&blank());
        assert!(connect(&doc, "start", "start").is_err());
        assert!(connect(&doc, "start", "finish").is_err(), "already linked by the chain");
        assert!(connect(&doc, "finish", "start").is_err(), "would loop back to start");
        assert!(connect(&doc, "start", "nowhere").is_err());
        let (doc, third) = add_node(&doc, "wait").unwrap();
        let doc = connect(&doc, "finish", &third).unwrap();
        assert!(connections(&doc).contains(&("finish".into(), third.clone())));
        assert!(connect(&doc, &third, "start").is_err());
    }

    #[test]
    fn inserting_a_node_splits_a_link_in_two() {
        let (doc, third) = add_node(&blank(), "wait").unwrap();
        let doc = connect(&doc, "finish", &third).unwrap();
        // start → finish → wait-3; a node goes between finish and wait-3.
        let (doc, middle) = insert_node(&doc, "set", "finish", &third).unwrap();
        let links = connections(&doc);
        assert!(links.contains(&("finish".into(), middle.clone())));
        assert!(links.contains(&(middle.clone(), third.clone())));
        assert!(!links.contains(&("finish".into(), third.clone())));
        assert!(insert_node(&doc, "set", "start", &third).is_err(), "only existing links can be split");
    }

    #[test]
    fn database_triggers_are_added_edited_and_removed() {
        let doc = add_database_trigger(&blank());
        assert_eq!(triggers(&doc).len(), 1);
        assert_eq!(triggers(&doc)[0]["type"], "database");
        let edited = set_trigger(&doc, 0, json!({"type": "database", "name": "Orders", "table": "orders", "events": ["INSERT"]})).unwrap();
        assert_eq!(triggers(&edited)[0]["table"], "orders");
        assert!(set_trigger(&doc, 3, json!({})).is_err());
        let gone = remove_trigger(&edited, 0).unwrap();
        assert!(triggers(&gone).is_empty());
        assert!(remove_trigger(&gone, 0).is_err());
        // Triggers do not disturb the task list.
        assert_eq!(names_of(&gone), vec!["start", "finish"]);
    }

    #[test]
    fn disconnecting_removes_only_that_link() {
        let (doc, third) = add_node(&blank(), "wait").unwrap();
        let doc = connect(&doc, "start", &third).unwrap();
        let doc = disconnect(&doc, "start", &third);
        assert_eq!(connections(&doc), vec![("start".into(), "finish".into())]);
    }

    #[test]
    fn a_node_definition_can_be_read_and_replaced() {
        let text = node_definition_text(&blank(), "start").unwrap();
        assert!(text.contains("\"message\": \"hi\""));
        assert!(set_node_definition(&blank(), "start", json!("text")).is_err());
        let doc = set_node_definition(&blank(), "start", json!({"set": {"message": "bye"}})).unwrap();
        assert!(node_definition_text(&doc, "start").unwrap().contains("bye"));
        assert!(set_node_definition(&doc, "missing", json!({})).is_err());
    }

    #[test]
    fn every_kind_offered_has_a_starting_definition_of_that_kind() {
        for kind in TASK_KINDS {
            let (doc, name) = add_node(&blank(), kind).unwrap();
            let node = nodes(&doc).into_iter().find(|node| node.name == name).unwrap();
            assert_eq!(node.kind, kind, "{kind} should start as a {kind} node");
            assert!(!node_description(kind).is_empty());
        }
    }
}
