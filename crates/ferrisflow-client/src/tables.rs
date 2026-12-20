//! Names for database tables as people read them, and which tables the app keeps for itself.

/// Tables the app keeps for its own bookkeeping. They sit in a collapsed "System" group, so the
/// tables people made stay first.
const SYSTEM: [&str; 10] = [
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
];

/// Whether a table belongs to the app rather than to the people using it.
pub fn is_system_table(table: &str) -> bool {
    SYSTEM.contains(&table)
}

/// A table name for people: `content_entries` becomes `Content entries`. A plugin's prefix such
/// as `local_novels_` is dropped, so the plugin's own word shows.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn internal_tables_are_system_and_the_rest_are_not() {
        assert!(is_system_table("users"));
        assert!(is_system_table("executions"));
        assert!(!is_system_table("local_novels_novel"));
        assert!(!is_system_table("content_entries"));
    }

    #[test]
    fn table_names_read_as_words() {
        assert_eq!(friendly_table_name("content_entries"), "Content entries");
        assert_eq!(friendly_table_name("local_novels_novel"), "Novels novel");
        assert_eq!(friendly_table_name("workflows"), "Workflows");
        assert_eq!(friendly_table_name(""), "");
    }
}
