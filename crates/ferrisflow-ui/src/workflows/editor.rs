//! Editing one workflow: its details, its definition, and running it.

mod canvas;
mod logs;
mod node_form;
mod triggers;

use super::assistant::{AssistantEvent, AssistantPanel};
use super::settings_dialog::SettingsDialog;
use crate::nav::{Navigate, Route};
use crate::parts;
use ferrisflow_client::{Remote, format};
use ferrisflow_client::{Backend, RunOutcome, Workflow, WorkflowDraft};
use gpui_kit::assets::IconName;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::component::Disableable as _;
use gpui_kit::{Focusable as _, InteractiveElement as _};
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
        input::{Escape, Input, InputEvent, InputState, Textarea, TextareaState},
        menu::{DropdownMenu as _, PopupMenuItem},
        notification::NotificationType,
        scroll::ScrollableElement as _,
        spinner::Spinner,
        switch::Switch,
        v_flex,
    },
};
use std::{collections::HashMap, rc::Rc};

impl EventEmitter<Navigate> for WorkflowEditor {}

/// Result of the last "Check definition".
enum Check {
    Valid,
    Invalid(SharedString),
}

/// How the definition is shown: as a node canvas, or as the JSON itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EditorView {
    Canvas,
    Json,
}

pub struct WorkflowEditor {
    backend: Rc<dyn Backend>,
    id: i32,
    /// The workflow as last loaded or saved; edits are measured against it.
    saved: Remote<Workflow>,
    name: Entity<InputState>,
    rename_name: Entity<InputState>,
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
    /// What the last failed check said about each step, by step name, for the canvas.
    node_issues: HashMap<String, String>,
    last_run: Option<RunOutcome>,
    /// The logs drawer under the editor, which opens after a run, and its height in pixels.
    logs_open: bool,
    logs_height: f32,
    _subscriptions: Vec<Subscription>,
    /// The name is being edited in the title.
    renaming: bool,
    view: EditorView,
    /// The node a link is being drawn from, until its target is picked.
    connecting_from: Option<String>,
    /// The link a node is being inserted into, until a kind is picked.
    inserting: Option<(String, String)>,
    /// The node being dragged and where it would land, in canvas pixels.
    moving: Option<(String, (f64, f64))>,
    /// The step of the last run whose input and output are shown.
    selected_step: Option<usize>,
    _listen_task: Option<gpui_kit::Task<()>>,
    _tables_task: Option<gpui_kit::Task<()>>,
    /// The text typed into the canvas node search.
    node_search: Entity<InputState>,
    /// The canvas zoom, in percent.
    zoom: i32,
    /// Where the canvas was last painted, in window pixels; None while it is not shown.
    board_bounds: Rc<std::cell::Cell<Option<gpui_kit::Bounds<gpui_kit::Pixels>>>>,
}

impl WorkflowEditor {
    pub fn new(backend: Rc<dyn Backend>, id: i32, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Name"));
        let rename_name = cx.new(|cx| InputState::new(window, cx).placeholder("Name"));
        let description = cx.new(|cx| InputState::new(window, cx).placeholder("What does it do?"));
        let definition = cx.new(|cx| TextareaState::new(window, cx).rows(12));
        let output = cx.new(|cx| TextareaState::new(window, cx).rows(8));
        // Any edit can change whether there is something to save.
        let watch = |cx: &mut Context<Self>, state: &Entity<InputState>, window: &mut Window| {
            cx.subscribe_in(state, window, |_, _, _: &InputEvent, _, cx| cx.notify())
        };
        let assistant = cx.new(|cx| AssistantPanel::new(backend.clone(), definition.clone(), window, cx));
        let node_search = cx.new(|cx| InputState::new(window, cx).placeholder("Search nodes"));
        let subscriptions = vec![
            watch(cx, &node_search, window),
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
            cx.subscribe_in(&rename_name, window, |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    this.finish_rename(window, cx);
                }
            }),
            watch(cx, &description, window),
            cx.subscribe_in(&definition, window, |this, _, _: &InputEvent, _, cx| {
                this.check = None;
                this.node_issues.clear();
                cx.notify();
            }),
        ];
        let mut this = Self {
            backend,
            id,
            saved: Remote::default(),
            name,
            rename_name,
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
            node_issues: HashMap::new(),
            last_run: None,
            logs_open: false,
            logs_height: LOGS_DEFAULT_HEIGHT,
            _subscriptions: subscriptions,
            renaming: false,
            view: EditorView::Canvas,
            connecting_from: None,
            inserting: None,
            moving: None,
            selected_step: None,
            _listen_task: None,
            _tables_task: None,
            node_search,
            zoom: 100,
            board_bounds: Rc::new(std::cell::Cell::new(None)),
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
        let definition_for_issues = definition.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = backend.validate_workflow(&definition).await;
            this.update(cx, |this, cx| {
                this.checking = false;
                this.node_issues.clear();
                this.check = Some(match result {
                    Ok(validation) if validation.valid => Check::Valid,
                    Ok(validation) => {
                        let message = validation.first_message().unwrap_or_else(|| "The definition is invalid.".into());
                        if let Ok(doc) = ferrisflow_client::ows_canvas::parse(&definition_for_issues) {
                            this.node_issues = ferrisflow_client::ows_canvas::issues_by_node(&message, &doc).into_iter().collect();
                        }
                        Check::Invalid(message.into())
                    }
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
                        this.selected_step = None;
                        this.last_run = Some(run);
                        this.logs_open = true;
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

    /// The toolbar: the rarer actions sit in one overflow menu, and Run says why it is off.
    fn render_toolbar(&self, dirty: bool, cx: &mut Context<Self>) -> impl IntoElement {
        // Run is off while there are unsaved changes, while it runs, and while the last check failed.
        let invalid = match &self.check {
            Some(Check::Invalid(message)) => Some(format!("Fix the definition first: {message}")),
            _ => None,
        };
        let run_reason = if dirty {
            Some("Save your changes to run them".to_owned())
        } else if let Some(reason) = &invalid {
            Some(reason.clone())
        } else {
            None
        };
        let view = cx.entity();
        h_flex()
            .gap_2()
            .child(
                Button::new("more-actions")
                    .outline()
                    .icon(IconName::Ellipsis)
                    .label("More")
                    .dropdown_menu(move |menu, window, _| {
                        let view = view.clone();
                        menu.item(PopupMenuItem::new("Check definition").on_click(window.listener_for(
                            &view,
                            |this, _, window, cx| this.check_definition(window, cx),
                        )))
                        .item(PopupMenuItem::new("Settings…").on_click(window.listener_for(
                            &view,
                            |this, _, window, cx| this.open_settings(window, cx),
                        )))
                    }),
            )
            .child(
                Button::new("run-workflow")
                    .outline()
                    .icon(IconName::Play)
                    .label("Run")
                    .loading(self.running)
                    .disabled(run_reason.is_some() || self.running)
                    .tooltip(run_reason.clone().unwrap_or_else(|| "Run the saved workflow".to_owned()))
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
                .test_text("The definition is valid.")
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
                .child(self.render_steps(run, cx))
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

/// The logs drawer's height when it opens, and the limits it is resized within, in pixels.
const LOGS_DEFAULT_HEIGHT: f32 = 300.0;
const LOGS_MIN_HEIGHT: f32 = 150.0;
const LOGS_MAX_HEIGHT: f32 = 700.0;
const LOGS_STEP: f32 = 40.0;

/// The drawer's height after a change of `change` pixels, kept within its limits.
fn resized_logs(height: f32, change: f32) -> f32 {
    (height + change).clamp(LOGS_MIN_HEIGHT, LOGS_MAX_HEIGHT)
}

impl WorkflowEditor {
    /// The logs drawer under the editor: a toggle, and when open the last run's steps and output,
    /// with its height adjusted by the Taller and Shorter buttons.
    fn render_logs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let toggle = Button::new("toggle-logs")
            .ghost()
            .label("Logs")
            .icon(if self.logs_open { IconName::ChevronDown } else { IconName::ChevronUp })
            .on_click(cx.listener(|this, _, _, cx| {
                this.logs_open = !this.logs_open;
                cx.notify();
            }));
        let mut column = v_flex().border_t_1().border_color(cx.theme().border).child(h_flex().p_2().child(toggle));
        if self.logs_open {
            let resize = h_flex()
                .gap_2()
                .child(
                    Button::new("logs-taller")
                        .outline()
                        .label("Taller")
                        .disabled(self.logs_height >= LOGS_MAX_HEIGHT)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.logs_height = resized_logs(this.logs_height, LOGS_STEP);
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("logs-shorter")
                        .outline()
                        .label("Shorter")
                        .disabled(self.logs_height <= LOGS_MIN_HEIGHT)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.logs_height = resized_logs(this.logs_height, -LOGS_STEP);
                            cx.notify();
                        })),
                );
            column = column.child(
                v_flex()
                    .id("workflow-logs")
                    .h(gpui_kit::px(self.logs_height))
                    .px_6()
                    .pb_4()
                    .gap_3()
                    .child(resize)
                    .child(
                        v_flex()
                            .id("workflow-logs-content")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scrollbar()
                            .gap_3()
                            .children(self.render_last_run(cx))
                            .when(self.last_run.is_none(), |content| {
                                content.child(
                                    div()
                                        .text_sm()
                                        .text_color(cx.theme().muted_foreground)
                                        .child("Run the workflow to see its logs here."),
                                )
                            }),
                    ),
            );
        }
        column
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

impl Render for WorkflowEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let narrow = crate::nav::Layout::for_width(f32::from(window.viewport_size().width)) == crate::nav::Layout::Tabs;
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
                .id("workflow-editor-body")
                .flex_1()
                .min_h_0()
                .overflow_y_scrollbar()
                .gap_4()
                .p_6()
                // The result of the check sits above the form, where it is seen first.
                .children(self.render_check(cx))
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
                        .child(self.render_definition(narrow, cx)),
                )
                .child(self.assistant.clone())
                .into_any_element()
        };
        v_flex()
            .size_full()
            // First, so its capture listener runs before the body scrolls and swallows Ctrl+wheel.
            .child(self.zoom_gesture_layer(cx))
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
            .when(self.saved.value().is_some(), |column| column.child(self.render_logs(cx)))
    }
}

/// JSON reads better in the theme's monospace font.
fn code(cx: &App, field: impl IntoElement) -> Div {
    div().font_family(cx.theme().mono_font_family.clone()).child(field)
}

#[cfg(test)]
mod logs_tests {
    use super::*;

    #[test]
    fn the_logs_drawer_resizes_within_its_limits() {
        assert_eq!(resized_logs(300.0, LOGS_STEP), 340.0);
        assert_eq!(resized_logs(300.0, -LOGS_STEP), 260.0);
        assert_eq!(resized_logs(LOGS_MAX_HEIGHT, LOGS_STEP), LOGS_MAX_HEIGHT);
        assert_eq!(resized_logs(LOGS_MIN_HEIGHT, -LOGS_STEP), LOGS_MIN_HEIGHT);
    }
}
