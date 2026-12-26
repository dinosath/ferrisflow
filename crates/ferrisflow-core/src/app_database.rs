//! Lends Ferrisflow's own database to the `core.database` workflow node.
//!
//! The node writes the SQL; this runs it on the handle the runtime was built with, so what a
//! plugin's install hooks write belongs to the install transaction and is rolled back with it.
//!
//! On PostgreSQL the node's structured operations, which quote every name and bind every value,
//! run on that handle. SQL a workflow writes itself does not: it logs in as the role in
//! [`crate::workflow_role`], outside any transaction of the run.

use ows::service::{FunctionInvoker, FunctionRequest};
use ows_core_nodes::{AppDatabase, AppDialect, AppStatement, Session};
use sea_orm::{
    ConnectionTrait, DatabaseBackend, DatabaseConnection, FromQueryResult, JsonValue, Statement, TransactionSession,
    TransactionTrait,
};
use serde_json::{Map, Value};
use std::{
    future::Future,
    pin::Pin,
    sync::{Arc, Weak},
};

/// The operations for which the node writes the SQL itself.
const STRUCTURED: [&str; 10] = [
    "select", "insert", "update", "upsert", "deleteTable", "listSchemas", "listTables",
    "listColumns", "createTable", "transaction",
];

/// Whether the node or any part of its transaction is something other than [`STRUCTURED`], so
/// that the workflow may be writing SQL itself. No operation means `select`.
fn writes_sql(with: &Map<String, Value>) -> bool {
    let structured = |operation: Option<&Value>| match operation {
        None | Some(Value::Null) => true,
        Some(Value::String(name)) => STRUCTURED.contains(&name.as_str()),
        Some(_) => false,
    };
    let parts = with.get("statements").and_then(Value::as_array);
    !structured(with.get("operation"))
        || !parts.into_iter().flatten().all(|part| structured(part.get("operation")))
}

/// The `core.database` node as workflows get it. It stands in for the node ows registers, to
/// see the parameters after their expressions are evaluated, which is what the node runs.
pub(crate) struct CoreDatabase {
    pub session: Arc<Session>,
    pub backend: DatabaseBackend,
}

impl CoreDatabase {
    async fn call(&self, request: FunctionRequest<'_>) -> Result<Value, String> {
        const NAME: &str = "core.database";
        let input = &request.context.input;
        let variables = request.context.as_variable_map();
        let mut with = Map::new();
        for (key, value) in request.args {
            let value = if ows_core_nodes::is_raw_parameter(NAME, &key) {
                value
            } else {
                resolve(&value, input, &variables)?
            };
            with.insert(key, value);
        }
        let restricted = self.backend == DatabaseBackend::Postgres && writes_sql(&with);
        // The node evaluates its conditions and values itself, with the workflow's variables.
        with.insert("$variables".to_owned(), Value::Object(variables));
        let host = ows_core_nodes::host::Headless::default();
        let restricted = match restricted {
            true => Some(Session::default().with_app_database(Arc::new(RoleDatabase(
                crate::workflow_role::connect().await?,
            )))),
            false => None,
        };
        let session = restricted.as_ref().unwrap_or(&self.session);
        ows_core_nodes::run(NAME, &Value::Object(with), input, session, &host).await
    }
}

#[async_trait::async_trait]
impl FunctionInvoker for CoreDatabase {
    fn evaluates_own_arguments(&self) -> bool {
        true
    }

    async fn invoke(
        &self, request: FunctionRequest<'_>,
    ) -> Result<Value, ows_core::WorkflowError> {
        self.call(request).await.map_err(|detail| {
            // What the database refuses (a duplicate, a missing row) is the caller's doing.
            let mut error = ows::error::runtime_error(detail);
            error.problem.status = 400;
            error
        })
    }
}

/// Evaluates the `${ }` expressions in a parameter, as ows does for the other nodes.
fn resolve(value: &Value, input: &Value, variables: &Map<String, Value>) -> Result<Value, String> {
    Ok(match value {
        Value::String(source)
            if source.trim_start().starts_with("${") && source.trim_end().ends_with('}') =>
        {
            let source = source.trim();
            let source = source[2..source.len() - 1].trim();
            let expression = ows_expressions::parse(source)
                .map_err(|error| format!("invalid expression `{source}`: {error}"))?;
            let mut scope = variables.clone();
            scope.insert("input".to_owned(), input.clone());
            ows_expressions::eval_single(&expression, input, &ows_expressions::Env::new(scope))
                .map_err(|error| error.to_string())?
        }
        Value::Array(values) => Value::Array(
            values.iter().map(|value| resolve(value, input, variables)).collect::<Result<_, _>>()?,
        ),
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(key, value)| Ok((key.clone(), resolve(value, input, variables)?)))
                .collect::<Result<_, String>>()?,
        ),
        other => other.clone(),
    })
}

/// Holds the handle weakly: runtimes keep their functions, and a finished hook must not keep
/// the transaction it ran in from committing.
pub(crate) struct HostDatabase<C> {
    pub db: Weak<C>,
    pub backend: DatabaseBackend,
}

/// Runs the statements, all of them or none when there are several.
async fn answer<C: ConnectionTrait + TransactionTrait>(
    db: &C, statements: Vec<AppStatement>,
) -> Result<Vec<Vec<Value>>, String> {
    let mut answers = Vec::with_capacity(statements.len());
    if statements.len() == 1 {
        for statement in statements {
            answers.push(query(db, statement).await?);
        }
        return Ok(answers);
    }
    let transaction = db.begin().await.map_err(|error| error.to_string())?;
    for statement in statements {
        answers.push(query(&transaction, statement).await?);
    }
    transaction.commit().await.map_err(|error| error.to_string())?;
    Ok(answers)
}

/// A connection logged in as the workflow role.
struct RoleDatabase(DatabaseConnection);

impl AppDatabase for RoleDatabase {
    fn dialect(&self) -> AppDialect {
        AppDialect::Postgres
    }

    fn run(
        &self, statements: Vec<AppStatement>,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<Vec<Value>>, String>> + Send + '_>> {
        Box::pin(answer(&self.0, statements))
    }
}

async fn query<C: ConnectionTrait>(db: &C, statement: AppStatement) -> Result<Vec<Value>, String> {
    crate::protected::check_sql(&statement.sql, db.get_database_backend())?;
    let values = statement.params.iter().map(|value| match value {
        Value::Null => sea_orm::Value::String(None),
        Value::Bool(flag) => (*flag).into(),
        Value::Number(number) => match number.as_i64() {
            Some(whole) => whole.into(),
            None => number.as_f64().unwrap_or_default().into(),
        },
        Value::String(text) => text.clone().into(),
        other => other.to_string().into(),
    });
    let statement = Statement::from_sql_and_values(db.get_database_backend(), statement.sql, values);
    JsonValue::find_by_statement(statement).all(db).await.map_err(|error| error.to_string())
}

impl<C: ConnectionTrait + TransactionTrait + Send + Sync + 'static> AppDatabase for HostDatabase<C> {
    fn dialect(&self) -> AppDialect {
        match self.backend {
            DatabaseBackend::Postgres => AppDialect::Postgres,
            _ => AppDialect::Sqlite,
        }
    }

    fn run(
        &self, statements: Vec<AppStatement>,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<Vec<Value>>, String>> + Send + '_>> {
        Box::pin(async move {
            let db = self.db.upgrade().ok_or("the workflow's database is no longer open")?;
            answer(&*db, statements).await
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn refused(with: Value) -> bool {
        writes_sql(with.as_object().unwrap())
    }

    #[test]
    fn anything_but_the_node_s_own_statements_counts_as_written_sql() {
        for with in [
            json!({ "table": "a" }),
            json!({ "operation": "select", "table": "a" }),
            json!({ "operation": "transaction", "statements": [{ "operation": "insert" }, {}] }),
        ] {
            assert!(!refused(with.clone()), "{with}");
        }
        for with in [
            json!({ "operation": "executeQuery", "query": "SELECT 1" }),
            json!({ "operation": "execute", "query": "SELECT 1" }),
            json!({ "operation": "ExecuteQuery" }),
            json!({ "operation": ["executeQuery"] }),
            json!({ "operation": "transaction", "statements": [{ "operation": "executeQuery" }] }),
        ] {
            assert!(refused(with.clone()), "{with}");
        }
    }
}
