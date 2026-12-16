//! Where the app can go: sidebar destinations and the pages inside them.

use gpui_kit::assets::IconName;

/// A page of the app. Pages never build each other; they emit [`Navigate`] and the
/// workspace decides what to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Route {
    Overview,
    DataTables,
    Pages,
    Workflows,
    /// The workflow list with the "new workflow" dialog already open.
    NewWorkflow,
    WorkflowDetail(i32),
    WorkflowEdit(i32),
    Executions,
    Execution { workflow_id: Option<i32>, execution_id: String },
    Credentials,
    Variables,
    Plugins,
    PluginDetail(String),
    AiSettings,
    Account,
}

/// Emitted by a page to go somewhere else.
pub struct Navigate(pub Route);

impl Route {
    /// The sidebar item that stays highlighted while this page is open.
    pub fn destination(&self) -> Destination {
        match self {
            Self::Overview => Destination::Overview,
            Self::DataTables => Destination::DataTables,
            Self::Pages => Destination::Pages,
            Self::Workflows | Self::NewWorkflow | Self::WorkflowDetail(_) | Self::WorkflowEdit(_) => {
                Destination::Workflows
            }
            Self::Executions | Self::Execution { .. } => Destination::Executions,
            Self::Credentials => Destination::Credentials,
            Self::Variables => Destination::Variables,
            Self::Plugins | Self::PluginDetail(_) => Destination::Plugins,
            Self::AiSettings => Destination::AiSettings,
            Self::Account => Destination::Account,
        }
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
