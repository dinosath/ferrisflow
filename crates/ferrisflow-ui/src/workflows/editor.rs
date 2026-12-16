//! Editing one workflow: its details, its definition, and running it.

use super::assistant::{AssistantEvent, AssistantPanel};
use super::settings_dialog::SettingsDialog;
use crate::nav::{Navigate, Route};
use crate::parts;
use ferrisflow_client::{Remote, format};
use ferrisflow_client::{Backend, RunOutcome, Workflow, WorkflowDraft};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::component::Disableable as _;
use gpui_kit::InteractiveElement as _;
use gpui_kit::{
    App, AppContext as _, Context, Div, Entity, EventEmitter, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Subscription, Window, div,
    component::{
        ActiveTheme as _, WindowExt as _,
        alert::Alert,
        dialog::DialogButtonProps,
        button::{Button, ButtonVariants as _},
        form::{Field, Form},
        h_flex,
        input::{Input, InputEvent, InputState, Textarea, TextareaState},
        notification::NotificationType,
        scroll::ScrollableElement as _,
        spinner::Spinner,
        switch::Switch,
        v_flex,
    },
};
use std::rc::Rc;

impl EventEmitter<Navigate> for WorkflowEditor {}

/// Result of the last "Check definition".
enum Check {
    Valid,
    Invalid(SharedString),
}

pub struct WorkflowEditor {
    backend: Rc<dyn Backend>,
    id: i32,
    /// The workflow as last loaded or saved; edits are measured against it.
    saved: Remote<Workflow>,
    name: Entity<InputState>,
    description: Entity<InputState>,
    definition: Entity<TextareaState>,
    output: Entity<TextareaState>,
    assistant: Entity<AssistantPanel>,
    active: bool,
    version: i32,
    saving: bool,
    running: bool,
    checking: bool,
    check: Option<Check>,
    last_run: Option<RunOutcome>,
    _subscriptions: Vec<Subscription>,
}

impl WorkflowEditor {
    pub fn new(backend: Rc<dyn Backend>, id: i32, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Name"));
        let description = cx.new(|cx| InputState::new(window, cx).placeholder("What does it do?"));
        let definition = cx.new(|cx| TextareaState::new(window, cx).rows(12));
        let output = cx.new(|cx| TextareaState::new(window, cx).rows(8));
        // Any edit can change whether there is something to save.
        let watch = |cx: &mut Context<Self>, state: &Entity<InputState>, window: &mut Window| {
            cx.subscribe_in(state, window, |_, _, _: &InputEvent, _, cx| cx.notify())
        };
        let assistant = cx.new(|cx| AssistantPanel::new(backend.clone(), definition.clone(), window, cx));
        let subscriptions = vec![
            cx.subscribe_in(&assistant, window, |this, _, event: &AssistantEvent, window, cx| {
                let AssistantEvent::Proposed(definition) = event;
                this.definition.update(cx, |state, cx| {
                    state.set_value(format::pretty_json(definition), window, cx)
                });
                window.push_notification(
                    (NotificationType::Info, "The assistant changed the definition. Review it, then save."),
                    cx,
                );
            }),
            watch(cx, &name, window),
            watch(cx, &description, window),
            cx.subscribe_in(&definition, window, |this, _, _: &InputEvent, _, cx| {
                this.check = None;
                cx.notify();
            }),
        ];
        let mut this = Self {
            backend,
            id,
            saved: Remote::default(),
            name,
            description,
            definition,
            output,
            assistant,
            active: false,
            version: 1,
            saving: false,
            running: false,
            checking: false,
            check: None,
            last_run: None,
            _subscriptions: subscriptions,
        };
        this.load(window, cx);
        this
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
        self.definition.update(cx, |state, cx| {
            state.set_value(format::pretty_json(&workflow.definition_json), window, cx)
        });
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
            definition_json: self.definition.read(cx).value().to_string(),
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
            || draft.definition_json != format::pretty_json(&saved.definition_json)
    }

    fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let definition = self.definition.read(cx).value().to_string();
        let (version, id) = (self.version, self.id);
        let settings = cx.new(|cx| SettingsDialog::new(&definition, version, id, window, cx));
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
        let definition = self.definition.read(cx).value().to_string();
        match settings.read(cx).apply(&definition, cx) {
            Ok((definition, version)) => {
                self.definition.update(cx, |state, cx| state.set_value(definition, window, cx));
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

    fn check_definition(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.checking = true;
        cx.notify();
        let backend = self.backend.clone();
        let definition = self.definition.read(cx).value().to_string();
        cx.spawn_in(window, async move |this, cx| {
            let result = backend.validate_workflow(&definition).await;
            this.update(cx, |this, cx| {
                this.checking = false;
                this.check = Some(match result {
                    Ok(validation) if validation.valid => Check::Valid,
                    Ok(validation) => Check::Invalid(
                        validation.first_message().unwrap_or_else(|| "The definition is invalid.".into()).into(),
                    ),
                    Err(error) => Check::Invalid(error.message().to_owned().into()),
                });
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.running {
            return;
        }
        self.running = true;
        cx.notify();
        let (backend, id) = (self.backend.clone(), self.id);
        cx.spawn_in(window, async move |this, cx| {
            let result = backend.run_workflow(id, None).await;
            this.update_in(cx, |this, window, cx| {
                this.running = false;
                match result {
                    Ok(run) => {
                        let shown = run.output.as_ref().map(|output| {
                            serde_json::to_string_pretty(output).unwrap_or_else(|_| output.to_string())
                        });
                        this.output.update(cx, |state, cx| {
                            state.set_value(shown.unwrap_or_default(), window, cx)
                        });
                        this.last_run = Some(run);
                    }
                    Err(error) => {
                        window.push_notification((NotificationType::Error, error.message().to_owned()), cx);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn render_toolbar(&self, dirty: bool, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .gap_2()
            .child(
                Button::new("workflow-settings")
                    .outline()
                    .icon(IconName::Settings)
                    .label("Settings…")
                    .on_click(cx.listener(|this, _, window, cx| this.open_settings(window, cx))),
            )
            .child(
                Button::new("check-definition")
                    .outline()
                    .label("Check definition")
                    .loading(self.checking)
                    .on_click(cx.listener(|this, _, window, cx| this.check_definition(window, cx))),
            )
            .child(
                Button::new("run-workflow")
                    .outline()
                    .icon(IconName::Play)
                    .label("Run")
                    .loading(self.running)
                    .disabled(dirty || self.running)
                    .tooltip(if dirty { "Save your changes to run them" } else { "Run the saved workflow" })
                    .on_click(cx.listener(|this, _, window, cx| this.run(window, cx))),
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

    fn render_check(&self, cx: &Context<Self>) -> Option<impl IntoElement> {
        self.check.as_ref().map(|check| match check {
            Check::Valid => h_flex()
                .gap_2()
                .text_color(cx.theme().muted_foreground)
                .child(IconName::CircleCheck)
                .child("The definition is valid.")
                .into_any_element(),
            Check::Invalid(message) => Alert::error("definition-error", message.clone())
                .title("The definition has a problem")
                .into_any_element(),
        })
    }

    fn render_last_run(&self, cx: &Context<Self>) -> Option<impl IntoElement> {
        self.last_run.as_ref().map(|run| {
            let summary = format!(
                "{} in {}",
                if run.success { "Succeeded" } else { "Failed" },
                format::duration(run.duration_ms)
            );
            v_flex()
                .gap_2()
                .child(div().font_weight(gpui_kit::FontWeight::SEMIBOLD).child("Last run"))
                .child(
                    h_flex()
                        .gap_2()
                        .child(if run.success { IconName::CircleCheck } else { IconName::CircleX })
                        .child(summary),
                )
                .when_some(run.error.clone(), |column, error| column.child(Alert::error("run-error", error)))
                .when(run.output.is_some(), |column| {
                    column.child(
                        v_flex()
                            .gap_1()
                            .child(div().text_sm().text_color(cx.theme().muted_foreground).child("Output"))
                            .child(code(cx, Textarea::new(&self.output).readonly(true).aria_label("Run output"))),
                    )
                })
        })
    }
}

impl Render for WorkflowEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dirty = self.is_dirty(cx);
        let title = self.saved.value().map_or_else(|| "Workflow".to_owned(), |workflow| workflow.name.clone());
        let body = if self.saved.is_first_load() {
            v_flex().p_6().child(Spinner::new()).into_any_element()
        } else if let (Some(message), None) = (self.saved.error(), self.saved.value()) {
            v_flex()
                .p_6()
                .child(parts::load_error("editor-error", message.to_owned().into(), cx.listener(|this, _, window, cx| this.load(window, cx))))
                .into_any_element()
        } else {
            v_flex()
                .id("workflow-editor-body")
                .flex_1()
                .min_h_0()
                .overflow_y_scrollbar()
                .gap_4()
                .p_6()
                .child(
                    Form::new()
                        .child(Field::new().label("Name").child(Input::new(&self.name)))
                        .child(Field::new().label("Description").child(Input::new(&self.description)))
                        .child(
                            Field::new().label_indent(false).child(
                                Switch::new("workflow-active")
                                    .label("Run on its triggers and schedule")
                                    .checked(self.active)
                                    .on_change(cx.listener(|this, checked, _, cx| {
                                        this.active = *checked;
                                        cx.notify();
                                    })),
                            ),
                        )
                        .child(
                            Field::new()
                                .label("Definition")
                                .child(code(cx, Textarea::new(&self.definition).aria_label("Workflow definition"))),
                        ),
                )
                .children(self.render_check(cx))
                .children(self.render_last_run(cx))
                .child(self.assistant.clone())
                .into_any_element()
        };
        v_flex()
            .size_full()
            .child(parts::page_header(
                title,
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

/// JSON reads better in the theme's monospace font.
fn code(cx: &App, field: impl IntoElement) -> Div {
    div().font_family(cx.theme().mono_font_family.clone()).child(field)
}
