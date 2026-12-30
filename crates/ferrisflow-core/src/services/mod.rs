//! CRUD and workflow services.
//!
//! Each service is a thin, typed wrapper over SeaORM that owns the business
//! rules (validation, normalisation, trigger reconciliation). The REST server
//! maps these calls to HTTP; the desktop and mobile apps call them directly.

pub mod connections;
pub mod labels;
pub mod ai;
pub mod content_views;
pub mod credential_kinds;
pub mod credential_scope;
pub mod page_data;
pub mod plugin_packages;
pub mod plugins;
pub mod preferences;
pub mod public;
pub mod secrets;
pub mod users;
pub mod workflow_history;
pub mod workflows;

use serde::{Deserialize, Serialize};

/// Largest page any list call will return.
pub const MAX_PAGE_SIZE: u64 = 100;

/// Pagination, search and sorting shared by list calls.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ListQuery {
    #[serde(default = "default_page")]
    pub page: u64,
    #[serde(default = "default_page_size")]
    pub page_size: u64,
    /// Case-insensitive substring search on the primary name field.
    pub search: Option<String>,
    /// Column to sort by; unknown names fall back to `id`.
    pub sort: Option<String>,
    /// `asc` (default) or `desc`.
    pub order: Option<String>,
    /// Only the workflows of the plugin with this ID, or with an empty one, those of no plugin.
    pub source: Option<String>,
}

impl Default for ListQuery {
    fn default() -> Self {
        Self {
            page: default_page(),
            page_size: default_page_size(),
            search: None,
            sort: None,
            order: None,
            source: None,
        }
    }
}

fn default_page() -> u64 {
    1
}

fn default_page_size() -> u64 {
    25
}

/// One page of results plus the unpaged total.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub total: u64,
    pub offset: u64,
}

impl crate::Core {
    /// AI provider settings and the workflow assistant.
    pub fn ai(&self) -> ai::AiProviders<'_> {
        ai::AiProviders::new(self)
    }

    /// Content views: reading pages and data views.
    pub fn content_views(&self) -> content_views::ContentViews<'_> {
        content_views::ContentViews::new(self)
    }

    /// Installed plugins: listing, enabling and removing.
    pub fn plugins(&self) -> plugins::Plugins<'_> {
        plugins::Plugins::new(self)
    }

    /// Credentials, variables and the secrets a workflow reads.
    pub fn secrets(&self) -> secrets::Secrets<'_> {
        secrets::Secrets::new(self)
    }

    pub fn preferences(&self) -> preferences::Preferences<'_> {
        preferences::Preferences::new(self)
    }

    /// The data typed pages show, and the workflows they can use.
    pub fn page_data(&self) -> page_data::PageData<'_> {
        page_data::PageData::new(self)
    }

    /// What people may read without signing in.
    pub fn public(&self) -> public::Public<'_> {
        public::Public::new(self)
    }

    pub fn users(&self) -> users::Users<'_> {
        users::Users::new(self)
    }

    /// Workflow definitions, executions and database tooling.
    pub fn workflows(&self) -> workflows::Workflows<'_> {
        workflows::Workflows::new(self)
    }
}
