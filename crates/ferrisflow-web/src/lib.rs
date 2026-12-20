//! Browser entry point. The page serves this module's wasm; GPUI draws into a canvas
//! and the views call the REST API on the page's own origin.

#[cfg(target_family = "wasm")]
mod browser {
    use ferrisflow_client::HttpBackend;
    use gpui_kit::{Application, ApplicationHandle, platform::web_init, web::{CanvasFontFallback, WebBackendPreference, WebPlatform}};
    use std::{borrow::Cow, cell::RefCell, rc::Rc, sync::Arc};
    use wasm_bindgen::prelude::*;

    thread_local! {
        /// Keeps the application alive after `start` returns.
        static APPLICATION: RefCell<Option<ApplicationHandle>> = const { RefCell::new(None) };
    }

    #[wasm_bindgen(start)]
    pub fn start() {
        console_error_panic_hook::set_once();
        web_init();

        // The browser has no system fonts GPUI can use, so the UI font ships with the app.
        // Emoji and anything outside it fall back to the browser's own text rendering.
        let platform = Rc::new(WebPlatform::new_with_backend_and_font_fallback(
            false,
            WebBackendPreference::Auto,
            CanvasFontFallback::EmojiAndCjk,
        ));
        let http_client = Arc::new(platform.fetch_http_client());
        let origin = web_sys::window()
            .and_then(|window| window.location().origin().ok())
            .unwrap_or_default();
        let application = Application::with_platform(platform)
            .with_http_client(http_client)
            .with_assets(ferrisflow_ui::AppAssets::fetched(origin.clone()));
        let backend = Rc::new(HttpBackend::new(origin));

        let handle = application.run_embedded(move |cx| {
            let fonts = vec![
                Cow::Borrowed(include_bytes!("../fonts/Inter-Regular.ttf").as_slice()),
                Cow::Borrowed(include_bytes!("../fonts/JetBrainsMono-Regular.ttf").as_slice()),
                // GPUI's `.SystemUIFont` alias resolves to IBM Plex Sans on the web.
                Cow::Borrowed(include_bytes!("../fonts/IBMPlexSans-Regular.ttf").as_slice()),
            ];
            cx.text_system().add_fonts(fonts).expect("the bundled fonts are valid");
            ferrisflow_ui::init(cx);
            ferrisflow_ui::open_main_window(backend, cx);
            cx.activate(true);
        });
        APPLICATION.with(|slot| *slot.borrow_mut() = Some(handle));
    }
}
