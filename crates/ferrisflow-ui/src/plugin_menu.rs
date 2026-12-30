//! The navigation entries plugins declare under `menuItems`, and the signal that the set of plugins changed.

use crate::{nav::Route, theme};
use ferrisflow_client::{Backend, MenuItem};
use gpui_kit::assets::IconName;
use gpui_kit::{App, Global};
use std::rc::Rc;

/// Bumped whenever a plugin is installed, updated, turned on or off, or removed. The shell watches it to
/// reload the navigation, and the theme catalogue is reloaded with it.
pub struct PluginsRevision(u64);

impl Global for PluginsRevision {}

/// Call after anything that changes which plugins are enabled.
pub fn changed(backend: Rc<dyn Backend>, cx: &mut App) {
    let next = cx.try_global::<PluginsRevision>().map_or(1, |revision| revision.0 + 1);
    cx.set_global(PluginsRevision(next));
    theme::reload_catalogue(backend, cx);
}

/// Where an entry leads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// A screen of this app.
    Page(Route),
    /// An address outside the app.
    Link(String),
}

/// Where a menu entry leads. `None` for a path the app has no screen for, so the entry is left out
/// rather than shown as a button that does nothing.
pub fn target(item: &MenuItem) -> Option<Target> {
    if item.path.starts_with("https://") {
        return Some(Target::Link(item.path.clone()));
    }
    Route::from_path(&item.path).map(Target::Page)
}

/// The icon for a plugin's `icon` name. Names the app has no icon for get the plug.
pub fn icon(name: Option<&str>) -> IconName {
    match name.map(str::to_ascii_lowercase).as_deref() {
        Some("table" | "database") => IconName::Table,
        Some("workflow") => IconName::Workflow,
        Some("key") => IconName::Key,
        Some("settings") => IconName::Settings,
        Some("clock" | "history") => IconName::Clock,
        Some("dashboard" | "home") => IconName::LayoutDashboard,
        Some("page" | "edit" | "pen") => IconName::SquarePen,
        _ => IconName::Plug,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(path: &str) -> MenuItem {
        MenuItem {
            plugin_uid: "acme.menu".into(),
            plugin_name: "Menu".into(),
            label: "Board".into(),
            path: path.into(),
            icon: None,
            position: 0,
        }
    }

    #[test]
    fn an_entry_leads_to_a_screen_a_link_or_nowhere() {
        assert_eq!(
            target(&item("/plugins/acme.menu/pages/home")),
            Some(Target::Page(Route::PluginPage("acme.menu".into(), "home".into(), vec![])))
        );
        assert_eq!(target(&item("/workflows")), Some(Target::Page(Route::Workflows)));
        assert_eq!(
            target(&item("https://example.com/docs")),
            Some(Target::Link("https://example.com/docs".into()))
        );
        assert_eq!(target(&item("/no/such/screen")), None);
    }

    #[test]
    fn a_known_icon_name_picks_its_icon_and_the_rest_get_the_plug() {
        assert!(matches!(icon(Some("table")), IconName::Table));
        assert!(matches!(icon(Some("Table")), IconName::Table));
        assert!(matches!(icon(Some("rocket")), IconName::Plug));
        assert!(matches!(icon(None), IconName::Plug));
    }
}
