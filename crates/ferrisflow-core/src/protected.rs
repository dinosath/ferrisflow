//! What workflows may not touch in Ferrisflow's own database.
//!
//! Anyone who may write a workflow may write SQL, so without this they could read password
//! hashes, make themselves an administrator or move a stored secret somewhere else. The tables
//! below are reached only through the services that check who is asking.

use sea_orm::DatabaseBackend;

/// Accounts and their password hashes, the settings that hold the administrator's, stored
/// secrets, AI providers (whose key goes to whatever address they name), the rows that database triggers copied,
/// the history workflows are recovered from, and what the server itself relies on to
/// manage those triggers and its own schema.
pub const TABLES: [&str; 9] = [
    "users",
    "app_settings",
    "credentials",
    "variables",
    "ai_providers",
    "database_events",
    "database_trigger_registry",
    "seaql_migrations",
    "workflow_revisions",
];

/// Whether `name`, with or without a schema, is one of [`TABLES`].
pub fn is_protected_table(name: &str) -> bool {
    let table = name.rsplit('.').next().unwrap_or(name).trim_matches('"');
    TABLES.iter().any(|protected| table.eq_ignore_ascii_case(protected))
}

/// Refuse SQL that names a protected table, or that could reach one without naming it.
///
/// The text is not parsed: every word counts, whether it is an identifier, a string or a
/// comment, so no way of quoting gets past. A column that shares a protected name is refused
/// too. SQLite has no way to build a statement from a string, which makes this complete there.
/// PostgreSQL has many, so there hand-written SQL runs as a role without rights on these tables
/// (see `workflow_role`) and this checks the names in the statements the node writes. The other
/// refusals are a second line of defence.
pub(crate) fn check_sql(sql: &str, backend: DatabaseBackend) -> Result<(), String> {
    let lower = sql.to_ascii_lowercase();
    let words: Vec<&str> =
        lower.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).filter(|w| !w.is_empty()).collect();
    if let Some(table) = words.iter().find(|word| TABLES.contains(word)) {
        return Err(format!("Workflows may not use the `{table}` table."));
    }
    let refused = if backend == DatabaseBackend::Postgres {
        // Unicode escapes spell a name indirectly, and comments hide how a statement starts.
        ["u&", "--", "/*"].iter().any(|text| lower.contains(text))
            || words.first().is_some_and(|first| ["do", "set", "reset", "copy", "call", "prepare", "execute"].contains(first))
            // The workflow role could otherwise change its own password or session defaults.
            || (words.first() == Some(&"alter") && words.get(1).is_some_and(|next| ["role", "user"].contains(next)))
            || (words.first() == Some(&"create")
                && words.iter().take(4).any(|word| ["function", "procedure", "rule", "trigger"].contains(word)))
            || words.iter().any(|word| {
                word.starts_with("pg_") || word.starts_with("dblink") || word.starts_with("lo_") || word.contains("_to_xml")
            })
    } else {
        // Each of these reaches the file or its schema underneath the table names.
        words
            .iter()
            .any(|word| ["attach", "detach", "vacuum", "writable_schema", "load_extension", "sqlite_dbpage"].contains(word))
    };
    if refused {
        return Err("Workflows may not run this kind of statement.".to_owned());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use DatabaseBackend::{Postgres, Sqlite};

    #[test]
    fn a_protected_table_is_refused_however_it_is_written() {
        for sql in [
            "SELECT * FROM users",
            "select * from \"USERS\"",
            "SELECT * FROM [users]",
            "SELECT * FROM `app_settings`",
            "SELECT * FROM main.'credentials'",
            "UPDATE/**/variables SET value = ?",
            "CREATE VIEW v AS SELECT password_hash FROM users",
            "CREATE TRIGGER t AFTER INSERT ON workflow BEGIN DELETE FROM users; END",
            "SELECT 1; DELETE FROM users",
        ] {
            for backend in [Sqlite, Postgres] {
                assert!(check_sql(sql, backend).is_err(), "{sql}");
            }
        }
        assert!(is_protected_table("public.Users") && is_protected_table("app_settings"));
        assert!(!is_protected_table("users_archive"));
    }

    #[test]
    fn statements_that_get_round_the_names_are_refused() {
        for sql in ["ATTACH DATABASE 'x' AS y", "VACUUM INTO '/tmp/copy'", "PRAGMA writable_schema = ON"] {
            assert!(check_sql(sql, Sqlite).is_err(), "{sql}");
        }
        for sql in [
            "DO $$ BEGIN EXECUTE 'select * from us' || 'ers'; END $$",
            "SELECT * FROM U&\"\\0075sers\"",
            "SELECT database_to_xml(true, true, '')",
            "SELECT query_to_xml('select * from us' || 'ers', true, true, '')",
            "SELECT most_common_vals FROM pg_stats",
            "CREATE OR REPLACE FUNCTION f() RETURNS void",
            "SET ROLE postgres",
            "ALTER ROLE current_user PASSWORD 'x'",
            "/* x */ DO 'y'",
        ] {
            assert!(check_sql(sql, Postgres).is_err(), "{sql}");
        }
    }

    #[test]
    fn ordinary_statements_pass() {
        for sql in [
            "SELECT * FROM content_entries WHERE content_type_uid = ?",
            "INSERT INTO \"products\" (\"name\") VALUES ($1) ON CONFLICT (\"id\") DO UPDATE SET \"name\" = $1",
            "CREATE TABLE IF NOT EXISTS \"products\" (\"id\" integer)",
            "SELECT column_name FROM information_schema.columns WHERE table_name = $1",
            "SELECT name FROM pragma_table_info(?)",
        ] {
            for backend in [Sqlite, Postgres] {
                assert!(check_sql(sql, backend).is_ok(), "{sql}");
            }
        }
    }
}
