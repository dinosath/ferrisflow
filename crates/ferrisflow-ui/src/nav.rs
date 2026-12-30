//! Where the app can go: the rail's destinations, the bottom tabs on a narrow window, and the
//! pages inside them.

use gpui_kit::assets::IconName;

/// A page of the app. Pages never build each other; they emit [`Navigate`] and the
/// workspace decides what to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Route {
    Overview,
    DataTables,
    Pages,
    /// The new-page editor.
    PageNew,
    /// The editor for a stored page, by record id.
    PageEdit(i32),
    /// A stored page, opened to use it: its record id, and the values of its parameters.
    Page(i32, Vec<String>),
    Workflows,
    /// The workflow list with the "new workflow" dialog already open.
    NewWorkflow,
    WorkflowDetail(i32),
    /// Deleted workflows that can be recovered.
    DeletedWorkflows,
    WorkflowEdit(i32),
    /// Runs: every execution.
    Executions,
    /// Runs with one execution selected, from `/workflows/{id}/executions/{execution}`.
    Run(String),
    Plugins,
    /// One installed plugin, by uid.
    PluginDetail(String),
    /// A page a plugin adds: plugin uid, page id, and the values of the page's parameters.
    PluginPage(String, String, Vec<String>),
    /// A view a plugin adds: plugin uid and view id.
    PluginView(String, String),
    /// One record a plugin view shows: plugin uid, view id and the record's id.
    PluginRecord(String, String, String),
    /// The settings hub, on one of its tabs.
    Settings(SettingsTab),
}

/// A tab of the settings hub.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SettingsTab {
    General,
    Appearance,
    AiProviders,
    /// Typed, encrypted connection details workflows read as `$secrets`.
    Connections,
    Credentials,
    /// Workspace values, secret or plain, that workflows read as `$secrets`.
    Variables,
    Account,
}

/// Emitted by a page to go somewhere else.
pub struct Navigate(pub Route);

impl Route {
    /// The rail item that stays highlighted while this page is open.
    pub fn destination(&self) -> Option<Destination> {
        Some(match self {
            Self::Overview => Destination::Overview,
            Self::DataTables => Destination::DataTables,
            Self::Pages | Self::PageNew | Self::PageEdit(_) | Self::Page(..) | Self::PluginPage(..) | Self::PluginView(..)
            | Self::PluginRecord(..) => {
                Destination::Pages
            }
            Self::Workflows
            | Self::NewWorkflow
            | Self::DeletedWorkflows
            | Self::WorkflowDetail(_)
            | Self::WorkflowEdit(_) => Destination::Workflows,
            Self::Executions | Self::Run(_) => Destination::Executions,
            Self::Plugins | Self::PluginDetail(_) => Destination::Plugins,
            Self::Settings(_) => Destination::Settings,
        })
    }

    /// The page a plugin menu item or table row points at, by its web path. `None` for a path the
    /// app has no screen for.
    pub fn from_path(path: &str) -> Option<Self> {
        let path = path.split(['?', '#']).next().unwrap_or_default();
        let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
        match parts.as_slice() {
            [""] => Some(Self::Overview),
            ["workflows"] => Some(Self::Workflows),
            ["workflows", "deleted"] => Some(Self::DeletedWorkflows),
            ["workflows", _, "executions", execution] => Some(Self::Run((*execution).to_owned())),
            // Older links point at Executions, Credentials, Variables, AI settings and Account.
            ["executions"] => Some(Self::Executions),
            ["credentials"] | ["keys"] | ["settings", "credentials"] => {
                Some(Self::Settings(SettingsTab::Credentials))
            }
            ["connections"] | ["settings", "connections"] => Some(Self::Settings(SettingsTab::Connections)),
            ["variables"] | ["settings", "variables"] => Some(Self::Settings(SettingsTab::Variables)),
            ["settings"] => Some(Self::Settings(SettingsTab::General)),
            ["settings", "appearance"] => Some(Self::Settings(SettingsTab::Appearance)),
            ["settings", "ai"] => Some(Self::Settings(SettingsTab::AiProviders)),
            ["settings", "account"] | ["account"] => Some(Self::Settings(SettingsTab::Account)),
            ["plugins"] => Some(Self::Plugins),
            ["plugins", uid] => Some(Self::PluginDetail((*uid).to_owned())),
            ["plugins", uid, "pages", page, params @ ..] => {
                Some(Self::PluginPage((*uid).to_owned(), (*page).to_owned(), page_params(params)))
            }
            ["pages"] => Some(Self::Pages),
            ["pages", id, params @ ..] => Some(Self::Page(id.parse().ok()?, page_params(params))),
            ["plugins", uid, "views", view] => Some(Self::PluginView((*uid).to_owned(), (*view).to_owned())),
            ["plugins", uid, "views", view, id] => {
                Some(Self::PluginRecord((*uid).to_owned(), (*view).to_owned(), (*id).to_owned()))
            }
            _ => None,
        }
    }
}

/// The parameters at the end of a page's path. A path cannot hold every character, so they are encoded.
fn page_params(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|part| ferrisflow_client::format::decode_path_part(part)).collect()
}

/// How the shell arranges itself. A narrow window cannot fit the rail beside a page, so it
/// gets the bottom tabs instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    Rail,
    Tabs,
}

/// Windows narrower than this many pixels get the bottom tabs.
pub const TABS_BELOW_WIDTH: f32 = 760.0;

impl Layout {
    pub fn for_width(width: f32) -> Self {
        if width < TABS_BELOW_WIDTH { Self::Tabs } else { Self::Rail }
    }
}

/// A page with an inspector shows it beside the list from this many pixels; narrower, it goes
/// below the list at full width so neither is squeezed.
pub const INSPECTOR_BESIDE_FROM_WIDTH: f32 = 1100.0;

/// Whether the inspector sits beside the list at this window width.
pub fn inspector_beside(width: f32) -> bool {
    width >= INSPECTOR_BESIDE_FROM_WIDTH
}

/// The bottom tabs on a narrow window, with their labels and the page each one opens.
pub const BOTTOM_TABS: [(&str, Route); 5] = [
    ("Home", Route::Overview),
    ("Runs", Route::Executions),
    ("Build", Route::Workflows),
    ("Plugins", Route::Plugins),
    ("More", Route::Settings(SettingsTab::General)),
];

/// An item in the rail.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Destination {
    Overview,
    Executions,
    Workflows,
    DataTables,
    Pages,
    Plugins,
    Settings,
}

impl Destination {
    /// The rail's order, top to bottom.
    pub const RAIL: [Destination; 7] = [
        Self::Overview,
        Self::Executions,
        Self::Workflows,
        Self::DataTables,
        Self::Pages,
        Self::Plugins,
        Self::Settings,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Overview => "Home",
            Self::Executions => "Runs",
            Self::Workflows => "Workflows",
            Self::DataTables => "Data",
            Self::Pages => "Pages",
            Self::Plugins => "Plugins",
            Self::Settings => "Settings",
        }
    }

    pub fn icon(self) -> IconName {
        match self {
            Self::Overview => IconName::LayoutDashboard,
            Self::Executions => IconName::Clock,
            Self::Workflows => IconName::Workflow,
            Self::DataTables => IconName::Table,
            Self::Pages => IconName::SquarePen,
            Self::Plugins => IconName::Plug,
            Self::Settings => IconName::Settings,
        }
    }

    pub fn route(self) -> Route {
        match self {
            Self::Overview => Route::Overview,
            Self::Executions => Route::Executions,
            Self::Workflows => Route::Workflows,
            Self::DataTables => Route::DataTables,
            Self::Pages => Route::Pages,
            Self::Plugins => Route::Plugins,
            Self::Settings => Route::Settings(SettingsTab::General),
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_inspector_moves_below_the_list_on_a_narrow_window() {
        assert!(super::inspector_beside(1440.0));
        assert!(super::inspector_beside(1100.0));
        assert!(!super::inspector_beside(1099.0));
        assert!(!super::inspector_beside(390.0));
    }

    use super::*;

    #[test]
    fn plugin_paths_lead_to_their_screens() {
        assert_eq!(
            Route::from_path("/plugins/acme.books/pages/books"),
            Some(Route::PluginPage("acme.books".into(), "books".into(), vec![]))
        );
        assert_eq!(
            Route::from_path("/plugins/acme.books/pages/book/7/a%2Fb"),
            Some(Route::PluginPage("acme.books".into(), "book".into(), vec!["7".into(), "a/b".into()]))
        );
        assert_eq!(Route::from_path("/pages/4"), Some(Route::Page(4, vec![])));
        assert_eq!(Route::from_path("/pages/four"), None);
        assert_eq!(
            Route::from_path("/plugins/acme/views/table?tab=1"),
            Some(Route::PluginView("acme".into(), "table".into()))
        );
        assert_eq!(Route::from_path("/plugins/acme"), Some(Route::PluginDetail("acme".into())));
        assert_eq!(
            Route::from_path("/plugins/acme.books/views/book/7"),
            Some(Route::PluginRecord("acme.books".into(), "book".into(), "7".into()))
        );
        assert_eq!(Route::from_path("/"), Some(Route::Overview));
        assert_eq!(Route::from_path("/somewhere/else"), None);
    }

    #[test]
    fn plugin_pages_belong_to_the_pages_destination() {
        assert_eq!(Route::PluginPage("a".into(), "b".into(), vec![]).destination(), Some(Destination::Pages));
        assert_eq!(Route::PluginDetail("a".into()).destination(), Some(Destination::Plugins));
    }

    #[test]
    fn the_old_links_still_resolve_to_their_new_homes() {
        assert_eq!(Route::from_path("/executions"), Some(Route::Executions));
        assert_eq!(Route::from_path("/credentials"), Some(Route::Settings(SettingsTab::Credentials)));
        assert_eq!(Route::from_path("/keys"), Some(Route::Settings(SettingsTab::Credentials)));
        assert_eq!(Route::from_path("/variables"), Some(Route::Settings(SettingsTab::Variables)));
        assert_eq!(Route::from_path("/settings/ai"), Some(Route::Settings(SettingsTab::AiProviders)));
        assert_eq!(Route::from_path("/account"), Some(Route::Settings(SettingsTab::Account)));
    }

    #[test]
    fn a_run_link_opens_runs_with_that_run_selected() {
        let route = Route::from_path("/workflows/3/executions/17").expect("a run link");
        assert_eq!(route, Route::Run("17".into()));
        assert_eq!(route.destination(), Some(Destination::Executions));
        assert_eq!(Route::from_path("/workflows/3/executions"), None);
    }

    #[test]
    fn deleted_workflows_belong_to_workflows() {
        assert_eq!(Route::from_path("/workflows/deleted"), Some(Route::DeletedWorkflows));
        assert_eq!(Route::DeletedWorkflows.destination(), Some(Destination::Workflows));
    }

    #[test]
    fn credentials_and_variables_live_in_settings() {
        assert_eq!(Route::Settings(SettingsTab::Credentials).destination(), Some(Destination::Settings));
        assert_eq!(Route::Settings(SettingsTab::Variables).destination(), Some(Destination::Settings));
        assert!(!Destination::RAIL.iter().any(|destination| destination.label() == "Keys"));
        assert_eq!(Route::Settings(SettingsTab::Appearance).destination(), Some(Destination::Settings));
    }

    #[test]
    fn every_rail_destination_opens_a_page_that_highlights_it() {
        for destination in Destination::RAIL {
            assert_eq!(destination.route().destination(), Some(destination), "{}", destination.label());
        }
    }

    #[test]
    fn a_narrow_window_gets_the_bottom_tabs() {
        assert_eq!(Layout::for_width(1300.0), Layout::Rail);
        assert_eq!(Layout::for_width(760.0), Layout::Rail);
        assert_eq!(Layout::for_width(759.9), Layout::Tabs);
        assert_eq!(Layout::for_width(390.0), Layout::Tabs);
    }

    #[test]
    fn the_bottom_tabs_are_five_labelled_destinations() {
        let labels: Vec<&str> = BOTTOM_TABS.iter().map(|(label, _)| *label).collect();
        assert_eq!(labels, ["Home", "Runs", "Build", "Plugins", "More"]);
    }
}
