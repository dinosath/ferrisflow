//! Grouping a list of items by the plugin that provides them, for lists shown in sections.

/// Groups `items` by the plugin each one belongs to. A group is `Some(plugin)` or `None` for items
/// made in the workspace. The workspace group comes first, so the user's own work is never pushed
/// below a long plugin section; plugin groups follow, in the order their first item appears.
/// Within a group, items keep their order.
pub fn group_by_plugin<T>(items: &[T], plugin_of: impl Fn(&T) -> Option<String>) -> Vec<(Option<String>, Vec<&T>)> {
    let mut groups: Vec<(Option<String>, Vec<&T>)> = Vec::new();
    for item in items {
        let plugin = plugin_of(item);
        match groups.iter_mut().find(|(key, _)| *key == plugin) {
            Some((_, members)) => members.push(item),
            None => groups.push((plugin, vec![item])),
        }
    }
    // Stable sort: the workspace group (None) moves to the front, other groups keep their order.
    groups.sort_by_key(|(plugin, _)| plugin.is_some());
    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(item: &(&str, Option<&str>)) -> Option<String> {
        item.1.map(str::to_owned)
    }

    #[test]
    fn items_group_under_their_plugin_in_first_seen_order() {
        let items = [("a", Some("novels")), ("b", Some("content")), ("c", Some("novels"))];
        let groups = group_by_plugin(&items, group);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].0.as_deref(), Some("novels"));
        assert_eq!(groups[0].1.iter().map(|item| item.0).collect::<Vec<_>>(), vec!["a", "c"]);
        assert_eq!(groups[1].0.as_deref(), Some("content"));
    }

    #[test]
    fn workspace_items_come_first_whatever_their_position() {
        let items = [("a", Some("novels")), ("mine", None), ("also mine", None)];
        let groups = group_by_plugin(&items, group);
        assert_eq!(groups[0].0, None);
        assert_eq!(groups[0].1.len(), 2);
        assert_eq!(groups[1].0.as_deref(), Some("novels"));
    }

    #[test]
    fn no_items_means_no_groups() {
        let items: [(&str, Option<&str>); 0] = [];
        assert!(group_by_plugin(&items, group).is_empty());
    }
}
