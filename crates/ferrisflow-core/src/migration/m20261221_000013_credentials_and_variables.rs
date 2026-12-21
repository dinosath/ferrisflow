use sea_orm_migration::{prelude::*, schema::*};

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(Credential::Table)
                    .if_not_exists()
                    .col(pk_auto(Credential::Id))
                    .col(string(Credential::Name).not_null().unique_key())
                    .col(string(Credential::Kind).not_null())
                    .col(text_null(Credential::Description))
                    .col(text(Credential::PublicJson).not_null().default("{}"))
                    .col(text(Credential::Secret).not_null().default(""))
                    .col(timestamp(Credential::CreatedAt).default(Expr::current_timestamp()))
                    .col(timestamp(Credential::UpdatedAt).default(Expr::current_timestamp()))
                    .to_owned(),
            )
            .await?;
        manager
            .create_table(
                Table::create()
                    .table(Variable::Table)
                    .if_not_exists()
                    .col(pk_auto(Variable::Id))
                    .col(string(Variable::Name).not_null().unique_key())
                    .col(text(Variable::Value).not_null().default(""))
                    .col(boolean(Variable::Secret).not_null().default(false))
                    .col(text_null(Variable::Description))
                    .col(timestamp(Variable::CreatedAt).default(Expr::current_timestamp()))
                    .col(timestamp(Variable::UpdatedAt).default(Expr::current_timestamp()))
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_table(Table::drop().table(Variable::Table).to_owned()).await?;
        manager.drop_table(Table::drop().table(Credential::Table).to_owned()).await
    }
}

#[derive(DeriveIden)]
enum Credential {
    #[sea_orm(iden = "credentials")]
    Table,
    Id,
    Name,
    Kind,
    Description,
    #[sea_orm(iden = "public_json")]
    PublicJson,
    Secret,
    #[sea_orm(iden = "created_at")]
    CreatedAt,
    #[sea_orm(iden = "updated_at")]
    UpdatedAt,
}

#[derive(DeriveIden)]
enum Variable {
    #[sea_orm(iden = "variables")]
    Table,
    Id,
    Name,
    Value,
    Secret,
    Description,
    #[sea_orm(iden = "created_at")]
    CreatedAt,
    #[sea_orm(iden = "updated_at")]
    UpdatedAt,
}
