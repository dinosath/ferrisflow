//! Gives workflow nodes their connection. A node names one with `connection`: a name, `default`,
//! or `{"tag": …}`, `{"mimeType": …}` or `{"schema": …}`. A node that says nothing and has no
//! settings of its own gets the default for its engine, when there is one.
//!
//! The node is rewritten to read the connection through `$secrets`, so its password stays sealed
//! until the run and is blanked from what the run records.

use crate::models::credential;
use crate::services::credential_scope::{Context, Scope};
use crate::services::labels::{Labels, slot};
use crate::services::secrets::kind_slots;
use sea_orm::{ConnectionTrait, EntityTrait, QueryOrder};
use serde_json::{Map, Value, json};
use std::path::PathBuf;

/// The `core.*` nodes that open a connection, and the engine or kind each needs.
const NODES: [(&str, &str); 5] = [
    ("core.postgres", "postgres"),
    ("core.mysql", "mysql"),
    ("core.sqlite", "sqlite"),
    ("core.redis", "redis"),
    ("core.mongodb", "mongodb"),
];
const SETTINGS: [&str; 6] = ["host", "port", "database", "user", "password", "connectionString"];

/// What the runtime must additionally allow for the bound connections.
#[derive(Debug, Default)]
pub struct Bound {
    pub hosts: Vec<String>,
    pub database_files: Vec<PathBuf>,
}

struct Connection {
    name: String,
    /// The engine of a database, otherwise the kind.
    engine: String,
    public: Map<String, Value>,
    labels: Labels,
    scope: Scope,
}

impl Connection {
    fn slots(&self, kind: &str) -> Vec<String> {
        kind_slots(kind, &self.public)
    }
}

async fn connections<C: ConnectionTrait>(db: &C) -> Result<Vec<Connection>, String> {
    let rows = credential::Entity::find()
        .order_by_asc(credential::Column::Name)
        .all(db)
        .await
        .map_err(|error| error.to_string())?;
    Ok(rows
        .into_iter()
        .filter(|row| matches!(row.kind.as_str(), "database" | "redis" | "mongodb"))
        .filter_map(|row| {
            let public: Map<String, Value> = serde_json::from_str(&row.public_json).unwrap_or_default();
            let engine = if row.kind == "database" {
                public.get("engine").and_then(Value::as_str).unwrap_or("postgres").to_owned()
            } else {
                row.kind.clone()
            };
            let scope = Scope::parse(Some(&row.scope), row.scope_target.as_deref()).ok()?;
            Some(Connection { name: row.name, engine, public, labels: Labels::parse(&row.labels_json), scope })
        })
        .collect())
}

/// Rewrites every node of the definitions that uses a connection.
pub async fn bind<C: ConnectionTrait>(db: &C, definitions: &mut [Value]) -> Result<Bound, String> {
    let all = connections(db).await?;
    let mut bound = Bound::default();
    for definition in definitions {
        let context = Context::of(definition);
        let usable: Vec<&Connection> = all.iter().filter(|c| c.scope.allows(&context)).collect();
        let mut names = Vec::new();
        walk(definition, &usable, &mut names, &mut bound)?;
        if names.is_empty() {
            continue;
        }
        if !definition["use"].is_object() {
            definition["use"] = json!({});
        }
        if !definition["use"]["secrets"].is_array() {
            definition["use"]["secrets"] = json!([]);
        }
        let secrets = definition["use"]["secrets"].as_array_mut().expect("just made a list");
        for name in names {
            if !secrets.iter().any(|secret| secret.as_str() == Some(&name)) {
                secrets.push(Value::String(name));
            }
        }
    }
    Ok(bound)
}

fn walk(
    value: &mut Value, all: &[&Connection], names: &mut Vec<String>, bound: &mut Bound,
) -> Result<(), String> {
    if let Some(call) = value["call"].as_str().map(str::to_owned) {
        node(value, &call, all, names, bound)?;
    }
    match value {
        Value::Object(map) => map.values_mut().try_for_each(|child| walk(child, all, names, bound)),
        Value::Array(items) => items.iter_mut().try_for_each(|child| walk(child, all, names, bound)),
        _ => Ok(()),
    }
}

fn node(
    task: &mut Value, call: &str, all: &[&Connection], names: &mut Vec<String>, bound: &mut Bound,
) -> Result<(), String> {
    let engine = NODES.iter().find(|(node, _)| *node == call).map(|(_, engine)| *engine);
    // `core.database` is Ferrisflow's own database unless it names a connection.
    if engine.is_none() && call != "core.database" {
        return Ok(());
    }
    let wanted = task["with"].get("connection").cloned();
    let chosen = match &wanted {
        Some(wanted) => Some(choose(wanted, engine, all)?),
        None => {
            let own = SETTINGS.iter().chain(&["credentials"]).any(|key| !task["with"][*key].is_null());
            match engine {
                Some(engine) if !own => {
                    all.iter().find(|c| c.labels.default_for.iter().any(|s| s == engine) && c.engine == engine).copied()
                }
                _ => None,
            }
        }
    };
    let Some(connection) = chosen else {
        return Ok(());
    };
    let with = task["with"].as_object_mut().ok_or_else(|| format!("{call} needs `with`"))?;
    if wanted.is_some() {
        // What was asked for wins over settings left in the node.
        with.remove("connection");
        SETTINGS.iter().for_each(|key| {
            with.remove(*key);
        });
    }
    let secret = format!("{}_connection", connection.name);
    with.insert("credentials".into(), json!(format!("${{ $secrets.{secret} }}")));
    if call == "core.database" {
        task["call"] = json!(format!("core.{}", connection.engine));
    }
    names.push(secret);
    if connection.engine == "sqlite" {
        if let Some(file) = connection.public.get("database").and_then(Value::as_str) {
            bound.database_files.push(PathBuf::from(file));
        }
    } else {
        let host = connection.public.get("host").and_then(Value::as_str).unwrap_or("localhost");
        bound.hosts.push(host.to_owned());
    }
    Ok(())
}

fn choose<'a>(wanted: &Value, engine: Option<&str>, all: &[&'a Connection]) -> Result<&'a Connection, String> {
    // Only connections this node can open. `core.database` takes any SQL database.
    let fits: Vec<&Connection> = all
        .iter()
        .filter(|c| match engine {
            Some(engine) => c.engine == engine,
            None => matches!(c.engine.as_str(), "postgres" | "mysql" | "sqlite"),
        })
        .copied()
        .collect();
    let kind = match engine {
        Some("redis") => "redis",
        Some("mongodb") => "mongodb",
        _ => "database",
    };
    let is_default = |c: &&Connection, name: &str| {
        c.slots(kind).iter().any(|s| s == name) && c.labels.default_for.iter().any(|s| s == name)
    };
    let slot_name = engine.unwrap_or("database");
    let what = engine.unwrap_or("database");
    match wanted {
        Value::String(name) if name == "default" => fits
            .iter()
            .find(|c| is_default(c, slot_name))
            .copied()
            .ok_or_else(|| format!("No {what} connection is the default. Set one under Settings, in Connections.")),
        Value::String(name) => fits.iter().find(|c| &c.name == name).copied().ok_or_else(|| {
            format!("There is no {what} connection named `{name}` that this workflow can use.")
        }),
        Value::Object(selector) => {
            let (key, value) = selector
                .iter()
                .next()
                .and_then(|(key, value)| Some((key.as_str(), value.as_str()?)))
                .ok_or("`connection` takes one of `tag`, `mimeType` or `schema`")?;
            let labelled: Vec<&Connection> = fits
                .iter()
                .filter(|c| {
                    let list = match key {
                        "tag" => &c.labels.tags,
                        "mimeType" => &c.labels.mime_types,
                        "schema" => &c.labels.schemas,
                        _ => return false,
                    };
                    list.iter().any(|label| label.eq_ignore_ascii_case(value))
                })
                .copied()
                .collect();
            let wanted_slot = slot(value);
            match labelled.as_slice() {
                [] => Err(format!("No {what} connection has the {key} `{value}`.")),
                [one] => Ok(one),
                several => several
                    .iter()
                    .find(|c| c.labels.default_for.contains(&wanted_slot))
                    .or_else(|| several.iter().find(|c| c.labels.default_for.iter().any(|s| s == slot_name)))
                    .copied()
                    .ok_or_else(|| {
                        let names = several.iter().map(|c| c.name.as_str()).collect::<Vec<_>>().join(", ");
                        format!("{names} all have the {key} `{value}`. Make one of them its default.")
                    }),
            }
        }
        _ => Err("`connection` is a name, `default`, or a `tag`, `mimeType` or `schema`".to_owned()),
    }
}
