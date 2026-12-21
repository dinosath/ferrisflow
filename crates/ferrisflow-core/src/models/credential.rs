use sea_orm::entity::prelude::*;

/// A named, typed set of connection details. The secret fields are sealed in `secret`; the rest
/// (host, user name, scope) stay readable in `public_json` so lists can show them.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "credentials")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i32,
    #[sea_orm(unique)]
    pub name: String,
    pub kind: String,
    pub description: Option<String>,
    pub public_json: String,
    pub secret: String,
    pub created_at: DateTime,
    pub updated_at: DateTime,
}

impl ActiveModelBehavior for ActiveModel {}
