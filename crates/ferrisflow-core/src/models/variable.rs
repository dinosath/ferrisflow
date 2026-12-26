use sea_orm::entity::prelude::*;

/// A workspace variable. The value is sealed when `secret` is set.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "variables")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i32,
    #[sea_orm(unique)]
    pub name: String,
    pub value: String,
    pub secret: bool,
    pub description: Option<String>,
    /// Tags, MIME types, schemas and default slots, as JSON.
    pub labels_json: String,
    pub created_at: DateTime,
    pub updated_at: DateTime,
}

impl ActiveModelBehavior for ActiveModel {}
