//! Pages for GPUI Kit, described as JSON.
//!
//! A page is a tree of nodes named after GPUI Kit components, with style tokens instead of colours
//! and pixels, `{{ … }}` expressions instead of code, and actions that run the host's workflows.
//! JSON is read into typed values once ([`PageDocument::from_json`]); everything after that works on
//! the typed page.
//!
//! The crate knows nothing about the application it is used in. A host supplies data and runs
//! workflows through `render::PageHost` (with the `render` feature).

mod action;
pub mod binding;
mod data;
mod document;
mod edit;
pub mod export;
pub mod form;
mod node;
pub mod project;
#[cfg(feature = "render")]
pub mod render;
mod starter;
mod style;
pub mod table;
mod text;
mod widget;

pub use action::{ActionRef, Effect, Tone, WorkflowRef};
pub use binding::{Binding, BindingError, Condition, Mapping, Scope, ScopeSet, Scopes, Template};
pub use data::{DataSourceSpec, LoadState, LoadedSource, SourceKind};
pub use document::{DocumentError, Issue, Overlay, OverlayKind, PageDocument, ParamSpec, SCHEMA_VERSION};
pub use edit::Place;
pub use node::*;
pub use style::{
    Breakpoint, ColorRole, Columns, Height, Items, Justify, Rounded, Space, StyleTokens, TextAlign, TextSize, Weight,
    Width,
};
pub use text::{NodeId, Text};
pub use widget::{InputType, WidgetError, WidgetInput, WidgetRegistry, WidgetTemplate};
