//! Draws pages with GPUI Kit components and runs what they are set to do.
//!
//! [`PageView`] is one open page. The application behind it is a [`PageHost`]: it loads data, runs
//! workflows and moves between screens. Nothing here performs a side effect by itself.

mod charts;
mod controls;
mod data;
mod nodes;
mod page;
mod rows;
mod style;
pub mod table;

pub use data::{PageDataStore, RunKey, SourceChanged, SourceContext, WorkflowRunner};
pub use page::{Decorator, PageView};
pub use style::{apply as apply_style, chart_color, color};

use crate::{DataSourceSpec, NodeId, WorkflowRef};
use futures_util::future::LocalBoxFuture;
use gpui_kit::{App, ImageSource, Window};
use serde_json::Value;

/// The application a page runs in.
pub trait PageHost {
    /// Loads a data source. `input` is the source's input with its expressions filled in.
    fn load(
        &self, source: &DataSourceSpec, input: Value, context: SourceContext,
    ) -> LocalBoxFuture<'static, Result<Value, String>>;

    /// Runs a workflow and returns its output. The host checks who may run it.
    fn run(&self, workflow: &WorkflowRef, input: Value) -> LocalBoxFuture<'static, Result<Value, String>>;

    /// Goes to another screen, or opens an https address. Called while the page is updating, so the
    /// host should wait with replacing the page.
    fn navigate(&self, to: &str, window: &mut Window, cx: &mut App);

    /// Whether whoever is looking may run workflows. Controls that need one are disabled otherwise.
    fn can_run(&self) -> bool;

    /// The picture at an address, or `None` when there is none.
    fn picture(&self, src: &str) -> Option<ImageSource>;

    /// Where the arrangement of a table of this page is kept. Without a place it lasts as long as the page
    /// is open.
    fn table_layout(&self, _node: &NodeId) -> Option<table::LayoutStore> {
        None
    }
}
