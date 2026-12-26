//! Lends Ferrisflow's own database to the `core.database` workflow node.
//!
//! The node writes the SQL; this runs it on the handle the runtime was built with, so what a
//! plugin's install hooks write belongs to the install transaction and is rolled back with it.

use ows_core_nodes::{AppDatabase, AppDialect, AppStatement};
use sea_orm::{
    ConnectionTrait, DatabaseBackend, FromQueryResult, JsonValue, Statement, TransactionSession,
    TransactionTrait,
};
use serde_json::Value;
use std::{future::Future, pin::Pin, sync::Weak};

/// Holds the handle weakly: runtimes keep their functions, and a finished hook must not keep
/// the transaction it ran in from committing.
pub(crate) struct HostDatabase<C> {
    pub db: Weak<C>,
    pub backend: DatabaseBackend,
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
            let mut answers = Vec::with_capacity(statements.len());
            if statements.len() == 1 {
                for statement in statements {
                    answers.push(query(&*db, statement).await?);
                }
                return Ok(answers);
            }
            let transaction = db.begin().await.map_err(|error| error.to_string())?;
            for statement in statements {
                answers.push(query(&transaction, statement).await?);
            }
            transaction.commit().await.map_err(|error| error.to_string())?;
            Ok(answers)
        })
    }
}
