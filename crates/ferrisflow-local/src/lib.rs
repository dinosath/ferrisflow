//! Everything an offline app needs before it can draw its first frame: a Tokio
//! runtime for the database, the SQLite file in the app's data directory, and a
//! [`LocalBackend`] the views can use.

use ferrisflow_client::LocalBackend;
use ferrisflow_core::{Core, OpenOptions};
use std::{path::{Path, PathBuf}, rc::Rc};

/// File name of the on-device database inside the data directory.
const DATABASE_FILE: &str = "ferrisflow.db";

/// Why the local store could not start.
#[derive(Debug, thiserror::Error)]
pub enum LocalError {
    #[error("Couldn’t create the data folder {path}: {source}")]
    DataDirectory { path: PathBuf, source: std::io::Error },
    #[error("Couldn’t start the background runtime: {0}")]
    Runtime(std::io::Error),
    #[error("Couldn’t open the Ferrisflow database: {0}")]
    Database(#[from] ferrisflow_core::CoreError),
}

/// The running local store. Keep it alive for as long as the app runs: dropping it
/// stops the runtime that the database and workflow schedules run on.
pub struct LocalStore {
    runtime: tokio::runtime::Runtime,
    core: Core,
}

impl LocalStore {
    /// Open (creating if needed) the database in `data_dir` and start schedules.
    pub fn open(data_dir: &Path) -> Result<Self, LocalError> {
        let store = Self::open_without_background(data_dir)?;
        store.start_background();
        Ok(store)
    }

    /// Start workflow schedules and database-event listeners.
    pub fn start_background(&self) {
        let _guard = self.runtime.enter();
        self.core.start_background();
    }

    /// Like [`LocalStore::open`], but schedules stay still. For tools that open a store the
    /// app may already be running, so nothing fires twice.
    pub fn open_without_background(data_dir: &Path) -> Result<Self, LocalError> {
        std::fs::create_dir_all(data_dir).map_err(|source| LocalError::DataDirectory {
            path: data_dir.to_owned(),
            source,
        })?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("ferrisflow-core")
            .enable_all()
            .build()
            .map_err(LocalError::Runtime)?;
        let options = OpenOptions::sqlite_file(data_dir.join(DATABASE_FILE));
        let core = runtime.block_on(Core::open(options))?;
        tracing::info!(directory = %data_dir.display(), "opened the local Ferrisflow store");
        Ok(Self { runtime, core })
    }

    /// A backend for the views, running on this store's runtime.
    pub fn backend(&self) -> Rc<LocalBackend> {
        Rc::new(LocalBackend::new(self.core.clone(), self.runtime.handle().clone()))
    }
}

/// The per-user data directory for Ferrisflow, following each platform's convention.
/// `FERRISFLOW_DATA_DIR` overrides it.
pub fn default_data_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("FERRISFLOW_DATA_DIR") {
        return Some(PathBuf::from(dir));
    }
    #[cfg(target_os = "macos")]
    let base = std::env::var_os("HOME").map(|home| PathBuf::from(home).join("Library/Application Support"));
    #[cfg(target_os = "windows")]
    let base = std::env::var_os("APPDATA").map(PathBuf::from);
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")));
    base.map(|base| base.join("ferrisflow"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferrisflow_client::{Backend, ListQuery, WorkflowDraft};

    #[test]
    fn opens_a_store_in_a_fresh_directory_and_persists_between_launches() {
        let dir = std::env::temp_dir().join(format!("ferrisflow-local-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let first = LocalStore::open(&dir).expect("first launch");
        let backend = first.backend();
        let created = futures_lite_block_on(backend.create_workflow(&WorkflowDraft::blank("Kept")));
        assert_eq!(created.expect("create").name, "Kept");
        drop(first);

        // A second launch finds the same data: nothing needed a network or a server.
        let second = LocalStore::open(&dir).expect("second launch");
        let page = futures_lite_block_on(second.backend().list_workflows(&ListQuery {
            search: Some("Kept".into()),
            ..ListQuery::default()
        }))
        .expect("list");
        assert_eq!(page.total, 1);
        drop(second);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The views run futures on GPUI's executor; tests just need something that polls.
    fn futures_lite_block_on<T>(future: impl std::future::Future<Output = T>) -> T {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(future)
    }
}
