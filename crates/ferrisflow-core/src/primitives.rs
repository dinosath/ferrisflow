//! Workflow primitives and the runtime workflows run on. Resource semantics belong to plugin
//! workflows, which reach the database through the `core.database` node.
use crate::app_database::{CoreDatabase, HostDatabase};
use crate::models::{plugin, workflow};
use crate::services::workflow_history::{self, Change};
use sea_orm::{
    ActiveModelTrait, ConnectionTrait, DatabaseBackend, EntityTrait, FromQueryResult,
    IntoActiveModel, JsonValue, QueryOrder, Set, Statement, TransactionSession, TransactionTrait, TryIntoModel,
};
use serde_json::{Value, json};
use std::{collections::HashSet, sync::Arc};

fn ident(s: &str) -> Result<String, String> {
    if s.is_empty()
        || !s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        || !s.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
    {
        return Err(format!("Invalid database identifier: {s}"));
    }
    Ok(format!("\"{s}\""))
}
fn required<'a>(v: &'a Value, key: &str) -> Result<&'a str, String> {
    v[key].as_str().filter(|s| !s.is_empty()).ok_or_else(|| format!("{key} is required"))
}
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

pub async fn columns<C: ConnectionTrait>(
    db: &C, table: &str,
) -> Result<Vec<String>, String> {
    let quoted = ident(table)?;
    let backend = db.get_database_backend();
    let statement = if backend == DatabaseBackend::Postgres {
        Statement::from_sql_and_values(
            backend,
            "SELECT column_name AS name FROM information_schema.columns WHERE table_schema = 'public' AND table_name = $1 ORDER BY ordinal_position",
            [table.into()],
        )
    } else {
        Statement::from_string(backend, format!("PRAGMA table_info({quoted})"))
    };
    db.query_all_raw(statement)
        .await
        .map_err(err)?
        .into_iter()
        .map(|row| row.try_get("", "name").map_err(err))
        .collect()
}

/// Up to 1000 rows of one table, for browsing it.
pub async fn records<C: ConnectionTrait>(db: &C, table: &str) -> Result<Vec<Value>, String> {
    let statement = Statement::from_string(
        db.get_database_backend(),
        format!("SELECT * FROM {} LIMIT 1000", ident(table)?),
    );
    JsonValue::find_by_statement(statement).all(db).await.map_err(err)
}

pub async fn save_workflow<C: ConnectionTrait + TransactionTrait>(
    db: &C, definition: Value,
) -> Result<Value, String> {
    let normalized = crate::ows::normalize_ows_json(&definition.to_string())?;
    let definition: Value = serde_json::from_str(&normalized).map_err(err)?;
    let namespace = required(&definition["document"], "namespace")?;
    let name = required(&definition["document"], "name")?;
    let owner =
        definition["document"]["metadata"]["ferrisflow"]["plugin"].as_str().unwrap_or(namespace);
    let identity = format!("{owner} · {name}");
    let transaction = db.begin().await.map_err(err)?;
    let existing = workflow::Entity::find().all(&transaction).await.map_err(err)?.into_iter().find(|row| {
        serde_json::from_str::<Value>(&row.definition_json).is_ok_and(|saved| {
            saved["document"]["namespace"] == definition["document"]["namespace"]
                && saved["document"]["name"] == definition["document"]["name"]
        })
    });
    let change = if existing.is_some() { Change::Updated } else { Change::Created };
    if let Some(current) = &existing {
        workflow_history::record(&transaction, current, Change::Updated, None).await.map_err(err)?;
    }
    let mut active = existing.map(IntoActiveModel::into_active_model).unwrap_or_default();
    active.name = Set(identity);
    active.definition_json = Set(normalized);
    active.active = Set(true);
    active.version = Set(1);
    active.description = Set(definition["document"]["metadata"]["ferrisflow"]["description"]
        .as_str()
        .map(str::to_owned));
    let row = active.save(&transaction).await.map_err(err)?.try_into_model().map_err(err)?;
    workflow_history::record(&transaction, &row, change, None).await.map_err(err)?;
    transaction.commit().await.map_err(err)?;
    Ok(json!({"id":row.id}))
}
fn render(value: &Value, parameters: &Value) -> Result<Value, String> {
    Ok(match value {
        Value::String(s) => {
            let mut s = s.clone();
            if let Some(parameters) = parameters.as_object() {
                for (k, v) in parameters {
                    if let Some(v) = v.as_str() {
                        s = s.replace(&format!("{{{{{k}}}}}"), v);
                    }
                }
            }
            if s.contains("{{") {
                return Err(format!("Unresolved template parameter: {s}"));
            }
            Value::String(s)
        }
        Value::Array(items) => {
            Value::Array(items.iter().map(|v| render(v, parameters)).collect::<Result<_, _>>()?)
        }
        Value::Object(map) if map.len() == 1 && map.contains_key("$parameter") => parameters
            .get(required(value, "$parameter")?)
            .cloned()
            .ok_or("Missing template parameter")?,
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(k, v)| Ok((k.clone(), render(v, parameters)?)))
                .collect::<Result<_, String>>()?,
        ),
        v => v.clone(),
    })
}

// Runtimes retain their invokers; a weak reference keeps completed hooks from
// retaining a transaction and preventing commit or rollback.
pub struct Function<C>(pub std::sync::Weak<C>);
#[async_trait::async_trait]
impl<C: ConnectionTrait + TransactionTrait + Send + Sync + 'static> ows::service::FunctionInvoker
    for Function<C>
{
    async fn invoke(
        &self, request: ows::service::FunctionRequest<'_>,
    ) -> Result<Value, ows_core::WorkflowError> {
        self.invoke_inner(&json!(request.args)).await.map_err(|e| {
            ows_core::WorkflowError::new(
                ows_core::ErrorKind::Runtime,
                ows_core::ProblemDetails::new("about:blank", "Primitive failed", 400)
                    .with_detail(e),
            )
        })
    }
}
impl<C: ConnectionTrait + TransactionTrait> Function<C> {
    async fn invoke_inner(&self, args: &Value) -> Result<Value, String> {
        let db = self.0.upgrade().ok_or("Primitive database context expired")?;
        match required(args, "primitive")? {
            "clock.now" => Ok(json!(chrono::Utc::now().to_rfc3339())),
            "workflow.save" => save_workflow(&*db, args["definition"].clone()).await,
            "workflow.instantiate" => {
                let row = plugin::Entity::find_by_id(required(args, "plugin")?)
                    .one(&*db)
                    .await
                    .map_err(err)?
                    .ok_or("Template plugin not installed")?;
                if !row.enabled {
                    return Err("Template plugin is disabled".into());
                }
                let manifest: Value = serde_json::from_str(&row.manifest_json).map_err(err)?;
                let templates = manifest["workflowTemplates"][required(args, "template")?]
                    .as_array()
                    .ok_or("Workflow template not found")?;
                let mut results = Vec::new();
                for template in templates {
                    results
                        .push(save_workflow(&*db, render(template, &args["parameters"])?).await?);
                }
                Ok(Value::Array(results))
            }
            other => Err(format!("Unknown primitive: {other}")),
        }
    }
}

pub async fn run<C: ConnectionTrait + TransactionTrait + Send + Sync + 'static>(
    db: Arc<C>, definition: &Value, input: Value,
) -> Result<Value, String> {
    let (runtime, _, root) =
        runtime_with_secrets(db.clone(), definition.clone(), async |_| Ok(Default::default())).await?;
    let definition = crate::ows::parse_ows_document(&root.to_string())?;
    let workflow = runtime.register_definition(&definition).map_err(err)?;
    runtime.execute(workflow, input).await.map_err(err)?.wait().await.map_err(|error| {
        error
            .problem
            .detail
            .as_ref()
            .map(|detail| format!("{error}: {detail}"))
            .unwrap_or_else(|| error.to_string())
    })
}

pub async fn definitions<C: ConnectionTrait>(db: &C) -> Result<Vec<Value>, String> {
    let enabled = plugin::Entity::find()
        .all(db)
        .await
        .map_err(err)?
        .into_iter()
        .filter(|row| row.enabled)
        .map(|row| row.uid)
        .collect::<Vec<_>>();
    workflow::Entity::find()
        .order_by_asc(workflow::Column::Id)
        .all(db)
        .await
        .map_err(err)?
        .into_iter()
        .filter(|row| row.active)
        .map(|row| serde_json::from_str::<Value>(&row.definition_json).map_err(err))
        .filter(|result| {
            !result.as_ref().is_ok_and(|definition| {
                definition
                    .pointer("/document/metadata/ferrisflow/plugin")
                    .and_then(Value::as_str)
                    .is_some_and(|owner| !enabled.iter().any(|id| id == owner))
            })
        })
        .collect()
}

pub async fn runtime<C: ConnectionTrait + TransactionTrait + Send + Sync + 'static>(
    db: Arc<C>, definition: Value,
) -> Result<ows::Runtime, String> {
    runtime_with_secrets(db, definition, async |_| Ok(Default::default())).await.map(|(runtime, ..)| runtime)
}

/// Like [`runtime`], and gives `$secrets` to the workflow. `load` is handed the secret names the
/// workflow and the workflows it calls declare and returns their values. The values to hide come
/// back too, so the caller can blank them out of whatever the run records.
pub async fn runtime_with_secrets<C: ConnectionTrait + TransactionTrait + Send + Sync + 'static>(
    db: Arc<C>, definition: Value,
    load: impl AsyncFnOnce(Vec<crate::services::secrets::Declared>) -> Result<crate::services::secrets::Resolved, String>,
) -> Result<(ows::Runtime, Vec<String>, Value), String> {
    let available = definitions(&*db).await?;
    if let Some(owner) =
        definition.pointer("/document/metadata/ferrisflow/plugin").and_then(Value::as_str)
        && !plugin::Entity::find_by_id(owner)
            .one(&*db)
            .await
            .map_err(err)?
            .is_some_and(|plugin| plugin.enabled)
    {
        return Err(format!("Plugin '{owner}' is not installed or enabled"));
    }
    let mut definitions = reachable(&available, definition)?;
    let bound = crate::services::connections::bind(&*db, &mut definitions).await?;
    // The first is the workflow that was asked for, as it must be registered.
    let root = definitions[0].clone();
    let mut hosts: Vec<String> = definitions
        .iter()
        .flat_map(|definition| crate::services::workflows::workflow_endpoint_hosts(&definition.to_string()))
        .collect();
    for definition in &definitions {
        database_hosts(definition, &mut hosts);
    }
    hosts.extend(bound.hosts);
    let secrets = load(crate::services::secrets::declarations(&definitions)).await?;
    let policy = ows_core::RuntimePolicy {
        allow_network: !hosts.is_empty(),
        allowed_hosts: hosts,
        allowed_schemes: vec!["https".into(), "http".into()],
        ..Default::default()
    };
    // The `core.*` nodes get no files folder: the one beside the database holds the master key.
    // `core.database` works on this database instead, through the same handle as the run.
    // SQLite connections set up in Settings are the only files the nodes may open.
    let session = bound
        .database_files
        .into_iter()
        .fold(ows_core_nodes::Session::default(), ows_core_nodes::Session::allowing_database_file)
        .with_network(policy.clone())
        .with_app_database(Arc::new(HostDatabase {
            db: Arc::downgrade(&db),
            backend: db.get_database_backend(),
        }));
    let builder = ows::Runtime::builder().with_secrets(secrets.values).with_policy(policy);
    let session = Arc::new(session);
    let database = CoreDatabase { session: session.clone(), backend: db.get_database_backend() };
    let runtime = ows_core_nodes::register(builder, session, Arc::new(ows_core_nodes::host::Headless::default()))
        .register_function("core.database", Arc::new(database))
        .register_function("ferrisflow.primitive", Arc::new(Function(Arc::downgrade(&db))))
        .build()
        .map_err(err)?;
    for definition in definitions {
        runtime
            .register_definition(&crate::ows::parse_ows_document(&definition.to_string())?)
            .map_err(|error| {
                format!(
                    "Could not compile {}: {}",
                    definition["document"]["name"],
                    error.problem.detail.as_deref().unwrap_or(&error.problem.title)
                )
            })?;
    }
    Ok((runtime, secrets.sensitive, root))
}

// The servers that database nodes name in their settings. A host that only a secret or an
// expression gives is not known here, so it stays refused.
fn database_hosts(value: &Value, hosts: &mut Vec<String>) {
    if matches!(value["call"].as_str(), Some("core.postgres" | "core.mysql" | "core.microsoftSql" | "core.oracle"))
        && let Some(host) = value["with"]["host"].as_str()
        && !host.starts_with("${")
        && !hosts.iter().any(|existing| existing == host)
    {
        hosts.push(host.to_owned());
    }
    match value {
        Value::Object(map) => map.values().for_each(|value| database_hosts(value, hosts)),
        Value::Array(items) => items.iter().for_each(|value| database_hosts(value, hosts)),
        _ => {}
    }
}

// Register only the root and its called workflows. Unrelated workflows must not
// expand the network allowlist or prevent this workflow from compiling.
fn reachable(available: &[Value], root: Value) -> Result<Vec<Value>, String> {
    fn references(value: &Value, output: &mut Vec<Value>) {
        if let Some(reference) = value.pointer("/run/workflow") {
            output.push(reference.clone());
        }
        match value {
            Value::Object(map) => {
                for value in map.values() {
                    references(value, output);
                }
            }
            Value::Array(items) => {
                for value in items {
                    references(value, output);
                }
            }
            _ => {}
        }
    }
    let mut pending = vec![root];
    let mut visited = HashSet::new();
    let mut definitions = Vec::new();
    while let Some(mut definition) = pending.pop() {
        let document = &definition["document"];
        let identity =
            format!("{}/{}/{}", document["namespace"], document["name"], document["version"]);
        if !visited.insert(identity) {
            continue;
        }
        let mut called = Vec::new();
        references(&definition, &mut called);
        for reference in called {
            let child = available
                .iter()
                .find(|candidate| {
                    ["namespace", "name", "version"]
                        .iter()
                        .all(|key| candidate["document"][key] == reference[key])
                })
                .ok_or_else(|| {
                    format!(
                        "Called workflow '{}' is not active or its plugin is disabled",
                        reference["name"]
                    )
                })?;
            pending.push(child.clone());
        }
        if !definitions.is_empty() {
            // A child schedule belongs to its own registration, not this call.
            definition.as_object_mut().unwrap().remove("schedule");
        }
        definitions.push(definition);
    }
    Ok(definitions)
}

#[cfg(test)]
mod node_tests {
    use super::*;

    async fn run_call(call: &str, with: Value) -> Result<Value, String> {
        let core = crate::store::Core::open(crate::store::OpenOptions {
            database_url: "sqlite::memory:".into(),
            seed_admin: false,
        })
        .await
        .unwrap();
        run(
            Arc::new(core.db.clone()),
            &json!({
                "document": { "dsl": "1.0.3", "namespace": "tests", "name": "node", "version": "1.0.0" },
                "do": [{ "node": { "call": call, "with": with } }],
            }),
            json!([{ "n": 2 }, { "n": 1 }]),
        )
        .await
    }

    #[tokio::test]
    async fn a_workflow_can_call_an_ows_core_node() {
        let output = run_call("core.sort", json!({ "key": "n" })).await.unwrap();
        assert_eq!(output, json!([{ "n": 1 }, { "n": 2 }]));
    }

    #[tokio::test]
    async fn a_database_node_cannot_reach_the_folder_that_holds_the_master_key() {
        let error = run_call("core.sqlite", json!({ "operation": "listTables", "database": "ferrisflow.db" }))
            .await
            .unwrap_err();
        assert!(error.contains("no files folder"), "{error}");
    }

    #[test]
    fn only_servers_written_out_by_database_nodes_are_allowed() {
        let mut hosts = Vec::new();
        database_hosts(
            &json!({ "do": [
                { "a": { "call": "core.postgres", "with": { "host": "db.local" } } },
                { "b": { "call": "core.postgres", "with": { "host": "${ .host }" } } },
                { "c": { "call": "core.ssh", "with": { "host": "other.local" } } },
            ] }),
            &mut hosts,
        );
        assert_eq!(hosts, ["db.local"]);
    }
}

#[cfg(test)]
mod app_database_tests {
    use super::*;

    #[tokio::test]
    async fn core_database_keeps_types_and_takes_back_a_failed_transaction() {
        let core = crate::store::Core::open(crate::store::OpenOptions {
            database_url: "sqlite::memory:".into(),
            seed_admin: false,
        })
        .await
        .unwrap();
        let call = |with: Value| {
            let db = Arc::new(core.db.clone());
            async move {
                let definition = json!({
                    "document": { "dsl": "1.0.3", "namespace": "tests", "name": "db", "version": "1.0.0" },
                    "do": [{ "node": { "call": "core.database", "with": with } }],
                });
                run(db, &definition, json!({})).await
            }
        };
        call(json!({ "operation": "createTable", "table": "t", "columns": [
            { "name": "id", "type": "integer", "primaryKey": true },
            { "name": "done", "type": "boolean" },
        ] }))
        .await
        .unwrap();
        let insert = |id: i64| json!({ "operation": "insert", "table": "t", "dataMode": "defineBelow",
            "valuesToSend": { "id": id, "done": true } });
        assert_eq!(call(insert(1)).await.unwrap(), json!([{ "id": 1, "done": true }]));

        // The second statement repeats the key, so the first must not stay.
        call(json!({ "operation": "transaction", "statements": [insert(2), insert(1)] })).await.unwrap_err();

        for refused in [
            json!({ "operation": "executeQuery", "query": "SELECT * FROM users" }),
            json!({ "operation": "select", "table": "app_settings", "returnAll": true }),
            json!({ "operation": "deleteTable", "table": "credentials", "deleteCommand": "drop" }),
        ] {
            let error = call(refused).await.unwrap_err();
            assert!(error.contains("may not use"), "{error}");
        }

        let rows = call(json!({ "operation": "select", "table": "t", "returnAll": true })).await.unwrap();
        assert_eq!(rows, json!([{ "id": 1, "done": true }]));
    }
}
