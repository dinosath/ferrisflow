//! Editing one workflow: its details, its definition, and running it.

mod host;

use super::assistant::{AssistantEvent, AssistantPanel};
use super::settings_dialog::SettingsDialog;
use crate::nav::{Navigate, Route};
use crate::parts;
use ferrisflow_client::{Backend, Remote, Workflow, WorkflowDraft, format};
use gpui_kit::assets::IconName;
use gpui_kit::component::Disableable as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{Focusable as _, InteractiveElement as _};
use gpui_kit::{
    AppContext as _, Context, Entity, EventEmitter, IntoElement, ParentElement as _, Render, Styled as _,
    Subscription, Task, Window, div,
    component::{
        ActiveTheme as _, WindowExt as _,
        button::{Button, ButtonVariant, ButtonVariants as _},
        dialog::DialogButtonProps,
        h_flex,
        input::{Escape, Input, InputEvent, InputState},
        notification::NotificationType,
        spinner::Spinner,
        switch::Switch,
        v_flex,
    },
};
use ows_gpui_editor::{EditorEvent, WorkflowExample};
use std::rc::Rc;

impl EventEmitter<Navigate> for WorkflowEditor {}

pub struct WorkflowEditor {
    backend: Rc<dyn Backend>,
    id: i32,
    /// The workflow as last loaded or saved; edits are measured against it.
    saved: Remote<Workflow>,
    name: Entity<InputState>,
    rename_name: Entity<InputState>,
    description: Entity<InputState>,
    /// The node editor from ows-rs, which holds the definition text.
    nodes: Entity<ows_gpui_editor::WorkflowEditor>,
    assistant: Entity<AssistantPanel>,
    assistant_open: bool,
    active: bool,
    version: i32,
    saving: bool,
    running: bool,
    /// The JSON a run started from the editor is given.
    run_input: String,
    /// The database kind and its tables, for the database trigger's settings.
    database: (String, Vec<String>),
    _subscriptions: Vec<Subscription>,
    /// The name is being edited in the title.
    renaming: bool,
    _validate_task: Option<Task<()>>,
    _listen_task: Option<Task<()>>,
    _history_task: Option<Task<()>>,
    _tables_task: Option<Task<()>>,
}

impl WorkflowEditor {
    pub fn new(backend: Rc<dyn Backend>, id: i32, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Name"));
        let rename_name = cx.new(|cx| InputState::new(window, cx).placeholder("Name"));
        let description = cx.new(|cx| InputState::new(window, cx).placeholder("What does it do?"));
        // Any edit can change whether there is something to save.
        let watch = |cx: &mut Context<Self>, state: &Entity<InputState>, window: &mut Window| {
            cx.subscribe_in(state, window, |_, _, _: &InputEvent, _, cx| cx.notify())
        };
        let nodes = cx.new(|cx| ows_gpui_editor::WorkflowEditor::new(window, cx));
        nodes.update(cx, |nodes, cx| {
            let examples = ows_gpui_editor::core_node_workflows()
                .into_iter()
                .map(|(name, _)| WorkflowExample { id: name.to_owned(), label: name.to_owned() })
                .collect();
            nodes.set_examples(examples, cx);
        });
        let assistant = cx.new(|cx| AssistantPanel::new(backend.clone(), nodes.clone(), window, cx));
        let subscriptions = vec![
            cx.subscribe_in(&nodes, window, |this, _, event: &EditorEvent, window, cx| {
                this.on_editor_event(event, window, cx)
            }),
            cx.subscribe_in(&assistant, window, |this, _, event: &AssistantEvent, window, cx| {
                let AssistantEvent::Proposed(definition) = event;
                this.set_definition(format::pretty_json(definition), window, cx);
                window.push_notification(
                    (NotificationType::Info, "The assistant changed the definition. Review it, then save."),
                    cx,
                );
            }),
            watch(cx, &name, window),
            cx.subscribe_in(&rename_name, window, |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    this.finish_rename(window, cx);
                }
            }),
            watch(cx, &description, window),
        ];
        let mut this = Self {
            backend,
            id,
            saved: Remote::default(),
            name,
            rename_name,
            description,
            nodes,
            assistant,
            assistant_open: false,
            active: false,
            version: 1,
            saving: false,
            running: false,
            run_input: "{}".to_owned(),
            database: Default::default(),
            _subscriptions: subscriptions,
            renaming: false,
            _validate_task: None,
            _listen_task: None,
            _history_task: None,
            _tables_task: None,
        };
        this.load(window, cx);
        this.load_history(cx);
        this.load_tables(cx);
        this
    }

    fn definition(&self, cx: &Context<Self>) -> String {
        self.nodes.read(cx).definition().to_owned()
    }

    /// Replaces the definition from outside the node editor, and checks it.
    fn set_definition(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.nodes.update(cx, |nodes, cx| nodes.set_definition(text.clone(), window, cx));
        self.validate(text, cx);
        cx.notify();
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let revision = self.saved.begin();
        let (backend, id) = (self.backend.clone(), self.id);
        cx.spawn_in(window, async move |this, cx| {
            let result = backend.workflow(id).await;
            this.update_in(cx, |this, window, cx| {
                if let Ok(workflow) = &result {
                    this.show(workflow, window, cx);
                }
                this.saved.finish(revision, result);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Put a stored workflow into the form fields.
    fn show(&mut self, workflow: &Workflow, window: &mut Window, cx: &mut Context<Self>) {
        self.name.update(cx, |state, cx| state.set_value(workflow.name.clone(), window, cx));
        self.description.update(cx, |state, cx| {
            state.set_value(workflow.description.clone().unwrap_or_default(), window, cx)
        });
        self.set_definition(format::pretty_json(&workflow.definition_json), window, cx);
        self.active = workflow.active;
        self.version = workflow.version;
    }

    fn draft(&self, cx: &Context<Self>) -> WorkflowDraft {
        let description = self.description.read(cx).value().trim().to_owned();
        WorkflowDraft {
            name: self.name.read(cx).value().trim().to_owned(),
            description: (!description.is_empty()).then_some(description),
            active: self.active,
            version: self.version,
            definition_json: self.definition(cx),
        }
    }

    /// Whether the form differs from what is stored.
    fn is_dirty(&self, cx: &Context<Self>) -> bool {
        let Some(saved) = self.saved.value() else { return false };
        let draft = self.draft(cx);
        draft.name != saved.name
            || draft.description != saved.description
            || draft.active != saved.active
            || draft.version != saved.version
            || !same_definition(&draft.definition_json, &saved.definition_json)
    }

    fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let definition = self.definition(cx);
        let (version, id) = (self.version, self.id);
        let backend = self.backend.clone();
        let settings = cx.new(|cx| SettingsDialog::new(backend, &definition, version, id, window, cx));
        let editor = cx.entity();
        window.open_dialog(cx, move |dialog, _, _| {
            let (editor, settings_view) = (editor.clone(), settings.clone());
            dialog
                .title("Workflow settings")
                .w(gpui_kit::px(560.))
                .child(settings.clone())
                .button_props(DialogButtonProps::default().ok_text("Apply"))
                .footer(crate::parts::confirm_footer("Apply"))
                .on_ok(move |_, window, cx| {
                    editor.update(cx, |editor, cx| editor.apply_settings(&settings_view, window, cx))
                })
        });
    }

    /// Fold the dialog into the form. Returns whether the dialog may close.
    fn apply_settings(
        &mut self, settings: &Entity<SettingsDialog>, window: &mut Window, cx: &mut Context<Self>,
    ) -> bool {
        let definition = self.definition(cx);
        match settings.read(cx).apply(&definition, cx) {
            Ok((definition, version)) => {
                self.set_definition(definition, window, cx);
                self.version = version;
                cx.notify();
                true
            }
            Err(message) => {
                window.push_notification((NotificationType::Error, message), cx);
                false
            }
        }
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_dirty(cx) {
            cx.emit(Navigate(Route::Workflows));
            return;
        }
        let editor = cx.entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let editor = editor.clone();
            alert
                .title("Discard changes?")
                .description("The edits to this workflow haven’t been saved.")
                .confirm()
                .ok_text("Discard changes")
                .ok_variant(ButtonVariant::Danger)
                .show_cancel(true)
                .on_ok(move |_, _, cx| {
                    editor.update(cx, |_, cx| cx.emit(Navigate(Route::Workflows)));
                    true
                })
        });
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.saving = true;
        cx.notify();
        let (backend, id, draft) = (self.backend.clone(), self.id, self.draft(cx));
        cx.spawn_in(window, async move |this, cx| {
            let result = backend.update_workflow(id, &draft).await;
            this.update_in(cx, |this, window, cx| {
                this.saving = false;
                match result {
                    Ok(workflow) => {
                        let revision = this.saved.begin();
                        this.saved.finish(revision, Ok(workflow));
                    }
                    Err(error) => {
                        window.push_notification(
                            (NotificationType::Error, format!("Couldn’t save. {}", error.message())),
                            cx,
                        );
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The page's own actions; Run, Import and the rest are in the node editor's toolbar.
    fn render_toolbar(&self, dirty: bool, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .gap_2()
            .child(
                Button::new("toggle-assistant")
                    .outline()
                    .label("Assistant")
                    .when(self.assistant_open, |button| button.primary())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.assistant_open = !this.assistant_open;
                        cx.notify();
                    })),
            )
            .child(
                Button::new("workflow-settings")
                    .outline()
                    .label("Settings…")
                    .on_click(cx.listener(|this, _, window, cx| this.open_settings(window, cx))),
            )
            .child(
                Button::new("save-workflow")
                    .primary()
                    .label("Save")
                    .loading(self.saving)
                    .disabled(!dirty || self.saving)
                    .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
            )
    }

    /// The description and whether the workflow runs by itself, above the node editor.
    fn render_details(&self, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .gap_4()
            .px_6()
            .py_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(div().flex_1().child(Input::new(&self.description).aria_label("Description")))
            .child(
                Switch::new("workflow-active")
                    .label("Run on its triggers and schedule")
                    .checked(self.active)
                    .on_change(cx.listener(|this, checked, _, cx| {
                        this.active = *checked;
                        cx.notify();
                    })),
            )
    }

    /// Edit the name in the title. The name is the draft, so Save still decides what is stored.
    fn begin_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.renaming = true;
        let current = self.name.read(cx).value().to_string();
        self.rename_name.update(cx, |state, cx| state.set_value(current, window, cx));
        self.rename_name.read(cx).focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    /// Escape: leave the title as it was before the rename.
    fn cancel_rename(&mut self, cx: &mut Context<Self>) {
        if !self.renaming {
            return;
        }
        self.renaming = false;
        cx.notify();
    }

    fn finish_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.renaming {
            return;
        }
        self.renaming = false;
        let renamed = self.rename_name.read(cx).value().trim().to_owned();
        if renamed.is_empty() {
            // A blank name can't be saved, so the last saved name comes back.
            let previous = self.saved.value().map(|workflow| workflow.name.clone()).unwrap_or_default();
            self.name.update(cx, |state, cx| state.set_value(previous, window, cx));
            window.push_notification((NotificationType::Warning, "Name the workflow to keep it."), cx);
        } else {
            self.name.update(cx, |state, cx| state.set_value(renamed, window, cx));
        }
        cx.notify();
    }
}

/// Whether two definition texts say the same thing, however they are laid out or ordered. The
/// backend normalizes what it stores, so the text that comes back from a save differs.
fn same_definition(left: &str, right: &str) -> bool {
    match (serde_json::from_str::<serde_json::Value>(left), serde_json::from_str::<serde_json::Value>(right)) {
        (Ok(left), Ok(right)) => left == right,
        _ => left == right,
    }
}

impl Render for WorkflowEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dirty = self.is_dirty(cx);
        let draft = self.name.read(cx).value().trim().to_owned();
        let title = if draft.is_empty() { "Workflow".to_owned() } else { draft };
        let title_element = if self.renaming {
            div()
                .on_action(cx.listener(|this, _: &Escape, _, cx| this.cancel_rename(cx)))
                .child(Input::new(&self.rename_name).w_64().aria_label("Workflow name"))
                .into_any_element()
        } else if self.saved.value().is_some() {
            Button::new("rename-workflow")
                .ghost()
                .label(title)
                .tooltip("Rename workflow")
                .on_click(cx.listener(|this, _, window, cx| this.begin_rename(window, cx)))
                .into_any_element()
        } else {
            div().child(title).into_any_element()
        };
        let body = if self.saved.is_first_load() {
            v_flex().p_6().child(Spinner::new()).into_any_element()
        } else if let (Some(message), None) = (self.saved.error(), self.saved.value()) {
            v_flex()
                .p_6()
                .child(parts::load_error("editor-error", message.to_owned().into(), cx.listener(|this, _, window, cx| this.load(window, cx))))
                .into_any_element()
        } else {
            v_flex()
                .flex_1()
                .min_h_0()
                .child(self.render_details(cx))
                .child(
                    h_flex()
                        .flex_1()
                        .min_h_0()
                        .items_stretch()
                        .child(div().flex_1().min_w_0().h_full().child(self.nodes.clone()))
                        .when(self.assistant_open, |row| {
                            row.child(
                                v_flex()
                                    .w(gpui_kit::px(360.))
                                    .p_4()
                                    .border_l_1()
                                    .border_color(cx.theme().border)
                                    .child(self.assistant.clone()),
                            )
                        }),
                )
                .into_any_element()
        };
        v_flex()
            .size_full()
            .child(parts::page_header_with(
                title_element,
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("close-editor")
                            .ghost()
                            .icon(IconName::ArrowLeft)
                            .label("Workflows")
                            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
                    )
                    .child(self.render_toolbar(dirty, cx)),
                cx,
            ))
            .child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::same_definition;

    #[test]
    fn layout_and_key_order_are_not_changes() {
        assert!(same_definition(r#"{"a":1,"b":2}"#, "{\n  \"b\": 2,\n  \"a\": 1\n}"));
        assert!(!same_definition(r#"{"a":1}"#, r#"{"a":2}"#));
        assert!(same_definition("not json", "not json"));
        assert!(!same_definition("not json", "{}"));
    }
}
