//! Installed plugins: listing, reading, enabling and removing.
//!
//! Installing or updating a package (manifest validation, dependency resolution,
//! fetching from a URL) is still done by the REST server.

use crate::{Core, CoreError, CoreResult, models::plugin};
use chrono::Utc;
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, IntoActiveModel, QueryFilter, QueryOrder, Set};
use serde::Serialize;
use serde_json::Value;

/// A plugin as shown to clients.
#[derive(Clone, Debug, Serialize)]
pub struct PluginResponse {
    pub uid: String,
    pub name: String,
    pub version: String,
    pub description: Option<String>,
    pub manifest: Value,
    pub files: Value,
    pub source_url: Option<String>,
    pub enabled: bool,
    pub created_at: chrono::NaiveDateTime,
    pub updated_at: chrono::NaiveDateTime,
}

impl TryFrom<plugin::Model> for PluginResponse {
    type Error = CoreError;

    fn try_from(row: plugin::Model) -> Result<Self, CoreError> {
        let parse = |text: &str| {
            serde_json::from_str(text).map_err(|error| CoreError::Internal(format!("stored plugin is unreadable: {error}")))
        };
        Ok(Self {
            manifest: parse(&row.manifest_json)?,
            files: parse(&row.files_json)?,
            uid: row.uid,
            name: row.name,
            version: row.version,
            description: row.description,
            source_url: row.source_url,
            enabled: row.enabled,
            created_at: row.created_at,
            updated_at: row.updated_at,
        })
    }
}

/// A sidebar entry a plugin contributes.
#[derive(Clone, Debug, Serialize)]
pub struct MenuItem {
    pub plugin_uid: String,
    pub plugin_name: String,
    pub label: String,
    pub path: String,
    pub icon: Option<String>,
    pub position: usize,
}

pub struct Plugins<'a> {
    core: &'a Core,
}

impl<'a> Plugins<'a> {
    pub(super) fn new(core: &'a Core) -> Self {
        Self { core }
    }

    pub async fn list(&self) -> CoreResult<Vec<PluginResponse>> {
        plugin::Entity::find()
            .order_by_asc(plugin::Column::Name)
            .all(&self.core.db)
            .await?
            .into_iter()
            .map(PluginResponse::try_from)
            .collect()
    }

    async fn find(&self, uid: &str) -> CoreResult<plugin::Model> {
        plugin::Entity::find_by_id(uid)
            .one(&self.core.db)
            .await?
            .ok_or_else(|| CoreError::NotFound("Plugin not found".to_owned()))
    }

    pub async fn get(&self, uid: &str) -> CoreResult<PluginResponse> {
        PluginResponse::try_from(self.find(uid).await?)
    }

    /// Whether the plugin ships with the app and so cannot be disabled or removed.
    pub async fn is_builtin(&self, uid: &str) -> CoreResult<bool> {
        let row = self.find(uid).await?;
        let manifest: Value = serde_json::from_str(&row.manifest_json)
            .map_err(|error| CoreError::Internal(error.to_string()))?;
        Ok(manifest["builtin"] == true)
    }

    pub async fn set_enabled(&self, uid: &str, enabled: bool) -> CoreResult<PluginResponse> {
        if !enabled && self.is_builtin(uid).await? {
            return Err(CoreError::Forbidden("Built-in plugins cannot be disabled".to_owned()));
        }
        let mut row = self.find(uid).await?.into_active_model();
        row.enabled = Set(enabled);
        row.updated_at = Set(Utc::now().naive_utc());
        PluginResponse::try_from(row.update(&self.core.db).await?)
    }

    pub async fn delete(&self, uid: &str) -> CoreResult<()> {
        if self.is_builtin(uid).await? {
            return Err(CoreError::Forbidden("Built-in plugins cannot be deleted".to_owned()));
        }
        let result = plugin::Entity::delete_by_id(uid).exec(&self.core.db).await?;
        if result.rows_affected == 0 {
            return Err(CoreError::NotFound("Plugin not found".to_owned()));
        }
        Ok(())
    }

    /// Sidebar entries of every enabled plugin.
    pub async fn menu_items(&self) -> CoreResult<Vec<MenuItem>> {
        let rows = plugin::Entity::find()
            .filter(plugin::Column::Enabled.eq(true))
            .order_by_asc(plugin::Column::Name)
            .all(&self.core.db)
            .await?;
        let mut output = Vec::new();
        for row in rows {
            let manifest: Value = serde_json::from_str(&row.manifest_json)
                .map_err(|error| CoreError::Internal(error.to_string()))?;
            let Some(items) =
                manifest.get("menuItems").or_else(|| manifest.get("menu_items")).and_then(Value::as_array)
            else {
                continue;
            };
            for (position, item) in items.iter().enumerate() {
                let label = item.get("label").and_then(Value::as_str).unwrap_or_default();
                let path = item.get("path").or_else(|| item.get("href")).and_then(Value::as_str).unwrap_or_default();
                if !label.is_empty() && (path.starts_with('/') || path.starts_with("https://")) {
                    output.push(MenuItem {
                        plugin_uid: row.uid.clone(),
                        plugin_name: row.name.clone(),
                        label: label.to_owned(),
                        path: path.to_owned(),
                        icon: item.get("icon").and_then(Value::as_str).map(str::to_owned),
                        position,
                    });
                }
            }
        }
        Ok(output)
    }
}
