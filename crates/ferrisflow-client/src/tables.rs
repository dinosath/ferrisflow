//! Names for database tables as people read them, and which tables the app keeps for itself.

/// Tables the app keeps for its own bookkeeping. They sit in a collapsed "System" group, so the
/// tables people made stay first.
const SYSTEM: [&str; 11] = [
    "app_settings",
    "ai_providers",
    "users",
    "executions",
    "execution_logs",
    "database_events",
    "database_trigger_registry",
    "plugins",
    "content_types",
    "content_views",
    "workflow_revisions",
];

/// Whether a table belongs to the app rather than to the people using it.
pub fn is_system_table(table: &str) -> bool {
    SYSTEM.contains(&table)
}

/// Tables with their own way in and out, or whose rows must not end up in a file.
const MANAGED: [&str; 3] = ["workflows", "credentials", "variables"];

/// Whether a table's rows can be exported to a file and imported from one. PostgreSQL lists its
/// tables with their schema.
pub fn is_transferable(table: &str) -> bool {
    let table = table.strip_prefix("public.").unwrap_or(table);
    !is_system_table(table) && !MANAGED.contains(&table)
}

/// A table name for people: `content_entries` becomes `Content entries`. A plugin's prefix such
/// as `local_library_` is dropped, so the plugin's own word shows.
pub fn friendly_table_name(table: &str) -> String {
    let trimmed = table.strip_prefix("local_").unwrap_or(table);
    let words: Vec<&str> = trimmed.split('_').filter(|word| !word.is_empty()).collect();
    let joined = words.join(" ");
    let mut chars = joined.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// The name a page or view shows for its content type: `core.page` reads as "Page", and a plugin's
/// `local_library_book` reads as "Library book".
pub fn source_label(source: &str) -> String {
    let table = source.replace('.', "_");
    let table = table.strip_prefix("core_").unwrap_or(&table);
    friendly_table_name(table)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_types_read_as_words() {
        assert_eq!(source_label("core.page"), "Page");
        assert_eq!(source_label("local_library_book"), "Library book");
        assert_eq!(source_label("content_entries"), "Content entries");
    }

    #[test]
    fn internal_tables_are_system_and_the_rest_are_not() {
        assert!(is_system_table("users"));
        assert!(is_system_table("executions"));
        assert!(!is_system_table("local_library_book"));
        assert!(!is_system_table("content_entries"));
    }

    #[test]
    fn only_tables_with_peoples_data_are_transferable() {
        assert!(is_transferable("article"));
        assert!(is_transferable("public.article"));
        assert!(is_transferable("content_entries"));
        for table in ["users", "public.users", "workflows", "credentials", "variables"] {
            assert!(!is_transferable(table), "{table}");
        }
    }

    #[test]
    fn table_names_read_as_words() {
        assert_eq!(friendly_table_name("content_entries"), "Content entries");
        assert_eq!(friendly_table_name("local_library_book"), "Library book");
        assert_eq!(friendly_table_name("workflows"), "Workflows");
        assert_eq!(friendly_table_name(""), "");
    }
}
