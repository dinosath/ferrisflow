//! Ferrisflow on iOS.
//!
//! GPUI Kit's phone support is experimental, and the platform layer is supplied by
//! the native host (see `README.md`). This crate is the Rust half of that contract:
//! the host creates the GPUI application, then calls [`mount`] from its app
//! callback to start the offline store and open the shared views.

use ferrisflow_local::LocalStore;
use gpui_kit::App;
use std::{cell::RefCell, path::Path};

thread_local! {
    /// The store owns the database runtime, so it lives as long as the app does.
    static STORE: RefCell<Option<LocalStore>> = const { RefCell::new(None) };
}

/// Start the offline store in `data_dir` (the app's Documents folder) and open the
/// main window. Call once, on the main thread, from the host's application callback.
pub fn mount(data_dir: &Path, cx: &mut App) -> Result<(), ferrisflow_local::LocalError> {
    let store = LocalStore::open(data_dir)?;
    let backend = store.backend();
    STORE.with(|slot| *slot.borrow_mut() = Some(store));
    ferrisflow_ui::init(cx);
    ferrisflow_ui::open_main_window(backend, cx);
    Ok(())
}
