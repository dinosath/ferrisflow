//! Icons. Components bring their own set; Ferrisflow adds the few it needs beyond it.
//!
//! On native platforms the component icons are compiled in. In the browser they are
//! fetched from `<origin>/assets/icons/`, which the web build ships alongside the wasm.

use gpui_kit::{AssetSource, Result, SharedString};
use ows_gpui_editor::EditorAssets;
use std::borrow::Cow;

macro_rules! embedded {
    ($($name:literal),+ $(,)?) => {
        [$((concat!("icons/", $name, ".svg"), include_bytes!(concat!("../assets/icons/", $name, ".svg")).as_slice())),+]
    };
}

/// Icons used by Ferrisflow's own views, or offered to pages, that the component set does not include.
const EXTRA_ICONS: &[(&str, &[u8])] = &embedded![
    "app-window", "bell-dot", "bookmark", "chart-area", "chart-column", "chart-line", "circle-dot",
    "clipboard-list", "clock", "columns-3", "database", "download", "file-code", "gauge", "hash",
    "heading", "image", "key", "layout-grid", "link", "list", "list-checks", "list-collapse",
    "list-tree", "log-out", "mail", "monitor", "mouse-pointer-click", "move-vertical", "package",
    "panel-top", "pencil", "pilcrow", "plug", "puzzle", "radar", "rows-3", "save", "shopping-cart",
    "sliders-horizontal", "smartphone", "sparkles", "square-check", "square-dashed", "square-pen",
    "table", "tablet", "tag", "text-cursor-input", "toggle-left", "trash", "trending-down",
    "trending-up", "type", "upload", "users", "variable", "workflow",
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_component_of_the_page_builder_has_an_icon() {
        let assets = AppAssets::embedded();
        for spec in gpui_kit_json::COMPONENTS {
            let path = format!("icons/{}.svg", spec.icon);
            assert!(matches!(assets.load(&path), Ok(Some(_))), "{} has no {path}", spec.name);
        }
    }
}
