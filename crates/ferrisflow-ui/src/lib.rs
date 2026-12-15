//! Ferrisflow's GPUI views, shared by the desktop, web and mobile apps.
//!
//! The crate knows nothing about where data lives: every view takes a
//! [`Backend`](ferrisflow_client::Backend). The app crates choose which one.

mod app;
mod assets;
mod executions;
mod nav;
mod parts;
mod settings;
mod sign_in;
mod workflows;

pub use app::FerrisflowApp;
pub use assets::AppAssets;

use ferrisflow_client::Backend;
use gpui_kit::{App, AppContext as _, TaskExt as _, WindowOptions};
use std::rc::Rc;

/// Initialise the component library. Call once, first, inside `Application::run`.
pub fn init(cx: &mut App) {
    gpui_kit::init(cx);
}

/// Open the main window showing the whole app, backed by `backend`.
pub fn open_main_window(backend: Rc<dyn Backend>, cx: &mut App) {
    gpui_kit::open_window(WindowOptions::default(), cx, move |window, cx| {
        cx.new(|cx| FerrisflowApp::new(backend, window, cx))
    })
    .detach_and_log_err(cx);
}
