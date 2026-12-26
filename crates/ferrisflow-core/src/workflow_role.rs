//! A second PostgreSQL role for the SQL that workflows write themselves.
//!
//! Functions such as `ts_stat` run SQL that arrives as a string, so no check of a statement's
//! text can tell which tables it reads. PostgreSQL can: hand-written SQL logs in as this role,
//! which has no rights on the protected tables. It is a login of its own, because a session
//! that only switched roles could switch back.
//!
//! `FERRISFLOW_WORKFLOW_DATABASE_URL` names the role. Without it, the server makes one for itself
//! if its own role may create roles. When there is no role, or it can do too much, hand-written
//! SQL is refused.

use crate::{protected::TABLES, vault::Vault};
use sea_orm::{
    ConnectOptions, ConnectionTrait, Database, DatabaseBackend, DatabaseConnection, Statement,
};
use std::sync::RwLock;
use url::Url;

pub const ENV: &str = "FERRISFLOW_WORKFLOW_DATABASE_URL";

/// The login of the role the server made for itself.
static OWN: RwLock<Option<String>> = RwLock::new(None);

fn url() -> Option<String> {
    std::env::var(ENV)
        .ok()
        .filter(|url| !url.trim().is_empty())
        .or_else(|| OWN.read().ok().and_then(|own| own.clone()))
}

/// A single connection that logs no statements, as some here carry a password.
async fn quiet(url: String) -> Result<DatabaseConnection, sea_orm::DbErr> {
    let mut options = ConnectOptions::new(url);
    options.max_connections(1).sqlx_logging(false);
    Database::connect(options).await
}

/// Creates, or takes over after a restart, a workflow role of the server's own and returns its
/// login, or `None` when the server's role may not create roles.
async fn create(database_url: &str, vault: &Vault) -> Result<Option<String>, String> {
    let failed = |error: sea_orm::DbErr| error.to_string();
    let server = quiet(database_url.to_owned()).await.map_err(failed)?;
    let may = value(
        &server,
        "SELECT (rolsuper OR rolcreaterole)::text AS value FROM pg_roles WHERE rolname = current_user"
            .into(),
    )
    .await
    .map_err(failed)?;
    if may.as_deref() != Some("true") {
        return Ok(None);
    }
    let database = value(&server, "SELECT current_database()::text AS value".into())
        .await
        .map_err(failed)?
        .ok_or("the database has no name")?;
    // Roles belong to the whole server, so each database gets its own.
    let role: String = format!("ferrisflow_workflow_{database}").chars().take(63).collect();
    let quoted = role.replace('"', "\"\"");
    let literal = role.replace('\'', "''");
    let password = vault.derived_password(&role);
    let exists = value(&server, format!("SELECT 'yes' AS value FROM pg_roles WHERE rolname = '{literal}'"))
        .await
        .map_err(failed)?
        .is_some();
    let statement = if exists {
        format!("ALTER ROLE \"{quoted}\" WITH LOGIN PASSWORD '{password}'")
    } else {
        format!(
            "CREATE ROLE \"{quoted}\" LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE PASSWORD '{password}'"
        )
    };
    server.execute_unprepared(&statement).await.map_err(failed)?;

    // The default database is the one named after the user, so it has to be written out.
    let mut url = Url::parse(database_url).map_err(|error| error.to_string())?;
    let kept: Vec<(String, String)> = url
        .query_pairs()
        .filter(|(key, _)| !["user", "password", "dbname"].contains(&key.as_ref()))
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect();
    url.set_query(None);
    if !kept.is_empty() {
        url.query_pairs_mut().extend_pairs(kept);
    }
    url.set_path(&database);
    url.set_username(&role).map_err(|()| "DATABASE_URL names no host")?;
    url.set_password(Some(&password)).map_err(|()| "DATABASE_URL names no host")?;
    Ok(Some(url.into()))
}

async fn value(db: &DatabaseConnection, sql: String) -> Result<Option<String>, sea_orm::DbErr> {
    let statement = Statement::from_string(DatabaseBackend::Postgres, sql);
    db.query_one_raw(statement).await?.map(|row| row.try_get::<String>("", "value")).transpose()
}

/// Logs in as the workflow role, and refuses to hand the connection out if the role can reach a
/// protected table. Every connection is checked, so a later change of rights counts at once, and
/// none is reused, so what one workflow sets on its session does not reach the next.
pub(crate) async fn connect() -> Result<DatabaseConnection, String> {
    let url = url().ok_or_else(|| {
        format!(
            "Workflows may not write their own SQL against Ferrisflow's PostgreSQL database until \
             {ENV} names a role for it, or the server's role may create one. Use select, insert, update, upsert or deleteTable."
        )
    })?;
    let failed = |error: sea_orm::DbErr| {
        tracing::warn!(%error, "could not use the workflow database role");
        format!("Could not log in with {ENV}.")
    };
    let db = quiet(url).await.map_err(failed)?;
    let tables = TABLES.map(|table| format!("'{table}'")).join(", ");
    let check = format!(
        "SELECT CASE WHEN to_regclass('public.users') IS NULL \
           OR rolsuper OR rolcreaterole OR rolbypassrls \
           OR pg_has_role('pg_read_server_files', 'MEMBER') \
           OR pg_has_role('pg_write_server_files', 'MEMBER') \
           OR pg_has_role('pg_execute_server_program', 'MEMBER') \
           OR EXISTS (SELECT 1 FROM pg_tables WHERE schemaname = 'public' AND tablename IN ({tables}) \
             AND (pg_has_role(tableowner, 'MEMBER') \
               OR has_any_column_privilege(format('public.%I', tablename), 'SELECT, INSERT, UPDATE, REFERENCES') \
               OR has_table_privilege(format('public.%I', tablename), 'DELETE, TRUNCATE, TRIGGER'))) \
           THEN 'too much' ELSE 'limited' END AS value \
         FROM pg_roles WHERE rolname = current_user"
    );
    if value(&db, check).await.map_err(failed)?.as_deref() != Some("limited") {
        return Err(format!(
            "The role in {ENV} can do more than a workflow may, so it is not used."
        ));
    }
    Ok(db)
}

/// Gives the workflow role the tables it may use, and takes the protected ones back. Runs after
/// the migrations, as the role that owns the tables.
pub(crate) async fn prepare(db: &DatabaseConnection, database_url: &str, vault: Option<&Vault>) {
    if db.get_database_backend() != DatabaseBackend::Postgres {
        return;
    }
    if std::env::var(ENV).is_ok_and(|url| !url.trim().is_empty()) {
        // The administrator's choice.
    } else if let Some(vault) = vault {
        match create(database_url, vault).await {
            Ok(own) => {
                if let Ok(mut slot) = OWN.write() {
                    *slot = own;
                }
            }
            Err(error) => tracing::warn!(%error, "could not create a workflow database role"),
        }
    }
    if url().is_none() {
        tracing::warn!("workflows cannot write their own SQL until {ENV} names a role");
        return;
    }
    if let Err(error) = grant(db).await {
        tracing::warn!(%error, "could not set up the workflow database role");
    }
    if let Err(error) = connect().await {
        tracing::warn!(%error, "workflows cannot write their own SQL");
    }
}

async fn grant(db: &DatabaseConnection) -> Result<(), String> {
    let failed = |error: sea_orm::DbErr| error.to_string();
    let workflow = quiet(url().unwrap_or_default()).await.map_err(failed)?;
    let role = value(&workflow, "SELECT current_user::text AS value".into())
        .await
        .map_err(failed)?
        .ok_or("the role has no name")?;
    let role = format!("\"{}\"", role.replace('"', "\"\""));
    let mut statements = vec![
        format!("GRANT USAGE ON SCHEMA public TO {role}"),
        format!("GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA public TO {role}"),
        format!("GRANT USAGE, SELECT ON ALL SEQUENCES IN SCHEMA public TO {role}"),
        format!(
            "ALTER DEFAULT PRIVILEGES IN SCHEMA public GRANT SELECT, INSERT, UPDATE, DELETE ON TABLES TO {role}"
        ),
        format!("ALTER DEFAULT PRIVILEGES IN SCHEMA public GRANT USAGE, SELECT ON SEQUENCES TO {role}"),
    ];
    statements.extend(TABLES.map(|table| {
        format!(
            "DO $$ BEGIN IF to_regclass('public.{table}') IS NOT NULL THEN \
             REVOKE ALL ON public.{table} FROM {role}, PUBLIC; END IF; END $$"
        )
    }));
    // Triggers installed by earlier versions run with the writer's rights, which this role
    // does not have on `database_events`.
    statements.push(
        "DO $$ DECLARE name regprocedure; BEGIN \
         FOR name IN SELECT oid::regprocedure FROM pg_proc WHERE proname LIKE 'ff\\_db\\_event\\_fn\\_%' LOOP \
         EXECUTE format('ALTER FUNCTION %s SECURITY DEFINER SET search_path = public, pg_temp', name); \
         EXECUTE format('REVOKE ALL ON FUNCTION %s FROM PUBLIC', name); \
         END LOOP; END $$"
            .to_owned(),
    );
    for statement in statements {
        db.execute_unprepared(&statement).await.map_err(failed)?;
    }
    Ok(())
}
