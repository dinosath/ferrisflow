use sea_orm_migration::{prelude::*, schema::*};

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for table in ["credentials", "variables"] {
            manager
                .alter_table(
                    Table::alter()
                        .table(Alias::new(table))
                        .add_column(string(Alias::new("labels_json")).not_null().default("{}"))
                        .to_owned(),
                )
                .await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for table in ["credentials", "variables"] {
            manager
                .alter_table(Table::alter().table(Alias::new(table)).drop_column(Alias::new("labels_json")).to_owned())
                .await?;
        }
        Ok(())
    }
}
