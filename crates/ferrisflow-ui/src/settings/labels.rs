//! The inputs that label a connection or variable, shared by both forms.

use ferrisflow_client::{Labels, secrets};
use gpui_kit::{
    AppContext as _, Context, Entity, ParentElement as _, Window,
    component::{
        form::{Field, Form},
        input::{Input, InputState},
    },
};

pub struct LabelInputs {
    tags: Entity<InputState>,
    mime_types: Entity<InputState>,
    schemas: Entity<InputState>,
    default_for: Entity<InputState>,
}

impl LabelInputs {
    pub fn new<T>(saved: Option<&Labels>, window: &mut Window, cx: &mut Context<T>) -> Self {
        let saved = saved.cloned().unwrap_or_default();
        let mut input = |values: Vec<String>, placeholder: &'static str| {
            let value = values.join(", ");
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder).default_value(value))
        };
        Self {
            tags: input(saved.tags, "reports, audit"),
            mime_types: input(saved.mime_types, "image/png"),
            schemas: input(saved.schemas, "invoice"),
            default_for: input(saved.default_for, "Not a default"),
        }
    }

    pub fn read<T>(&self, cx: &Context<T>) -> Labels {
        let text = |state: &Entity<InputState>| state.read(cx).value().to_string();
        secrets::labels(&text(&self.tags), &text(&self.mime_types), &text(&self.schemas), &text(&self.default_for))
    }

    /// Adds the four fields. `slots` says what can be written in "Default for".
    pub fn add_to(&self, form: Form, slots: &'static str) -> Form {
        let field = |label: &'static str, state: &Entity<InputState>| {
            Field::new().label(label).child(Input::new(state).aria_label(label))
        };
        form.child(field("Tags", &self.tags))
            .child(field("MIME types", &self.mime_types))
            .child(field("Schemas", &self.schemas))
            .child(field("Default for", &self.default_for).description(slots))
    }
}
