//! Reading every row of a table, writing rows from a file back into one, and deleting a row.

use crate::{
    CoreError, CoreResult,
    protected::is_protected_table,
};
use sea_orm::{
    ConnectionTrait, DatabaseBackend, DatabaseConnection, DbErr, FromQueryResult, JsonValue, Statement,
    TransactionTrait, Value as SqlValue,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Tables Ferrisflow manages itself, on top of the protected ones. They have services that keep
/// them consistent, which rows written from a file would bypass.
const MANAGED: [&str; 5] = ["workflows", "executions", "plugins", "content_types", "content_views"];

/// Whether rows may be written into `table` from a file, or deleted from it one by one. That is only for
/// tables that hold what people and plugins store.
pub fn accepts_import(table: &str) -> bool {
    !is_protected_table(table) && !MANAGED.iter().any(|managed| table.eq_ignore_ascii_case(managed))
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct ImportRequest {
    /// Each row is an object keyed by column.
    pub rows: Vec<Map<String, Value>>,
    /// Overwrite a stored row that has the same `id`. Otherwise the stored row stays as it is.
    #[serde(default)]
    pub replace: bool,
}

/// What an import did, in rows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ImportOutcome {
    pub added: usize,
    pub replaced: usize,
    pub skipped: usize,
}

struct Column {
    name: String,
    /// The declared type in lower case.
    kind: String,
}

fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

async fn columns(db: &impl ConnectionTrait, table: &str) -> CoreResult<Vec<Column>> {
    let backend = db.get_database_backend();
    let statement = if backend == DatabaseBackend::Postgres {
        Statement::from_sql_and_values(
            backend,
            "SELECT column_name::text AS name, data_type::text AS kind FROM information_schema.columns WHERE table_schema = 'public' AND table_name = $1 ORDER BY ordinal_position",
            [table.into()],
        )
    } else {
        Statement::from_string(backend, format!("PRAGMA table_info({})", quoted(table)))
    };
    let kind = if backend == DatabaseBackend::Postgres { "kind" } else { "type" };
    db.query_all_raw(statement)
        .await?
        .into_iter()
        .map(|row| {
            Ok(Column { name: row.try_get("", "name")?, kind: row.try_get::<String>("", kind)?.to_lowercase() })
        })
        .collect::<Result<_, DbErr>>()
        .map_err(CoreError::from)
}

/// Every row of `table`, in the order of its `id` when it has one.
pub(crate) async fn all(db: &DatabaseConnection, table: &str) -> CoreResult<Vec<Value>> {
    let backend = db.get_database_backend();
    let order = if columns(db, table).await?.iter().any(|column| column.name == "id") { " ORDER BY t.\"id\"" } else { "" };
    let table = quoted(table);
    if backend != DatabaseBackend::Postgres {
        let statement = Statement::from_string(backend, format!("SELECT t.* FROM {table} t{order}"));
        return Ok(JsonValue::find_by_statement(statement).all(db).await?);
    }
    // PostgreSQL writes the JSON itself, so that it can read every type back.
    let statement = Statement::from_string(backend, format!("SELECT to_jsonb(t)::text AS record FROM {table} t{order}"));
    db.query_all_raw(statement)
        .await?
        .into_iter()
        .map(|row| {
            let text: String = row.try_get("", "record")?;
            serde_json::from_str(&text).map_err(|error| CoreError::Internal(error.to_string()))
        })
        .collect()
}

/// The column that tells the rows of `table` apart: its primary key when that is one column, or `id`.
async fn key(db: &impl ConnectionTrait, table: &str) -> CoreResult<Option<Column>> {
    let backend = db.get_database_backend();
    let statement = if backend == DatabaseBackend::Postgres {
        Statement::from_sql_and_values(
            backend,
            "SELECT a.attname::text AS name FROM pg_index i \
             JOIN pg_attribute a ON a.attrelid = i.indrelid AND a.attnum = ANY(i.indkey) \
             WHERE i.indisprimary AND i.indrelid = CAST($1 AS text)::regclass",
            [quoted(table).into()],
        )
    } else {
        Statement::from_string(backend, format!("SELECT name FROM pragma_table_info({}) WHERE pk > 0", quoted(table)))
    };
    let rows = db.query_all_raw(statement).await?;
    let names = rows.iter().map(|row| row.try_get::<String>("", "name")).collect::<Result<Vec<_>, _>>()?;
    let name = if let [name] = names.as_slice() { name.as_str() } else { "id" };
    Ok(columns(db, table).await?.into_iter().find(|column| column.name == name))
}

/// The name of the column that rows of `table` are deleted by, or `None` when they can't be: the app
/// keeps the table itself, or nothing tells its rows apart.
pub(crate) async fn deletes_by(db: &DatabaseConnection, table: &str) -> CoreResult<Option<String>> {
    if !accepts_import(table) {
        return Ok(None);
    }
    Ok(key(db, table).await?.map(|column| column.name))
}

/// Delete the row of `table` whose key is `id`.
pub(crate) async fn delete(db: &DatabaseConnection, table: &str, id: &str) -> CoreResult<()> {
    let Some(key) = key(db, table).await? else {
        return Err(CoreError::Invalid(format!("“{table}” has no primary key or id, so one record can’t be told from another.")));
    };
    let not_found = || CoreError::NotFound("This record no longer exists.".to_owned());
    let backend = db.get_database_backend();
    let (test, value): (String, SqlValue) = if backend == DatabaseBackend::Postgres {
        (format!("CAST({} AS text) = $1", quoted(&key.name)), id.into())
    } else {
        // An id that is no value of the column cannot be the id of a row.
        let value = sqlite_value(&key.name, &key.kind, &Value::from(id)).map_err(|_| not_found())?;
        (format!("{} = ?", quoted(&key.name)), value)
    };
    let sql = format!("DELETE FROM {} WHERE {test}", quoted(table));
    let transaction = db.begin().await?;
    let deleted = transaction.execute_raw(Statement::from_sql_and_values(backend, sql, [value])).await;
    match deleted.map_err(|error| CoreError::Invalid(database_reason(&error)))?.rows_affected() {
        0 => Err(not_found()),
        1 => Ok(transaction.commit().await?),
        // Without a primary key an `id` may be there twice. Dropping the transaction puts them back.
        count => Err(CoreError::Conflict(format!("{count} records have this {}, so none was deleted.", key.name))),
    }
}

/// Write `request.rows` into `table`: all of them, or none when one is refused.
pub(crate) async fn import(
    db: &DatabaseConnection, table: &str, request: ImportRequest,
) -> CoreResult<ImportOutcome> {
    let columns = columns(db, table).await?;
    let mut outcome = ImportOutcome::default();
    let transaction = db.begin().await?;
    for (index, mut row) in request.rows.into_iter().enumerate() {
        let refused = |reason: String| CoreError::Invalid(format!("Nothing was imported. Row {}: {reason}", index + 1));
        if row.get("id").is_some_and(Value::is_null) {
            row.remove("id");
        }
        if row.is_empty() {
            return Err(refused("it has no values.".to_owned()));
        }
        if let Some(unknown) = row.keys().find(|key| !columns.iter().any(|column| column.name == **key)) {
            return Err(refused(format!("“{table}” has no column “{unknown}”.")));
        }
        let record = Record::new(transaction.get_database_backend(), table, &columns, row).map_err(refused)?;
        let written = record.write(&transaction, request.replace).await;
        match written.map_err(|error| refused(database_reason(&error)))? {
            Written::Added => outcome.added += 1,
            Written::Replaced => outcome.replaced += 1,
            Written::Skipped => outcome.skipped += 1,
        }
    }
    if outcome.added > 0 && columns.iter().any(|column| column.name == "id") {
        advance_sequence(&transaction, table).await?;
    }
    transaction.commit().await?;
    Ok(outcome)
}

/// What the database said, without the names of the layers it came through.
fn database_reason(error: &DbErr) -> String {
    let text = error.to_string();
    text.rsplit_once("error returned from database: ").map_or(text.as_str(), |(_, reason)| reason).to_owned()
}

/// The ids in the file did not come from PostgreSQL's own counter, which would hand them out again.
async fn advance_sequence(db: &impl ConnectionTrait, table: &str) -> CoreResult<()> {
    let backend = db.get_database_backend();
    if backend != DatabaseBackend::Postgres {
        return Ok(());
    }
    let table = quoted(table);
    let sequence = db
        .query_one_raw(Statement::from_sql_and_values(
            backend,
            "SELECT pg_get_serial_sequence($1::text, 'id') AS name",
            [table.clone().into()],
        ))
        .await?
        .map(|row| row.try_get::<Option<String>>("", "name"))
        .transpose()?
        .flatten();
    if let Some(sequence) = sequence {
        db.query_all_raw(Statement::from_sql_and_values(
            backend,
            format!(
                "SELECT setval($1::text::regclass, highest) FROM (SELECT MAX(\"id\")::bigint AS highest FROM {table}) t \
                 WHERE highest > COALESCE(pg_sequence_last_value($1::text::regclass), 0)"
            ),
            [sequence.into()],
        ))
        .await?;
    }
    Ok(())
}

enum Written {
    Added,
    Replaced,
    Skipped,
}

/// One row as SQL. On PostgreSQL the row travels as one JSON document, which the server turns into
/// the types of the table. SQLite takes a value of any type into any column, so there the values
/// are checked against the declared types here.
struct Record {
    backend: DatabaseBackend,
    table: String,
    names: Vec<String>,
    values: Vec<SqlValue>,
    id: Option<SqlValue>,
}

impl Record {
    fn new(backend: DatabaseBackend, table: &str, columns: &[Column], row: Map<String, Value>) -> Result<Self, String> {
        let names: Vec<String> = row.keys().cloned().collect();
        let (values, id) = if backend == DatabaseBackend::Postgres {
            let document: SqlValue = Value::Object(row.clone()).to_string().into();
            (vec![document.clone()], row.contains_key("id").then_some(document))
        } else {
            let mut values = Vec::with_capacity(row.len());
            for (name, value) in &row {
                let kind = columns.iter().find(|column| column.name == *name).map_or("", |column| &column.kind);
                values.push(sqlite_value(name, kind, value)?);
            }
            let id = names.iter().position(|name| name == "id").map(|at| values[at].clone());
            (values, id)
        };
        Ok(Self { backend, table: quoted(table), names, values, id })
    }

    /// The row as something to select from, on PostgreSQL.
    fn source(&self) -> String {
        format!("jsonb_populate_record(NULL::{}, CAST($1::text AS jsonb)) s", self.table)
    }

    async fn write(&self, db: &impl ConnectionTrait, replace: bool) -> Result<Written, DbErr> {
        if self.is_stored(db).await? {
            if !replace {
                return Ok(Written::Skipped);
            }
            self.update(db).await?;
            return Ok(Written::Replaced);
        }
        let names = self.names.iter().map(|name| quoted(name)).collect::<Vec<_>>().join(", ");
        let sql = if self.backend == DatabaseBackend::Postgres {
            let picked = self.names.iter().map(|name| format!("s.{}", quoted(name))).collect::<Vec<_>>().join(", ");
            format!("INSERT INTO {} ({names}) SELECT {picked} FROM {}", self.table, self.source())
        } else {
            format!("INSERT INTO {} ({names}) VALUES ({})", self.table, vec!["?"; self.names.len()].join(", "))
        };
        db.execute_raw(Statement::from_sql_and_values(self.backend, sql, self.values.clone())).await?;
        Ok(Written::Added)
    }

    async fn is_stored(&self, db: &impl ConnectionTrait) -> Result<bool, DbErr> {
        let Some(id) = self.id.clone() else { return Ok(false) };
        let sql = if self.backend == DatabaseBackend::Postgres {
            format!("SELECT 1 AS found FROM {} t, {} WHERE t.\"id\" = s.\"id\"", self.table, self.source())
        } else {
            format!("SELECT 1 AS found FROM {} WHERE \"id\" = ?", self.table)
        };
        Ok(db.query_one_raw(Statement::from_sql_and_values(self.backend, sql, [id])).await?.is_some())
    }

    async fn update(&self, db: &impl ConnectionTrait) -> Result<(), DbErr> {
        let changed = || self.names.iter().enumerate().filter(|(_, name)| *name != "id");
        if changed().next().is_none() {
            return Ok(());
        }
        let postgres = self.backend == DatabaseBackend::Postgres;
        let assignments = changed()
            .map(|(_, name)| {
                let name = quoted(name);
                if postgres { format!("{name} = s.{name}") } else { format!("{name} = ?") }
            })
            .collect::<Vec<_>>()
            .join(", ");
        let (sql, values) = if postgres {
            let sql = format!("UPDATE {} t SET {assignments} FROM {} WHERE t.\"id\" = s.\"id\"", self.table, self.source());
            (sql, self.values.clone())
        } else {
            let values = changed().map(|(at, _)| self.values[at].clone()).chain(self.id.clone()).collect();
            (format!("UPDATE {} SET {assignments} WHERE \"id\" = ?", self.table), values)
        };
        db.execute_raw(Statement::from_sql_and_values(self.backend, sql, values)).await.map(|_| ())
    }
}

/// `value` for a SQLite column declared as `kind`. Text is read as the type the column needs,
/// because every value in a CSV file is text.
fn sqlite_value(name: &str, kind: &str, value: &Value) -> Result<SqlValue, String> {
    let needs = |what: &str| Err(format!("“{name}” needs {what}, not {value}."));
    if value.is_null() {
        return Ok(SqlValue::String(None));
    }
    let text = value.as_str().map(str::trim);
    if kind.contains("bool") {
        return match (value.as_bool(), value.as_i64(), text.map(str::to_lowercase).as_deref()) {
            (Some(flag), ..) => Ok(flag.into()),
            (_, Some(1), _) | (.., Some("true" | "1")) => Ok(true.into()),
            (_, Some(0), _) | (.., Some("false" | "0")) => Ok(false.into()),
            _ => needs("true or false"),
        };
    }
    if kind.contains("int") {
        return match value.as_i64().or_else(|| text?.parse().ok()) {
            Some(number) => Ok(number.into()),
            None => needs("a whole number"),
        };
    }
    if ["double", "real", "float", "numeric", "decimal"].iter().any(|number| kind.contains(number)) {
        let number = value.as_f64().or_else(|| text?.parse().ok()).filter(|number: &f64| number.is_finite());
        return match number {
            Some(number) => Ok(number.into()),
            None => needs("a number"),
        };
    }
    Ok(match value {
        Value::String(text) => text.clone().into(),
        other => other.to_string().into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{Core, OpenOptions};
    use serde_json::json;

    async fn core() -> Core {
        let options = OpenOptions { database_url: "sqlite::memory:".into(), seed_admin: false };
        let core = Core::open(options).await.unwrap();
        let sql = "CREATE TABLE book (id INTEGER PRIMARY KEY, title TEXT NOT NULL, pages INTEGER, price DOUBLE PRECISION, read BOOLEAN)";
        core.db.execute_unprepared(sql).await.unwrap();
        core
    }

    fn request(rows: Value, replace: bool) -> ImportRequest {
        serde_json::from_value(json!({ "rows": rows, "replace": replace })).unwrap()
    }

    #[tokio::test]
    async fn rows_come_back_as_they_were_written() {
        let core = core().await;
        let rows = json!([
            { "id": 4, "title": "Dune", "pages": 412, "price": 9.5, "read": true },
            { "id": 9, "title": "", "pages": null, "price": null, "read": false },
        ]);
        let outcome = core.workflows().import_records("book", request(rows.clone(), false)).await.unwrap();
        assert_eq!(outcome, ImportOutcome { added: 2, ..Default::default() });
        assert_eq!(core.workflows().all_records("book").await.unwrap()["rows"], rows);
    }

    #[tokio::test]
    async fn text_is_read_as_the_type_of_its_column() {
        let core = core().await;
        let rows = json!([{ "title": "Dune", "pages": "412", "price": "9.5", "read": "TRUE" }]);
        core.workflows().import_records("book", request(rows, false)).await.unwrap();
        let stored = core.workflows().all_records("book").await.unwrap();
        assert_eq!(stored["rows"][0], json!({ "id": 1, "title": "Dune", "pages": 412, "price": 9.5, "read": true }));
    }

    #[tokio::test]
    async fn a_stored_row_is_only_replaced_when_asked() {
        let core = core().await;
        let tables = core.workflows();
        tables.import_records("book", request(json!([{ "id": 1, "title": "Dune", "pages": 412 }]), false)).await.unwrap();
        let newer = json!([{ "id": 1, "title": "Dune Messiah" }, { "id": 2, "title": "Emma" }]);

        let kept = tables.import_records("book", request(newer.clone(), false)).await.unwrap();
        assert_eq!(kept, ImportOutcome { added: 1, replaced: 0, skipped: 1 });
        assert_eq!(tables.all_records("book").await.unwrap()["rows"][0]["title"], "Dune");

        let replaced = tables.import_records("book", request(newer, true)).await.unwrap();
        assert_eq!(replaced, ImportOutcome { added: 0, replaced: 2, skipped: 0 });
        let first = tables.all_records("book").await.unwrap()["rows"][0].clone();
        // A column the file does not name keeps its value.
        assert_eq!((&first["title"], &first["pages"]), (&json!("Dune Messiah"), &json!(412)));
    }

    #[tokio::test]
    async fn one_refused_row_keeps_every_row_out() {
        let core = core().await;
        for (bad, reason) in [
            (json!({ "title": "x", "author": "y" }), "no column “author”"),
            (json!({ "title": "x", "pages": "many" }), "“pages” needs a whole number"),
            (json!({ "title": "x", "read": 7 }), "“read” needs true or false"),
            (json!({ "title": null }), "NOT NULL"),
            (json!({}), "no values"),
        ] {
            let rows = json!([{ "title": "Dune" }, bad]);
            let error = core.workflows().import_records("book", request(rows, false)).await.unwrap_err().to_string();
            assert!(error.contains("Row 2") && error.contains(reason), "{error}");
        }
        assert_eq!(core.workflows().all_records("book").await.unwrap()["rows"], json!([]));
    }

    #[tokio::test]
    async fn a_record_is_deleted_by_its_key() {
        let core = core().await;
        core.db.execute_unprepared("CREATE TABLE shelf (code TEXT PRIMARY KEY, room TEXT)").await.unwrap();
        let tables = core.workflows();
        tables.import_records("book", request(json!([{ "id": 1, "title": "Dune" }, { "id": 10, "title": "Emma" }]), false)).await.unwrap();
        tables.import_records("shelf", request(json!([{ "code": "it's" }, { "code": "b" }]), false)).await.unwrap();
        assert_eq!(tables.database_records("book").await.unwrap()["key"], "id");
        assert_eq!(tables.database_records("shelf").await.unwrap()["key"], "code");
        tables.delete_record("book", "1").await.unwrap();
        tables.delete_record("shelf", "it's").await.unwrap();
        assert_eq!(tables.all_records("book").await.unwrap()["rows"][0]["title"], "Emma");
        assert_eq!(tables.all_records("shelf").await.unwrap()["rows"], json!([{ "code": "b", "room": null }]));
        for gone in ["1", "1 OR 1=1", ""] {
            assert!(matches!(tables.delete_record("book", gone).await, Err(CoreError::NotFound(_))), "{gone}");
        }
    }

    #[tokio::test]
    async fn records_that_cannot_be_told_apart_are_not_deleted() {
        let core = core().await;
        core.db.execute_unprepared("CREATE TABLE reading (at TEXT, value INTEGER)").await.unwrap();
        core.db.execute_unprepared("CREATE TABLE twice (id INTEGER, name TEXT)").await.unwrap();
        core.db.execute_unprepared("CREATE TABLE pair (a INTEGER, b INTEGER, PRIMARY KEY (a, b))").await.unwrap();
        core.db.execute_unprepared("INSERT INTO twice VALUES (1, 'a'), (1, 'b'), (2, 'c')").await.unwrap();
        let tables = core.workflows();
        for table in ["reading", "pair"] {
            assert!(tables.database_records(table).await.unwrap()["key"].is_null(), "{table}");
            assert!(tables.delete_record(table, "1").await.unwrap_err().to_string().contains("no primary key"), "{table}");
        }
        assert!(matches!(tables.delete_record("twice", "1").await, Err(CoreError::Conflict(_))));
        assert_eq!(tables.all_records("twice").await.unwrap()["rows"].as_array().unwrap().len(), 3);
        tables.delete_record("twice", "2").await.unwrap();
    }

    /// A table a later migration adds must be put in one of the lists, or be named here.
    #[tokio::test]
    async fn tables_of_the_app_take_no_rows_from_a_file() {
        let options = OpenOptions { database_url: "sqlite::memory:".into(), seed_admin: false };
        let core = Core::open(options).await.unwrap();
        let (_, tables) = crate::db_triggers::list_tables(&core.db).await.unwrap();
        let open: Vec<_> = tables.iter().filter(|table| accepts_import(table)).collect();
        assert_eq!(open, ["content_entries"]);
        for table in ["users", "workflows", "public.app_settings"] {
            let refused = core.workflows().import_records(table, request(json!([{ "id": 1 }]), true)).await;
            assert!(refused.is_err(), "{table}");
            assert!(matches!(core.workflows().delete_record(table, "1").await, Err(CoreError::Forbidden(_))), "{table}");
            assert!(core.workflows().database_records(table).await.unwrap()["key"].is_null(), "{table}");
        }
    }
}
