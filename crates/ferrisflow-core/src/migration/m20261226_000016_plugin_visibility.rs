use sea_orm_migration::{prelude::*, schema::*};

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter().table(Plugin::Table).add_column(string_null(Plugin::Visibility)).to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(Table::alter().table(Plugin::Table).drop_column(Plugin::Visibility).to_owned())
            .await
    }
}

#[derive(DeriveIden)]
enum Plugin {
    #[sea_orm(iden = "plugins")]
    Table,
    Visibility,
}
