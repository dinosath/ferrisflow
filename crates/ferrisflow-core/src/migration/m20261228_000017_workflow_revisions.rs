use sea_orm_migration::{prelude::*, schema::*};

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // No foreign key to `workflows`: the revisions of a deleted workflow are what it is
        // recovered from.
        manager
            .create_table(
                Table::create()
                    .table(Revision::Table)
                    .if_not_exists()
                    .col(pk_auto(Revision::Id))
                    .col(integer(Revision::WorkflowId))
                    .col(integer(Revision::Revision))
                    .col(string(Revision::Change))
                    .col(integer_null(Revision::RestoredFrom))
                    .col(timestamp(Revision::RecordedAt))
                    .col(timestamp(Revision::WorkflowCreatedAt))
                    .col(string(Revision::Name))
                    .col(text_null(Revision::Description))
                    .col(boolean(Revision::Active))
                    .col(integer(Revision::Version))
                    .col(text(Revision::DefinitionJson))
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("idx_workflow_revisions_workflow_revision")
                    .table(Revision::Table)
                    .col(Revision::WorkflowId)
                    .col(Revision::Revision)
                    .unique()
                    .to_owned(),
            )
            .await?;
        // Workflows saved before there was a history start theirs with what is stored now.
        manager
            .get_connection()
            .execute_unprepared(
                "INSERT INTO workflow_revisions (workflow_id, revision, change, recorded_at, \
                 workflow_created_at, name, description, active, version, definition_json) \
                 SELECT id, 1, 'existing', last_updated, created_at, name, description, active, \
                 version, definition_json FROM workflows",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_table(Table::drop().table(Revision::Table).to_owned()).await
    }
}

#[derive(DeriveIden)]
enum Revision {
    #[sea_orm(iden = "workflow_revisions")]
    Table,
    Id,
    #[sea_orm(iden = "workflow_id")]
    WorkflowId,
    Revision,
    Change,
    #[sea_orm(iden = "restored_from")]
    RestoredFrom,
    #[sea_orm(iden = "recorded_at")]
    RecordedAt,
    #[sea_orm(iden = "workflow_created_at")]
    WorkflowCreatedAt,
    Name,
    Description,
    Active,
    Version,
    #[sea_orm(iden = "definition_json")]
    DefinitionJson,
}
