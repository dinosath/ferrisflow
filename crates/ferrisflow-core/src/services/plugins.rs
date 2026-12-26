//! Installed plugins: listing, reading, enabling and removing.
//!
//! Installing or updating a package (manifest validation, dependency resolution,
//! fetching from a URL) is still done by the REST server.

use super::public::Visibility;
use super::plugin_packages::{active_from_package, fetch_remote_package, package_from_value, resolve_plugin_dependencies, NormalizedPackage};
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
    /// Whether its pages can be read without signing in: the administrator's choice, or the manifest's.
    pub visibility: Visibility,
    pub created_at: chrono::NaiveDateTime,
    pub updated_at: chrono::NaiveDateTime,
}

impl TryFrom<plugin::Model> for PluginResponse {
    type Error = CoreError;

    fn try_from(row: plugin::Model) -> Result<Self, CoreError> {
        let parse = |text: &str| {
            serde_json::from_str(text).map_err(|error| CoreError::Internal(format!("stored plugin is unreadable: {error}")))
        };
        let manifest: Value = parse(&row.manifest_json)?;
        let visibility = match row.visibility.as_deref() {
            Some(chosen) => Visibility::parse(chosen).unwrap_or(Visibility::Private),
            None => Visibility::of_manifest(&manifest),
        };
        Ok(Self {
            manifest,
            visibility,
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

    /// Makes a plugin public or private. The choice stays when the plugin is updated.
    pub async fn set_visibility(&self, uid: &str, visibility: Visibility) -> CoreResult<PluginResponse> {
        // The built-in plugin's routes reach the records of every content type.
        if self.is_builtin(uid).await? {
            return Err(CoreError::Forbidden("Built-in plugins cannot be made public".to_owned()));
        }
        let mut row = self.find(uid).await?.into_active_model();
        row.visibility = Set(Some(visibility.as_str().to_owned()));
        row.updated_at = Set(Utc::now().naive_utc());
        PluginResponse::try_from(row.update(&self.core.db).await?)
    }

    /// Installs a new plugin from a package bundle. The id must not be installed yet.
    pub async fn install(&self, input: Value) -> CoreResult<PluginResponse> {
        let package = resolve_plugin_dependencies(package_from_value(input)?).await?;
        self.store_new(package, None).await
    }

    /// Installs a plugin from an HTTPS URL, keeping the URL as its source.
    pub async fn import_url(&self, url: &str) -> CoreResult<PluginResponse> {
        let mut value = fetch_remote_package(url).await?;
        if let Some(map) = value.as_object_mut() {
            map.entry("source_url").or_insert(Value::String(url.to_owned()));
        }
        let package = resolve_plugin_dependencies(package_from_value(value)?).await?;
        self.store_new(package, Some(url.to_owned())).await
    }

    /// Replaces an installed plugin with a new version of the same id.
    pub async fn update(&self, uid: &str, input: Value) -> CoreResult<PluginResponse> {
        if self.is_builtin(uid).await? {
            return Err(CoreError::Forbidden("Built-in plugins cannot be edited".to_owned()));
        }
        let package = resolve_plugin_dependencies(package_from_value(input)?).await?;
        if package.uid != uid {
            return Err(CoreError::Invalid("Plugin id cannot be changed".to_owned()));
        }
        let mut row = self.find(uid).await?.into_active_model();
        row.name = Set(package.name);
        row.version = Set(package.version);
        row.description = Set(package.description);
        row.manifest_json = Set(serde_json::to_string(&package.manifest)
            .map_err(|error| CoreError::Invalid(error.to_string()))?);
        row.files_json = Set(serde_json::to_string(&package.files)
            .map_err(|error| CoreError::Invalid(error.to_string()))?);
        row.updated_at = Set(Utc::now().naive_utc());
        let stored = crate::plugin_resources::persist(&self.core.db, row)
            .await
            .map_err(CoreError::Unprocessable)?;
        PluginResponse::try_from(stored)
    }

    /// Merges `patch` into the config of one view, such as its list layout. Built-in views can be configured too.
    pub async fn update_view_config(&self, uid: &str, view_id: &str, patch: Value) -> CoreResult<Value> {
        let patch = patch
            .as_object()
            .filter(|patch| !patch.is_empty())
            .ok_or_else(|| CoreError::Invalid("View config patch must be a non-empty object".to_owned()))?;
        let row = self.find(uid).await?;
        let mut manifest: Value = serde_json::from_str(&row.manifest_json)
            .map_err(|error| CoreError::Internal(error.to_string()))?;
        let not_found = || CoreError::NotFound("Plugin view not found".to_owned());
        let view = manifest
            .get_mut("views")
            .and_then(Value::as_array_mut)
            .and_then(|views| views.iter_mut().find(|view| view.get("id").and_then(Value::as_str) == Some(view_id)))
            .ok_or_else(not_found)?;
        if !view.get("config").is_some_and(Value::is_object) {
            view["config"] = serde_json::json!({});
        }
        let config = view
            .get_mut("config")
            .and_then(Value::as_object_mut)
            .ok_or_else(|| CoreError::Invalid("View config must be an object".to_owned()))?;
        for (key, value) in patch {
            config.insert(key.clone(), value.clone());
        }
        let merged = view["config"].clone();
        let mut active = row.into_active_model();
        active.manifest_json =
            Set(serde_json::to_string(&manifest).map_err(|error| CoreError::Invalid(error.to_string()))?);
        active.updated_at = Set(Utc::now().naive_utc());
        active.update(&self.core.db).await?;
        Ok(serde_json::json!({ "plugin": uid, "view": view_id, "config": merged }))
    }

    async fn store_new(&self, package: NormalizedPackage, source_url: Option<String>) -> CoreResult<PluginResponse> {
        if plugin::Entity::find_by_id(&package.uid).one(&self.core.db).await?.is_some() {
            return Err(CoreError::Conflict("Plugin already exists; update it to apply a new version".to_owned()));
        }
        let active = active_from_package(package, source_url)?;
        let stored = crate::plugin_resources::persist(&self.core.db, active)
            .await
            .map_err(CoreError::Unprocessable)?;
        PluginResponse::try_from(stored)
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
            output.extend(menu_items_of(&row, &manifest));
        }
        Ok(output)
    }
}

/// The sidebar entries a plugin's manifest declares, without the ones that lead nowhere.
pub(super) fn menu_items_of(row: &plugin::Model, manifest: &Value) -> Vec<MenuItem> {
    let items = manifest.get("menuItems").or_else(|| manifest.get("menu_items")).and_then(Value::as_array);
    let mut output = Vec::new();
    for (position, item) in items.into_iter().flatten().enumerate() {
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
    output
}
