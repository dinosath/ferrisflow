//! Content views (pages and data views attached to content types).
//!
//! Reading, writing and validation live here so every front end shares the rules.
//! Running a view's workflow goes through here too, so the REST server and the offline app share it.

use crate::{
    Core, CoreError, CoreResult,
    models::{content_entry, content_type, content_view, workflow},
};
use super::workflows::{ExecuteRequest, RunMode};
use ows_core::ExpressionEngine;
use ows_expressions::JqEngine;
use sea_orm::{ActiveModelTrait, ColumnTrait, ConnectionTrait, EntityTrait, IntoActiveModel, QueryFilter, QueryOrder, Set};
use semver::{Version, VersionReq};
use serde_json::{Map, Value};

/// The kinds of view the editor knows how to render.
const VIEW_KINDS: [&str; 5] = ["grid", "kanban", "gallery", "calendar", "form"];

/// The content type standalone pages belong to. They cannot show a data view.
const STANDALONE_PAGE_TYPE: &str = "core.page";

/// What a successful write stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedView {
    /// The view's own id, from its config.
    pub id: String,
    /// The database record id.
    pub record_id: i32,
    /// The content type the view belongs to.
    pub source: String,
}

/// A workflow that a view references, resolved to its newest matching active version.
#[derive(Clone, Debug)]
pub struct ResolvedWorkflow {
    pub id: i32,
    pub definition: Value,
    pub version: Version,
}

impl ResolvedWorkflow {
    /// Whether the workflow's metadata lists `view` among the places it may run.
    pub fn exposed_to_view(&self) -> bool {
        self.definition
            .pointer("/document/metadata/exposedTo")
            .and_then(Value::as_array)
            .is_some_and(|items| items.iter().any(|item| item.as_str() == Some("view")))
    }
}

/// Parses a stored view and attaches the columns that are not part of its config.
fn view_document(row: &content_view::Model) -> CoreResult<Value> {
    serde_json::from_str(&row.config_json)
        .map_err(|error| CoreError::Internal(format!("stored view is unreadable: {error}")))
}

/// The view's config plus the row columns clients rely on.
fn with_row_columns(mut doc: Value, row: &content_view::Model) -> Value {
    doc["name"] = Value::String(row.name.clone());
    doc["isDefault"] = Value::Bool(row.is_default);
    doc
}

/// Same as [`with_row_columns`], plus the record id, owning type and timestamp.
fn with_record_columns(doc: Value, row: &content_view::Model) -> Value {
    let mut doc = with_row_columns(doc, row);
    doc["recordId"] = Value::from(row.id);
    doc["source"] = Value::String(row.content_type_uid.clone());
    doc["updatedAt"] = serde_json::json!(row.updated_at);
    doc
}

/// The view's own id, as stored inside its config.
fn config_view_id(row: &content_view::Model) -> Option<String> {
    serde_json::from_str::<Value>(&row.config_json)
        .ok()?
        .get("id")?
        .as_str()
        .map(str::to_owned)
}

fn not_found(what: &str) -> CoreError {
    CoreError::NotFound(format!("{what} not found"))
}

/// Checks that a jq mapping compiles. Mappings are strings that start with `${`.
fn validate_mapping_syntax(value: &Value) -> CoreResult<()> {
    match value {
        Value::String(text) if text.trim_start().starts_with("${") => JqEngine
            .compile(text)
            .map(|_| ())
            .map_err(|error| CoreError::Invalid(format!("invalid jq expression: {error}"))),
        Value::Object(items) => items.values().try_for_each(validate_mapping_syntax),
        Value::Array(items) => items.iter().try_for_each(validate_mapping_syntax),
        _ => Ok(()),
    }
}

pub struct ContentViews<'a> {
    core: &'a Core,
}

impl<'a> ContentViews<'a> {
    pub(super) fn new(core: &'a Core) -> Self {
        Self { core }
    }

    /// The views of one content type, in position order.
    pub async fn list_for_type(&self, content_type_uid: &str) -> CoreResult<Vec<Value>> {
        content_view::Entity::find()
            .filter(content_view::Column::ContentTypeUid.eq(content_type_uid))
            .order_by_asc(content_view::Column::Position)
            .all(&self.core.db)
            .await?
            .iter()
            .map(|row| Ok(with_row_columns(view_document(row)?, row)))
            .collect()
    }

    /// Every view across content types, grouped by type then position.
    pub async fn list_all(&self) -> CoreResult<Vec<Value>> {
        content_view::Entity::find()
            .order_by_asc(content_view::Column::ContentTypeUid)
            .order_by_asc(content_view::Column::Position)
            .all(&self.core.db)
            .await?
            .iter()
            .map(|row| Ok(with_record_columns(view_document(row)?, row)))
            .collect()
    }

    /// One stored view by its database record id.
    pub async fn record(&self, record_id: i32) -> CoreResult<Value> {
        let row = content_view::Entity::find_by_id(record_id)
            .one(&self.core.db)
            .await?
            .ok_or_else(|| not_found("View"))?;
        Ok(with_record_columns(view_document(&row)?, &row))
    }

    /// One view of a content type, looked up by the `id` inside its config.
    pub async fn get(&self, content_type_uid: &str, view_id: &str) -> CoreResult<Value> {
        let row = self.find_row(content_type_uid, view_id).await?;
        let mut doc = view_document(&row)?;
        doc["isDefault"] = Value::Bool(row.is_default);
        Ok(doc)
    }

    /// Stores a new view. Its config must pass [`Self::validate`].
    pub async fn create(&self, content_type_uid: &str, input: Value) -> CoreResult<SavedView> {
        self.validate(content_type_uid, &input, None).await?;
        let id = input["id"].as_str().unwrap_or_default().to_owned();
        let name = input.get("name").and_then(Value::as_str).unwrap_or(&id).to_owned();
        let row = content_view::ActiveModel {
            content_type_uid: Set(content_type_uid.to_owned()),
            name: Set(name),
            view_type: Set(input["type"].as_str().unwrap_or("grid").to_owned()),
            config_json: Set(input.to_string()),
            is_default: Set(input.get("isDefault").and_then(Value::as_bool).unwrap_or(false)),
            position: Set(input.get("position").and_then(Value::as_i64).unwrap_or(0) as i32),
            ..Default::default()
        }
        .insert(&self.core.db)
        .await?;
        Ok(SavedView { id, record_id: row.id, source: row.content_type_uid })
    }

    /// Replaces a view found by its config id. The id itself cannot change.
    pub async fn update(&self, content_type_uid: &str, view_id: &str, doc: Value) -> CoreResult<SavedView> {
        self.validate(content_type_uid, &doc, Some(view_id)).await?;
        let row = self.find_row(content_type_uid, view_id).await?;
        self.store(row, doc, view_id).await
    }

    /// Replaces a view found by its database record id.
    pub async fn update_record(&self, record_id: i32, doc: Value) -> CoreResult<SavedView> {
        let row = content_view::Entity::find_by_id(record_id)
            .one(&self.core.db)
            .await?
            .ok_or_else(|| not_found("View"))?;
        let expected_id = config_view_id(&row);
        self.validate(&row.content_type_uid.clone(), &doc, expected_id.as_deref()).await?;
        self.store(row, doc, "View").await
    }

    /// Removes a view found by its config id.
    pub async fn delete(&self, content_type_uid: &str, view_id: &str) -> CoreResult<()> {
        let row = self.find_row(content_type_uid, view_id).await?;
        content_view::Entity::delete_by_id(row.id).exec(&self.core.db).await?;
        Ok(())
    }

    /// Removes a view by its database record id.
    pub async fn delete_record(&self, record_id: i32) -> CoreResult<()> {
        let result = content_view::Entity::delete_by_id(record_id).exec(&self.core.db).await?;
        if result.rows_affected == 0 {
            return Err(not_found("View"));
        }
        Ok(())
    }

    /// Finds a view of a content type by the `id` inside its config.
    async fn find_row(&self, content_type_uid: &str, view_id: &str) -> CoreResult<content_view::Model> {
        content_view::Entity::find()
            .filter(content_view::Column::ContentTypeUid.eq(content_type_uid))
            .all(&self.core.db)
            .await?
            .into_iter()
            .find(|row| config_view_id(row).as_deref() == Some(view_id))
            .ok_or_else(|| not_found("View"))
    }

    /// Writes a validated config over an existing row.
    async fn store(
        &self, row: content_view::Model, doc: Value, fallback_name: &str,
    ) -> CoreResult<SavedView> {
        let mut model = row.into_active_model();
        model.name = Set(doc.get("name").and_then(Value::as_str).unwrap_or(fallback_name).to_owned());
        model.view_type = Set(doc["type"].as_str().unwrap_or("grid").to_owned());
        model.config_json = Set(doc.to_string());
        model.is_default = Set(doc.get("isDefault").and_then(Value::as_bool).unwrap_or(false));
        model.position = Set(doc.get("position").and_then(Value::as_i64).unwrap_or(0) as i32);
        model.updated_at = Set(chrono::Utc::now().naive_utc());
        let row = model.update(&self.core.db).await?;
        Ok(SavedView {
            id: config_view_id(&row).unwrap_or_default(),
            record_id: row.id,
            source: row.content_type_uid,
        })
    }

    /// Checks a view config against its content type and the workflows it references.
    ///
    /// `expected_id` is set when replacing a view, so its id must not change.
    pub async fn validate(&self, content_type_uid: &str, doc: &Value, expected_id: Option<&str>) -> CoreResult<()> {
        if !doc.is_object()
            || doc.get("id").and_then(Value::as_str).is_none_or(str::is_empty)
            || doc.get("source").and_then(Value::as_str) != Some(content_type_uid)
        {
            return Err(CoreError::Invalid("view requires id and matching content type source".to_owned()));
        }
        if expected_id.is_some_and(|id| doc["id"].as_str() != Some(id)) {
            return Err(CoreError::Invalid("view id cannot be changed".to_owned()));
        }
        let kind = doc.get("type").and_then(Value::as_str).unwrap_or_default();
        if !VIEW_KINDS.contains(&kind) {
            return Err(CoreError::Invalid("unsupported view type".to_owned()));
        }

        super::public::Visibility::validate(doc, "page")?;

        let standalone = content_type_uid == STANDALONE_PAGE_TYPE;
        let show_content = doc.pointer("/options/showContent").and_then(Value::as_bool).unwrap_or(true);
        let field_names = if standalone {
            if show_content {
                return Err(CoreError::Invalid("standalone pages cannot show a content data view".to_owned()));
            }
            if gpui_kit_json::PageDocument::is_page(doc) {
                return self.core.page_data().validate(doc).await;
            }
            Vec::new()
        } else {
            self.field_names(content_type_uid).await?
        };
        if let Some(fields) = doc.get("fields").and_then(Value::as_object) {
            for name in fields.keys() {
                if !field_names.iter().any(|field| field == name) && name != "id" && name != "published" {
                    return Err(CoreError::Invalid(format!("unknown content type field '{name}'")));
                }
            }
        }
        if let Some(parent) = doc.get("extends").and_then(Value::as_str) {
            if parent == doc["id"].as_str().unwrap_or("") {
                return Err(CoreError::Invalid("view cannot extend itself".to_owned()));
            }
        }
        let generated_base = doc.get("generated").and_then(Value::as_bool) == Some(true)
            && doc.get("extends").is_some_and(Value::is_null);
        if !generated_base && show_content {
            self.require_data_workflow(doc, kind)?;
        }
        if let Some(workflows) = doc.get("workflows").and_then(Value::as_object) {
            for (slot, value) in workflows {
                let configs = value.as_array().map(Vec::as_slice).unwrap_or(std::slice::from_ref(value));
                for config in configs {
                    let reference = config
                        .get("workflow")
                        .ok_or_else(|| CoreError::Invalid(format!("workflows.{slot}.workflow is required")))?;
                    let resolved = self.resolve_workflow(reference).await?;
                    if !resolved.exposed_to_view() {
                        return Err(CoreError::Unprocessable(format!(
                            "workflows.{slot} must reference a workflow exposedTo view"
                        )));
                    }
                    for path in ["/input/from", "/output/as", "/ui"] {
                        if let Some(mapping) = config.pointer(path) {
                            validate_mapping_syntax(mapping).map_err(|error| {
                                CoreError::Invalid(format!("workflows.{slot}{path}: {error}"))
                            })?;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// Field names declared by a content type's schema.
    async fn field_names(&self, content_type_uid: &str) -> CoreResult<Vec<String>> {
        let content = content_type::Entity::find_by_id(content_type_uid.to_owned())
            .one(&self.core.db)
            .await?
            .ok_or_else(|| not_found("content type"))?;
        let schema: Value = serde_json::from_str(&content.schema_json)
            .map_err(|error| CoreError::Internal(error.to_string()))?;
        Ok(schema
            .pointer("/fields")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|field| field.get("name").and_then(Value::as_str).map(str::to_owned))
            .collect())
    }

    /// A data view must say which workflow loads its rows (or saves its form).
    fn require_data_workflow(&self, doc: &Value, kind: &str) -> CoreResult<()> {
        let workflows = doc.get("workflows");
        let associated = if kind == "form" {
            workflows
                .and_then(|value| value.get("onSubmit"))
                .and_then(|value| value.get("workflow"))
                .or_else(|| workflows.and_then(|value| value.get("onSave")).and_then(|value| value.get("workflow")))
        } else {
            workflows.and_then(|value| value.get("dataSource")).and_then(|value| value.get("workflow"))
        };
        if associated.is_none() {
            return Err(CoreError::Unprocessable(if kind == "form" {
                "form views require an onSubmit or onSave workflow".to_owned()
            } else {
                "views require a dataSource workflow".to_owned()
            }));
        }
        Ok(())
    }

    /// Finds the newest active version of a workflow that matches a view's reference.
    pub async fn resolve_workflow(&self, reference: &Value) -> CoreResult<ResolvedWorkflow> {
        resolve_workflow(&self.core.db, reference).await
    }

    /// Runs the workflow a view references in one of its slots (`dataSource`, `onSubmit`,
    /// `component-<id>`, `pageAction`). `request` may carry `recordId`, `selection`, `form`,
    /// `changes`, `event`, `filters`, `sort`, `page`, `params` and `actionIndex`. Returns the
    /// execution, the mapped `result` and the `ui` mapping, as the REST API does.
    pub async fn execute_workflow(
        &self, content_type_uid: &str, view_id: &str, slot: &str, request: Value,
    ) -> CoreResult<Value> {
        self.execute_workflow_as(content_type_uid, view_id, slot, request, RunMode::Recorded).await
    }

    /// [`Self::execute_workflow`], choosing whether the run joins the history.
    pub(super) async fn execute_workflow_as(
        &self, content_type_uid: &str, view_id: &str, slot: &str, request: Value, mode: RunMode,
    ) -> CoreResult<Value> {
        let view = self.get(content_type_uid, view_id).await?;
        let mut workflow_config = view
            .pointer(&format!("/workflows/{}", slot.replace('~', "~0").replace('/', "~1")))
            .cloned()
            .ok_or_else(|| CoreError::NotFound("view workflow slot not found".to_owned()))?;
        if let Some(actions) = workflow_config.as_array() {
            let index = request.get("actionIndex").and_then(Value::as_u64).unwrap_or(0) as usize;
            workflow_config = actions
                .get(index)
                .cloned()
                .ok_or_else(|| CoreError::NotFound("view workflow action not found".to_owned()))?;
        }
        let workflow_ref = workflow_config
            .get("workflow")
            .ok_or_else(|| CoreError::Conflict("view workflow reference is missing".to_owned()))?;
        let resolved = resolve_workflow(&self.core.db, workflow_ref).await?;
        if !resolved.exposed_to_view() {
            return Err(CoreError::Forbidden("workflow is not exposed to views".to_owned()));
        }
        if resolved.definition.pointer("/document/metadata/permission").is_some() {
            return Err(CoreError::Forbidden(
                "this workflow requires permissions, but no authenticated permission context is configured".to_owned(),
            ));
        }

        let record = match request.get("recordId").and_then(Value::as_i64) {
            Some(id) => {
                let id = i32::try_from(id)
                    .map_err(|_| CoreError::Invalid("invalid recordId".to_owned()))?;
                let row = content_entry::Entity::find_by_id(id)
                    .filter(content_entry::Column::ContentTypeUid.eq(content_type_uid))
                    .one(&self.core.db)
                    .await?
                    .ok_or_else(|| not_found("record"))?;
                let data: Value = serde_json::from_str(&row.data_json)
                    .map_err(|error| CoreError::Internal(error.to_string()))?;
                serde_json::json!({
                    "id": row.id, "data": data, "published": row.published,
                    "created_at": row.created_at, "updated_at": row.updated_at
                })
            }
            None => Value::Null,
        };
        let context = serde_json::json!({
            "view": {"id": view_id, "source": content_type_uid, "type": view["type"], "options": view["options"]},
            "record": record,
            "selection": request.get("selection").cloned().unwrap_or_else(|| serde_json::json!({"ids": [], "count": 0})),
            "form": request.get("form").cloned().unwrap_or(Value::Null),
            "changes": request.get("changes").cloned().unwrap_or(Value::Null),
            "event": request.get("event").cloned().unwrap_or(Value::Null),
            "filters": request.get("filters").cloned().unwrap_or_else(|| serde_json::json!({})),
            "sort": request.get("sort").cloned().unwrap_or_else(|| serde_json::json!([])),
            "page": request.get("page").cloned().unwrap_or_else(|| serde_json::json!({})),
            "params": request.get("params").cloned().unwrap_or_else(|| serde_json::json!({})),
        });
        let mut variables = context.as_object().cloned().unwrap_or_default();
        let input = match workflow_config.pointer("/input/from") {
            Some(mapping) => evaluate_mapping(mapping, &context, &variables)?,
            None => context.clone(),
        };
        let definition_json = serde_json::to_string(&resolved.definition)
            .map_err(|error| CoreError::Internal(error.to_string()))?;
        let execution = self
            .core
            .workflows()
            .run_as(
                ExecuteRequest {
                    definition_json,
                    input: Some(input),
                    workflow_id: Some(resolved.id),
                    workflow_name: resolved.definition["document"]["name"].as_str().map(str::to_owned),
                },
                mode,
            )
            .await?;
        let success = execution.get("success").and_then(Value::as_bool).unwrap_or(false);
        let workflow_output = execution.get("output").cloned().unwrap_or(Value::Null);
        let result = match workflow_config.pointer("/output/as") {
            Some(mapping) => {
                variables.insert("result".into(), workflow_output.clone());
                evaluate_mapping(mapping, &workflow_output, &variables)?
            }
            None => workflow_output,
        };
        variables.insert("result".into(), result.clone());
        let ui = match workflow_config.get("ui") {
            Some(ui) => evaluate_mapping(ui, &result, &variables)?,
            None => Value::Null,
        };
        Ok(serde_json::json!({"success": success, "execution": execution, "result": result, "ui": ui}))
    }
}

async fn resolve_workflow<C: ConnectionTrait>(db: &C, reference: &Value) -> CoreResult<ResolvedWorkflow> {
    let namespace = reference.get("namespace").and_then(Value::as_str).unwrap_or_default();
    let name = reference.get("name").and_then(Value::as_str).unwrap_or_default();
    let range = reference.get("version").and_then(Value::as_str).unwrap_or("*");
    if namespace.is_empty() || name.is_empty() {
        return Err(CoreError::Invalid("workflow reference needs namespace, name, and version".to_owned()));
    }
    let requirement = VersionReq::parse(range)
        .map_err(|error| CoreError::Invalid(format!("invalid workflow version range: {error}")))?;
    let rows = workflow::Entity::find().filter(workflow::Column::Active.eq(true)).all(db).await?;
    let mut matches = Vec::new();
    for row in rows {
        let Ok(definition) = serde_json::from_str::<Value>(&row.definition_json) else { continue };
        let document = &definition["document"];
        if document["namespace"].as_str() != Some(namespace) || document["name"].as_str() != Some(name) {
            continue;
        }
        let Some(version) = document["version"].as_str().and_then(|v| Version::parse(v).ok()) else {
            continue;
        };
        if requirement.matches(&version) {
            matches.push(ResolvedWorkflow { id: row.id, definition, version });
        }
    }
    matches.sort_by(|a, b| b.version.cmp(&a.version));
    matches
        .into_iter()
        .next()
        .ok_or_else(|| CoreError::NotFound("no active workflow version matches this view workflow".to_owned()))
}

/// Evaluates the jq strings inside a mapping against `root`. Other values are copied as they are.
fn evaluate_mapping(value: &Value, root: &Value, variables: &Map<String, Value>) -> CoreResult<Value> {
    match value {
        Value::String(text) if text.trim_start().starts_with("${") => JqEngine
            .compile(text)
            .and_then(|compiled| JqEngine.evaluate(&compiled, root, variables))
            .map_err(|error| CoreError::Unprocessable(error.to_string())),
        Value::Object(values) => values
            .iter()
            .map(|(key, value)| Ok((key.clone(), evaluate_mapping(value, root, variables)?)))
            .collect::<CoreResult<Map<_, _>>>()
            .map(Value::Object),
        Value::Array(values) => values
            .iter()
            .map(|value| evaluate_mapping(value, root, variables))
            .collect::<CoreResult<Vec<_>>>()
            .map(Value::Array),
        _ => Ok(value.clone()),
    }
}
