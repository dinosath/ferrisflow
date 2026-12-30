//! Ferrisflow's GPUI views, shared by the desktop, web and mobile apps.
//!
//! The crate knows nothing about where data lives: every view takes a
//! [`Backend`](ferrisflow_client::Backend). The app crates choose which one.

mod account;
mod app;
mod data_tables;
mod data_transfer;
mod assets;
mod executions;
mod files;
mod hubs;
mod images;
mod nav;
mod overview;
mod palette;
mod page_builder;
mod page_editor;
mod page_host;
mod page_screen;
mod pages;
mod plugin_menu;
mod plugins;
mod parts;
mod run_view;
mod settings;
mod sign_in;
mod status_bead;
mod table_layout;
mod theme;
mod visitor;
mod workflow_records;
mod workflows;

pub use app::FerrisflowApp;
pub use assets::AppAssets;

use ferrisflow_client::Backend;
use gpui_kit::{App, AppContext as _, TaskExt as _, WindowOptions};
#[cfg(not(target_family = "wasm"))]
use gpui_kit::{Bounds, SharedString, Size, TitlebarOptions, WindowBounds, px, size};
use std::rc::Rc;

/// Initialise the component library and the theme. Call once, first, inside `Application::run`.
pub fn init(cx: &mut App) {
    gpui_kit::init(cx);
    cx.text_system().add_fonts(theme::bundled_fonts()).expect("the bundled fonts are valid");
    // Until the stored choice is read, the theme follows the system.
    theme::apply(ferrisflow_client::theme_palette::ThemeChoice::System, cx);
    // The node editor is drawn in the same theme as the rest of the app.
    ows_gpui_editor::follow_app_theme(cx);
    palette::bind_keys(cx);
    executions::bind_keys(cx);
    page_builder::bind_keys(cx);
}

/// Open the main window showing the whole app, backed by `backend`.
pub fn open_main_window(backend: Rc<dyn Backend>, cx: &mut App) {
    gpui_kit::open_window(window_options(cx), cx, move |window, cx| {
        cx.new(|cx| FerrisflowApp::new(backend, window, cx))
    })
    .detach_and_log_err(cx);
}

/// Where and how big the main window opens. A browser tab is sized by the page, so
/// this only applies to the desktop and mobile apps.
#[cfg(not(target_family = "wasm"))]
fn window_options(cx: &App) -> WindowOptions {
    let preferred = size(px(1280.), px(800.));
    // Never open larger than the screen, and keep the window centered on it.
    let size = cx.primary_display().map_or(preferred, |display| {
        let available = display.bounds().size;
        Size { width: preferred.width.min(available.width * 0.9), height: preferred.height.min(available.height * 0.9) }
    });
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size, cx))),
        window_min_size: Some(self::size(px(720.), px(480.))),
        titlebar: Some(TitlebarOptions { title: Some(SharedString::from("Ferrisflow")), ..Default::default() }),
        ..Default::default()
    }
}

#[cfg(target_family = "wasm")]
fn window_options(_: &App) -> WindowOptions {
    WindowOptions::default()
}
