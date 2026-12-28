//! What a workflow looked like after each change, and bringing an earlier state back.
//!
//! Every way of changing a workflow (the API, the apps, plugin installs and the `workflow.save`
//! primitive) records a revision in the same transaction as the change. Deleting a workflow keeps
//! its revisions, which is what recovers it.

use crate::{
    CoreError, CoreResult,
    models::{
        workflow::{self, WorkflowResponse},
        workflow_revision::{Column, Entity, Model},
    },
    services::workflows::{Workflows, normalize_definition},
};
use chrono::NaiveDateTime;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DbErr, EntityTrait, IntoActiveModel, NotSet, QueryFilter,
    QueryOrder, QuerySelect, QueryTrait, Set, TransactionTrait,
    sea_query::{Expr, SelectStatement},
};
use serde::Serialize;
use serde_json::Value;

/// How many revisions one workflow keeps. Older ones are dropped as new ones arrive.
pub const KEPT_REVISIONS: i32 = 100;

/// What led to a revision.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Change {
    Created,
    Updated,
    /// An earlier revision was put back.
    Restored,
    Deleted,
    /// A deleted workflow was brought back.
    Recovered,
}

impl Change {
    fn as_str(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Updated => "updated",
            Self::Restored => "restored",
            Self::Deleted => "deleted",
            Self::Recovered => "recovered",
        }
    }
}

/// One entry of a workflow's history.
#[derive(Clone, Debug, Serialize)]
pub struct RevisionResponse {
    pub workflow_id: i32,
    pub revision: i32,
    /// `existing` (saved before there was a history), `created`, `updated`, `restored`, `deleted`
    /// or `recovered`.
    pub change: String,
    pub restored_from: Option<i32>,
    pub recorded_at: NaiveDateTime,
    pub name: String,
    pub description: Option<String>,
    pub active: bool,
    pub version: i32,
    /// The fields that differ from the revision before. Empty for the oldest one kept.
    pub changed: Vec<&'static str>,
    /// Left out of lists, which would grow large with it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub definition_json: Option<String>,
}

impl RevisionResponse {
    fn new(model: Model, previous: Option<&Model>, with_definition: bool) -> Self {
        Self {
            changed: previous.map(|previous| differences(previous, &model)).unwrap_or_default(),
            workflow_id: model.workflow_id,
            revision: model.revision,
            change: model.change,
            restored_from: model.restored_from,
            recorded_at: model.recorded_at,
            name: model.name,
            description: model.description,
            active: model.active,
            version: model.version,
            definition_json: with_definition.then_some(model.definition_json),
        }
    }
}

/// A workflow that is gone and can be recovered.
#[derive(Clone, Debug, Serialize)]
pub struct DeletedWorkflowResponse {
    pub id: i32,
    pub name: String,
    pub description: Option<String>,
    pub definition_json: String,
    pub deleted_at: NaiveDateTime,
}

fn differences(before: &Model, after: &Model) -> Vec<&'static str> {
    [
        ("name", before.name != after.name),
        ("description", before.description != after.description),
        ("active", before.active != after.active),
        ("version", before.version != after.version),
        ("definition", !same_definition(&before.definition_json, &after.definition_json)),
    ]
    .into_iter()
    .filter_map(|(field, differs)| differs.then_some(field))
    .collect()
}

/// Normalizing a document writes some of its fields in no fixed order, so the text alone would show
/// a change at every start of a plugin.
fn same_definition(before: &str, after: &str) -> bool {
    let parse = |text| serde_json::from_str::<Value>(text).ok();
    before == after || parse(before).is_some_and(|before| Some(before) == parse(after))
}

async fn latest<C: ConnectionTrait>(db: &C, workflow_id: i32) -> Result<Option<Model>, DbErr> {
    Entity::find()
        .filter(Column::WorkflowId.eq(workflow_id))
        .order_by_desc(Column::Revision)
        .one(db)
        .await
}

/// Adds the workflow's state to its history, unless the newest revision already holds it.
pub(crate) async fn record<C: ConnectionTrait>(
    db: &C, workflow: &workflow::Model, change: Change, restored_from: Option<i32>,
) -> Result<(), DbErr> {
    let latest = latest(db, workflow.id).await?;
    let entry = Model {
        id: 0,
        workflow_id: workflow.id,
        revision: latest.as_ref().map_or(1, |latest| latest.revision + 1),
        change: change.as_str().to_owned(),
        restored_from,
        recorded_at: chrono::Utc::now().naive_utc(),
        workflow_created_at: workflow.created_at,
        name: workflow.name.clone(),
        description: workflow.description.clone(),
        active: workflow.active,
        version: workflow.version,
        definition_json: workflow.definition_json.clone(),
    };
    let known = matches!(change, Change::Updated | Change::Restored)
        && latest.is_some_and(|latest| differences(&latest, &entry).is_empty());
    if known {
        return Ok(());
    }
    let oldest_kept = entry.revision - KEPT_REVISIONS + 1;
    let mut active = entry.into_active_model().reset_all();
    active.id = NotSet;
    active.insert(db).await?;
    Entity::delete_many()
        .filter(Column::WorkflowId.eq(workflow.id))
        .filter(Column::Revision.lt(oldest_kept))
        .exec(db)
        .await?;
    Ok(())
}

/// Loads a workflow to change it in this transaction. The write that changes nothing makes other
/// writers wait here: PostgreSQL locks the row, and SQLite takes its write lock before the first
/// read, so that two saves cannot both start from the same revision.
pub(crate) async fn load_for_change<C: ConnectionTrait>(
    transaction: &C, id: i32,
) -> Result<Option<workflow::Model>, DbErr> {
    workflow::Entity::update_many()
        .col_expr(workflow::Column::Version, Expr::col(workflow::Column::Version).into())
        .filter(workflow::Column::Id.eq(id))
        .exec(transaction)
        .await?;
    workflow::Entity::find_by_id(id).one(transaction).await
}

fn existing_workflows() -> SelectStatement {
    workflow::Entity::find().select_only().column(workflow::Column::Id).into_query()
}

/// The namespace and name a plugin finds its own workflow by, when a plugin owns it.
fn plugin_identity(definition_json: &str) -> Option<(Value, Value)> {
    let definition: Value = serde_json::from_str(definition_json).ok()?;
    definition.pointer("/document/metadata/ferrisflow/plugin")?.as_str()?;
    Some((definition["document"]["namespace"].clone(), definition["document"]["name"].clone()))
}

impl Workflows<'_> {
    /// A workflow's revisions, newest first, without their definitions. Also answers for a deleted
    /// workflow.
    pub async fn revisions(&self, id: i32) -> CoreResult<Vec<RevisionResponse>> {
        let models = Entity::find()
            .filter(Column::WorkflowId.eq(id))
            .order_by_desc(Column::Revision)
            .all(&self.core.db)
            .await?;
        if models.is_empty() {
            self.get(id).await?;
        }
        Ok(models
            .iter()
            .enumerate()
            .map(|(index, model)| RevisionResponse::new(model.clone(), models.get(index + 1), false))
            .collect())
    }

    /// One revision with its definition.
    pub async fn revision(&self, id: i32, revision: i32) -> CoreResult<RevisionResponse> {
        let model = self.load_revision(id, revision).await?;
        let previous = Entity::find()
            .filter(Column::WorkflowId.eq(id))
            .filter(Column::Revision.lt(revision))
            .order_by_desc(Column::Revision)
            .one(&self.core.db)
            .await?;
        Ok(RevisionResponse::new(model, previous.as_ref(), true))
    }

    /// Puts an earlier revision back as the newest one, so the restore itself can be undone.
    /// Whether the workflow is active stays as it is: looking back must not start a schedule.
    pub async fn restore_revision(&self, id: i32, revision: i32) -> CoreResult<WorkflowResponse> {
        let saved = self.load_revision(id, revision).await?;
        // What an earlier version accepted may no longer be valid.
        let definition_json = normalize_definition(&saved.definition_json)?;
        let transaction = self.core.db.begin().await?;
        let current = load_for_change(&transaction, id).await?.ok_or_else(|| {
            CoreError::Conflict("This workflow was deleted. Recover it before restoring a revision.".to_owned())
        })?;
        record(&transaction, &current, Change::Updated, None).await?;
        let mut active = current.into_active_model();
        active.name = Set(saved.name);
        active.description = Set(saved.description);
        active.version = Set(saved.version);
        active.definition_json = Set(definition_json);
        active.last_updated = Set(chrono::Utc::now().naive_utc());
        let model = active.update(&transaction).await?;
        record(&transaction, &model, Change::Restored, Some(revision)).await?;
        transaction.commit().await?;
        self.reconcile_triggers().await?;
        Ok(model.into())
    }

    /// Deleted workflows that can be recovered, the latest deletion first.
    pub async fn deleted(&self) -> CoreResult<Vec<DeletedWorkflowResponse>> {
        let newest = Entity::find()
            .select_only()
            .column_as(Column::Id.max(), "id")
            .filter(Column::WorkflowId.not_in_subquery(existing_workflows()))
            .group_by(Column::WorkflowId)
            .into_query();
        let models = Entity::find()
            .filter(Column::Id.in_subquery(newest))
            .order_by_desc(Column::RecordedAt)
            .order_by_desc(Column::Id)
            .all(&self.core.db)
            .await?;
        Ok(models
            .into_iter()
            .map(|model| DeletedWorkflowResponse {
                id: model.workflow_id,
                name: model.name,
                description: model.description,
                definition_json: model.definition_json,
                deleted_at: model.recorded_at,
            })
            .collect())
    }

    /// Brings a deleted workflow back under its old id, so its runs belong to it again. It comes
    /// back inactive: its schedule and triggers must not start before someone has looked at it.
    pub async fn recover(&self, id: i32) -> CoreResult<WorkflowResponse> {
        let transaction = self.core.db.begin().await?;
        if load_for_change(&transaction, id).await?.is_some() {
            return Err(CoreError::Conflict("This workflow is not deleted.".to_owned()));
        }
        let saved = latest(&transaction, id).await?.ok_or_else(not_found)?;
        // A plugin saves its workflows again when it starts, and finds them by namespace and name.
        // With two of them it would update either one.
        if let Some(identity) = plugin_identity(&saved.definition_json) {
            let workflows = workflow::Entity::find().all(&transaction).await?;
            if workflows.iter().any(|row| plugin_identity(&row.definition_json).as_ref() == Some(&identity)) {
                return Err(CoreError::Conflict(
                    "The plugin this workflow belongs to has already put it back.".to_owned(),
                ));
            }
        }
        let model = workflow::ActiveModel {
            id: Set(id),
            created_at: Set(saved.workflow_created_at),
            last_updated: Set(chrono::Utc::now().naive_utc()),
            active: Set(false),
            definition_json: Set(normalize_definition(&saved.definition_json)?),
            description: Set(saved.description),
            name: Set(saved.name),
            version: Set(saved.version),
        }
        .insert(&transaction)
        .await?;
        record(&transaction, &model, Change::Recovered, None).await?;
        transaction.commit().await?;
        self.reconcile_triggers().await?;
        Ok(model.into())
    }

    /// Erases the history of a deleted workflow. After this it cannot be recovered.
    pub async fn purge(&self, id: i32) -> CoreResult<()> {
        let result = Entity::delete_many()
            .filter(Column::WorkflowId.eq(id))
            .filter(Column::WorkflowId.not_in_subquery(existing_workflows()))
            .exec(&self.core.db)
            .await?;
        if result.rows_affected == 0 {
            return Err(CoreError::NotFound("deleted workflow not found".to_owned()));
        }
        Ok(())
    }

    async fn load_revision(&self, id: i32, revision: i32) -> CoreResult<Model> {
        Entity::find()
            .filter(Column::WorkflowId.eq(id))
            .filter(Column::Revision.eq(revision))
            .one(&self.core.db)
            .await?
            .ok_or_else(|| CoreError::NotFound("revision not found".to_owned()))
    }
}

fn not_found() -> CoreError {
    CoreError::NotFound("deleted workflow not found".to_owned())
}
