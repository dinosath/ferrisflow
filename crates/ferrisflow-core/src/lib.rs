//! Ferrisflow core: the data model, migrations, workflow engine and the CRUD
//! services every front end uses. No HTTP and no UI live here, so the desktop
//! and mobile apps embed it and work fully offline.

mod app_database;
pub mod db_triggers;
pub mod error;
pub mod migration;
pub mod models {
    automod::dir!(pub "src/models");
}
pub mod ows;
pub mod plugin_resources;
pub mod primitives;
pub mod protected;
pub mod services;
pub mod store;
pub mod table_records;
pub mod vault;
pub mod workflow_role;
pub mod workflow_schedules;

pub use error::{CoreError, CoreResult};
pub use store::{Core, OpenOptions};
