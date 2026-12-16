//! Where the app can go: sidebar destinations and the pages inside them.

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
    Workflows,
    /// The workflow list with the "new workflow" dialog already open.
    NewWorkflow,
    WorkflowDetail(i32),
    WorkflowEdit(i32),
    Executions,
    Credentials,
    Variables,
    Plugins,
    /// One installed plugin, by uid.
    PluginDetail(String),
    /// A page a plugin adds: plugin uid and page id.
    PluginPage(String, String),
    /// A view a plugin adds: plugin uid and view id.
    PluginView(String, String),
    /// One content type, by uid.
    ContentType(String),
    /// One novel, by id.
    Novel(String),
    AiSettings,
    Account,
}

/// Emitted by a page to go somewhere else.
pub struct Navigate(pub Route);

impl Route {
    /// The sidebar item that stays highlighted while this page is open. Pages a plugin adds belong
    /// to the plugin's own menu entry instead.
    pub fn destination(&self) -> Option<Destination> {
        Some(match self {
            Self::Overview => Destination::Overview,
            Self::DataTables => Destination::DataTables,
            Self::Pages | Self::PageNew | Self::PageEdit(_) => Destination::Pages,
            Self::Workflows | Self::NewWorkflow | Self::WorkflowDetail(_) | Self::WorkflowEdit(_) => {
                Destination::Workflows
            }
            Self::Executions => Destination::Executions,
            Self::Credentials => Destination::Credentials,
            Self::Variables => Destination::Variables,
            Self::Plugins | Self::PluginDetail(_) => Destination::Plugins,
            Self::AiSettings => Destination::AiSettings,
            Self::Account => Destination::Account,
            Self::ContentType(_) => Destination::DataTables,
            Self::PluginPage(..) | Self::PluginView(..) | Self::Novel(_) => return None,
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
            ["executions"] => Some(Self::Executions),
            ["plugins"] => Some(Self::Plugins),
            ["plugins", uid] => Some(Self::PluginDetail((*uid).to_owned())),
            ["plugins", uid, "pages", page] => Some(Self::PluginPage((*uid).to_owned(), (*page).to_owned())),
            ["plugins", uid, "views", view] => Some(Self::PluginView((*uid).to_owned(), (*view).to_owned())),
            ["content-types", uid] => Some(Self::ContentType((*uid).to_owned())),
            ["novels", id] => Some(Self::Novel((*id).to_owned())),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugin_paths_lead_to_their_screens() {
        assert_eq!(
            Route::from_path("/plugins/local.novels/pages/local_novels_novel"),
            Some(Route::PluginPage("local.novels".into(), "local_novels_novel".into()))
        );
        assert_eq!(
            Route::from_path("/plugins/acme/views/table?tab=1"),
            Some(Route::PluginView("acme".into(), "table".into()))
        );
        assert_eq!(Route::from_path("/plugins/acme"), Some(Route::PluginDetail("acme".into())));
        assert_eq!(Route::from_path("/content-types/article"), Some(Route::ContentType("article".into())));
        assert_eq!(Route::from_path("/novels/7"), Some(Route::Novel("7".into())));
        assert_eq!(Route::from_path("/"), Some(Route::Overview));
        assert_eq!(Route::from_path("/somewhere/else"), None);
    }

    #[test]
    fn plugin_pages_have_no_sidebar_destination() {
        assert_eq!(Route::PluginPage("a".into(), "b".into()).destination(), None);
        assert_eq!(Route::PluginDetail("a".into()).destination(), Some(Destination::Plugins));
    }
}

/// An item in the sidebar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Destination {
    Overview,
    DataTables,
    Pages,
    Workflows,
    Executions,
    Credentials,
    Variables,
    Plugins,
    AiSettings,
    Account,
}

impl Destination {
    /// Destinations are nouns, and the sidebar group already names the section.
    pub fn label(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::DataTables => "Data tables",
            Self::Pages => "Pages",
            Self::Workflows => "Workflows",
            Self::Executions => "Executions",
            Self::Credentials => "Credentials",
            Self::Variables => "Variables",
            Self::Plugins => "Plugins",
            Self::AiSettings => "AI integration",
            Self::Account => "Account",
        }
    }

    pub fn icon(self) -> IconName {
        match self {
            Self::Overview => IconName::LayoutDashboard,
            Self::DataTables => IconName::Table,
            Self::Pages => IconName::LayoutDashboard,
            Self::Workflows => IconName::Workflow,
            Self::Executions => IconName::Clock,
            Self::Credentials => IconName::Key,
            Self::Variables => IconName::Variable,
            Self::Plugins => IconName::Plug,
            Self::AiSettings => IconName::Sparkles,
            Self::Account => IconName::User,
        }
    }

    pub fn route(self) -> Route {
        match self {
            Self::Overview => Route::Overview,
            Self::DataTables => Route::DataTables,
            Self::Pages => Route::Pages,
            Self::Workflows => Route::Workflows,
            Self::Executions => Route::Executions,
            Self::Credentials => Route::Credentials,
            Self::Variables => Route::Variables,
            Self::Plugins => Route::Plugins,
            Self::AiSettings => Route::AiSettings,
            Self::Account => Route::Account,
        }
    }
}
