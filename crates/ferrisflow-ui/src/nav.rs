//! Top-level destinations in the sidebar.

use gpui_kit::assets::IconName;

/// A place the sidebar can take you.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Destination {
    Workflows,
    Executions,
    AiProviders,
}

impl Destination {
    /// Destinations are nouns, and the sidebar group already says "Workspace".
    pub fn label(self) -> &'static str {
        match self {
            Self::Workflows => "Workflows",
            Self::Executions => "Executions",
            Self::AiProviders => "AI providers",
        }
    }

    pub fn icon(self) -> IconName {
        match self {
            Self::Workflows => IconName::Workflow,
            Self::Executions => IconName::ListChecks,
            Self::AiProviders => IconName::Bot,
        }
    }
}
