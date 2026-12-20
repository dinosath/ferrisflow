use sea_orm_migration::{prelude::*, schema::*};

#[derive(DeriveMigrationName)]
pub struct Migration;

/// When someone opened a run. A failed run stays pinned on Home until it is acknowledged.
#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Executions::Table)
                    .add_column(timestamp_null(Executions::AcknowledgedAt))
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter().table(Executions::Table).drop_column(Executions::AcknowledgedAt).to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
enum Executions {
    #[sea_orm(iden = "executions")]
    Table,
    #[sea_orm(iden = "acknowledged_at")]
    AcknowledgedAt,
}
