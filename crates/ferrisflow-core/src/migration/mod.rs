pub use sea_orm_migration::prelude::*;

mod m20220101_000001_init;
mod m20261025_000002_executions;
mod m20261025_000003_execution_logs;
mod m20261026_000004_database_events;
mod m20261028_000005_ai_providers;
mod m20261103_000006_content_manager;
mod m20261103_000007_plugins;
mod m20261104_000008_standalone_pages;
mod m20261117_000009_app_settings;
mod m20261117_000010_users;
mod m20261118_000011_user_passwords;
mod m20261219_000012_execution_acknowledgements;
mod m20261221_000013_credentials_and_variables;
mod m20261222_000014_credential_scopes;
mod m20261226_000015_labels;
mod m20261226_000016_plugin_visibility;
mod m20261228_000017_workflow_revisions;

pub struct Migrator;

#[async_trait::async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![
            Box::new(m20220101_000001_init::Migration),
            Box::new(m20261025_000002_executions::Migration),
            Box::new(m20261025_000003_execution_logs::Migration),
            Box::new(m20261026_000004_database_events::Migration),
            Box::new(m20261028_000005_ai_providers::Migration),
            Box::new(m20261103_000006_content_manager::Migration),
            Box::new(m20261103_000007_plugins::Migration),
            Box::new(m20261104_000008_standalone_pages::Migration),
            Box::new(m20261117_000009_app_settings::Migration),
            Box::new(m20261117_000010_users::Migration),
            Box::new(m20261118_000011_user_passwords::Migration),
            Box::new(m20261219_000012_execution_acknowledgements::Migration),
            Box::new(m20261221_000013_credentials_and_variables::Migration),
            Box::new(m20261222_000014_credential_scopes::Migration),
            Box::new(m20261226_000015_labels::Migration),
            Box::new(m20261226_000016_plugin_visibility::Migration),
            Box::new(m20261228_000017_workflow_revisions::Migration),
        ]
    }
}
