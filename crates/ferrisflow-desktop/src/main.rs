//! Ferrisflow for macOS, Windows and Linux. Data lives in a SQLite file on this
//! computer, so everything works without a network or a server.

use ferrisflow_local::{LocalStore, default_data_dir};

fn main() {
    let Some(data_dir) = default_data_dir() else {
        eprintln!("Couldn’t find a place to keep Ferrisflow’s data. Set FERRISFLOW_DATA_DIR and try again.");
        std::process::exit(1);
    };
    // The store owns the runtime the database runs on; it must outlive the app.
    let store = match LocalStore::open(&data_dir) {
        Ok(store) => store,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let backend = store.backend();

    gpui_kit::application().with_assets(ferrisflow_ui::AppAssets::embedded()).run(move |cx| {
        ferrisflow_ui::init(cx);
        ferrisflow_ui::open_main_window(backend, cx);
        cx.activate(true);
    });
    drop(store);
}
