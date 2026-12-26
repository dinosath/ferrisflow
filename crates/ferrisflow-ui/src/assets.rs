//! Icons. Components bring their own set; Ferrisflow adds the few it needs beyond it.
//!
//! On native platforms the component icons are compiled in. In the browser they are
//! fetched from `<origin>/assets/icons/`, which the web build ships alongside the wasm.

use gpui_kit::{AssetSource, Result, SharedString};
use ows_gpui_editor::EditorAssets;
use std::borrow::Cow;

/// Icons used by Ferrisflow's own views that the component set does not include.
const EXTRA_ICONS: [(&str, &[u8]); 17] = [
    ("icons/clock.svg", include_bytes!("../assets/icons/clock.svg")),
    ("icons/list-checks.svg", include_bytes!("../assets/icons/list-checks.svg")),
    ("icons/log-out.svg", include_bytes!("../assets/icons/log-out.svg")),
    ("icons/trash.svg", include_bytes!("../assets/icons/trash.svg")),
    ("icons/workflow.svg", include_bytes!("../assets/icons/workflow.svg")),
    ("icons/table.svg", include_bytes!("../assets/icons/table.svg")),
    ("icons/key.svg", include_bytes!("../assets/icons/key.svg")),
    ("icons/variable.svg", include_bytes!("../assets/icons/variable.svg")),
    ("icons/plug.svg", include_bytes!("../assets/icons/plug.svg")),
    ("icons/sparkles.svg", include_bytes!("../assets/icons/sparkles.svg")),
    ("icons/download.svg", include_bytes!("../assets/icons/download.svg")),
    ("icons/upload.svg", include_bytes!("../assets/icons/upload.svg")),
    ("icons/file-code.svg", include_bytes!("../assets/icons/file-code.svg")),
    ("icons/pencil.svg", include_bytes!("../assets/icons/pencil.svg")),
    ("icons/square-pen.svg", include_bytes!("../assets/icons/square-pen.svg")),
    ("icons/link.svg", include_bytes!("../assets/icons/link.svg")),
    ("icons/save.svg", include_bytes!("../assets/icons/save.svg")),
];

/// The app's [`AssetSource`]: Ferrisflow's extra icons first, then the component set.
pub struct AppAssets {
    components: Box<dyn AssetSource>,
}

impl AppAssets {
    /// Component icons compiled into the binary (macOS, Windows, Linux, iOS).
    #[cfg(not(target_family = "wasm"))]
    pub fn embedded() -> Self {
        Self { components: Box::new(EditorAssets::new(gpui_kit::assets::Assets)) }
    }

    /// Component icons fetched from `endpoint` (the browser). `endpoint` is the page origin.
    #[cfg(target_family = "wasm")]
    pub fn fetched(endpoint: impl Into<SharedString>) -> Self {
        Self { components: Box::new(EditorAssets::new(gpui_kit::assets::Assets::new(endpoint))) }
    }
}

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some((_, bytes)) = EXTRA_ICONS.iter().find(|(name, _)| *name == path) {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        self.components.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = self.components.list(path)?;
        paths.extend(
            EXTRA_ICONS
                .iter()
                .filter(|(name, _)| name.starts_with(path))
                .map(|(name, _)| SharedString::from(*name)),
        );
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}
