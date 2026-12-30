//! Keeps how a table is arranged in the preferences of this device.

use ferrisflow_client::Backend;
use gpui_kit_json::render::table::LayoutStore;
use gpui_kit_json::table::layout_key;
use std::rc::Rc;

/// The place for the layout of the table named `id`. A layout that can't be read or written, as for a
/// visitor, only lasts as long as the screen.
pub(crate) fn store(backend: &Rc<dyn Backend>, id: &str) -> LayoutStore {
    let (key, reads, writes) = (layout_key(id), backend.clone(), backend.clone());
    let kept = key.clone();
    LayoutStore::new(
        move || {
            let (backend, key) = (reads.clone(), key.clone());
            async move { backend.preference(&key).await.ok().flatten() }
        },
        move |layout| {
            let (backend, key) = (writes.clone(), kept.clone());
            async move {
                backend.set_preference(&key, &layout).await.ok();
            }
        },
    )
}
