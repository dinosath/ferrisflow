use sea_orm::entity::prelude::*;

/// A workflow as it was after one change. Rows outlive the workflow, so a deleted one can be
/// recovered from them.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "workflow_revisions")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i32,
    pub workflow_id: i32,
    /// Counts up from 1 within one workflow.
    pub revision: i32,
    /// What happened: see `services::workflow_history::Change`.
    pub change: String,
    /// The revision this one brought back.
    pub restored_from: Option<i32>,
    pub recorded_at: DateTime,
    pub workflow_created_at: DateTime,
    pub name: String,
    pub description: Option<String>,
    pub active: bool,
    pub version: i32,
    pub definition_json: String,
}

impl ActiveModelBehavior for ActiveModel {}
