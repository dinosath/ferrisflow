use sea_orm_migration::{prelude::*, schema::*};

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Credential::Table)
                    .add_column(string(Credential::Scope).not_null().default("workspace"))
                    .to_owned(),
            )
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table(Credential::Table)
                    .add_column(string_null(Credential::ScopeTarget))
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(Table::alter().table(Credential::Table).drop_column(Credential::ScopeTarget).to_owned())
            .await?;
        manager
            .alter_table(Table::alter().table(Credential::Table).drop_column(Credential::Scope).to_owned())
            .await
    }
}

#[derive(DeriveIden)]
enum Credential {
    #[sea_orm(iden = "credentials")]
    Table,
    Scope,
    #[sea_orm(iden = "scope_target")]
    ScopeTarget,
}
