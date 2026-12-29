//! Workspace variables. A secret one is stored encrypted and its value never comes back.

use super::{encryption::EncryptionBar, labels::LabelInputs};
use crate::parts;
use ferrisflow_client::{Backend, Remote, Variable, secrets};
use gpui_kit::assets::IconName;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::Disableable as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Task, Window, div,
    component::{
        ActiveTheme as _, Sizable as _, WindowExt as _,
        button::{Button, ButtonVariant, ButtonVariants as _},
        empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyTitle},
        form::{Field, Form},
        h_flex,
        input::{Input, InputState},
        notification::NotificationType,
        skeleton::Skeleton,
        switch::Switch,
        table::{Table, TableBody, TableCell, TableHead, TableHeader, TableRow},
        v_flex,
    },
};
use std::rc::Rc;

pub struct Variables {
    backend: Rc<dyn Backend>,
    variables: Remote<Vec<Variable>>,
    key: Entity<EncryptionBar>,
    _load: Option<Task<()>>,
}

impl Variables {
    pub fn new(backend: Rc<dyn Backend>, _: &mut Window, cx: &mut Context<Self>) -> Self {
        let key = cx.new(|cx| EncryptionBar::new(backend.clone(), cx));
        let mut this = Self { backend, variables: Remote::default(), key, _load: None };
        this.reload(cx);
        this
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let revision = self.variables.begin();
        let backend = self.backend.clone();
        self._load = Some(cx.spawn(async move |this, cx| {
            let result = backend.variables().await;
            this.update(cx, |this, cx| {
                this.variables.finish(revision, result);
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn edit(&mut self, variable: Option<Variable>, window: &mut Window, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        let form = cx.new(|cx| VariableForm::new(backend, variable.clone(), window, cx));
        cx.subscribe_in(&form, window, |this, _, event: &FormEvent, window, cx| {
            window.close_sheet(cx);
            if matches!(event, FormEvent::Saved) {
                this.reload(cx);
            }
        })
        .detach();
        let title = if variable.is_some() { "Edit variable" } else { "New variable" };
        window.open_sheet(cx, move |sheet, _, cx| {
            sheet.title(title).child(form.clone()).footer(VariableForm::footer(&form, cx))
        });
    }

    fn confirm_delete(&mut self, variable: &Variable, window: &mut Window, cx: &mut Context<Self>) {
        let (id, name) = (variable.id, variable.name.clone());
        let view = cx.entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let view = view.clone();
            alert
                .title(format!("Delete “{name}”?"))
                .description("Workflows that read it will fail until it is defined again.")
                .confirm()
                .ok_text("Delete")
                .ok_variant(ButtonVariant::Danger)
                .show_cancel(true)
                .on_ok(move |_, window, cx| {
                    view.update(cx, |this, cx| this.delete(id, window, cx));
                    true
                })
        });
    }

    fn delete(&mut self, id: i32, window: &mut Window, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = backend.delete_variable(id).await;
            this.update_in(cx, |this, window, cx| {
                if let Err(error) = result {
                    window.push_notification((NotificationType::Error, error.message().to_owned()), cx);
                }
                this.reload(cx);
            })
            .ok();
        })
        .detach();
    }

    fn render_table(&self, variables: &[Variable], cx: &mut Context<Self>) -> impl IntoElement {
        Table::new()
            .child(
                TableHeader::new().child(
                    TableRow::new()
                        .child(TableHead::new().w_56().child("Name"))
                        .child(TableHead::new().child("Value"))
                        .child(TableHead::new().w_32().child("Type"))
                        .child(TableHead::new().w_48().child("")),
                ),
            )
            .child(TableBody::new().children(variables.iter().map(|variable| {
                let id = variable.id as usize;
                let for_edit = variable.clone();
                let for_delete = variable.clone();
                let value = secrets::variable_value(variable);
                let muted = variable.secret;
                TableRow::new()
                    .id(("variable", id))
                    .child(
                        TableCell::new()
                            .w_56()
                            .child(div().child(variable.name.clone()).test_text(variable.name.clone()))
                            .when_some(secrets::labels_line(&variable.labels), |cell, line| {
                                cell.child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(line.clone())
                                        .test_text(line),
                                )
                            }),
                    )
                    .child(
                        TableCell::new()
                            .when(muted, |cell| cell.text_color(cx.theme().muted_foreground))
                            .child(div().child(value.clone()).test_text(value)),
                    )
                    .child(TableCell::new().w_32().child({
                        let kind = if variable.secret { "Secret" } else { "Plain" };
                        div().child(kind).test_text(kind)
                    }))
                    .child(
                        TableCell::new().w_48().child(
                            h_flex()
                                .gap_2()
                                .justify_end()
                                .child(
                                    Button::new(("edit-variable", id))
                                        .small()
                                        .label("Edit…")
                                        .tooltip(format!("Edit {}", variable.name))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.edit(Some(for_edit.clone()), window, cx)
                                        })),
                                )
                                .child(
                                    Button::new(("delete-variable", id))
                                        .small()
                                        .ghost()
                                        .icon(IconName::Trash)
                                        .tooltip(format!("Delete {}", variable.name))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.confirm_delete(&for_delete, window, cx)
                                        })),
                                ),
                        ),
                    )
            })))
    }
}

impl Render for Variables {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let hint = secrets::how_to_use("name");
        let body = if self.variables.is_first_load() {
            v_flex().gap_2().children((0..3usize).map(|_| Skeleton::new().h_8().w_full())).into_any_element()
        } else if let (Some(message), None) = (self.variables.error(), self.variables.value()) {
            parts::load_error("variables-error", message.to_owned().into(), cx.listener(|this, _, _, cx| this.reload(cx)))
                .into_any_element()
        } else if let Some(variables) = self.variables.value() {
            if variables.is_empty() {
                Empty::new()
                    .header(
                        EmptyHeader::new()
                            .title(EmptyTitle::new().child(
                                div().child("No variables defined").test_text("No variables defined"),
                            ))
                            .description(EmptyDescription::new().child(
                                "Keep values your workflows share, and mark the sensitive ones as secret so they are stored encrypted.",
                            )),
                    )
                    .content(
                        EmptyContent::new().child(
                            Button::new("add-first-variable")
                                .label("Add variable…")
                                .on_click(cx.listener(|this, _, window, cx| this.edit(None, window, cx))),
                        ),
                    )
                    .into_any_element()
            } else {
                v_flex()
                    .gap_3()
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!("In a workflow: {hint}")),
                    )
                    .child(self.render_table(variables, cx))
                    .into_any_element()
            }
        } else {
            div().into_any_element()
        };
        v_flex()
            .size_full()
            .child(parts::page_header(
                "Variables",
                Button::new("add-variable")
                    .icon(IconName::Plus)
                    .label("Add variable…")
                    .on_click(cx.listener(|this, _, window, cx| this.edit(None, window, cx))),
                cx,
            ))
            .child(self.key.clone())
            .child(v_flex().flex_1().min_h_0().p_6().child(body))
    }
}

enum FormEvent {
    Saved,
    Cancelled,
}

struct VariableForm {
    backend: Rc<dyn Backend>,
    existing: Option<Variable>,
    name: Entity<InputState>,
    value: Entity<InputState>,
    description: Entity<InputState>,
    labels: LabelInputs,
    secret: bool,
    saving: bool,
    error: Option<SharedString>,
}

impl EventEmitter<FormEvent> for VariableForm {}

impl VariableForm {
    fn new(backend: Rc<dyn Backend>, existing: Option<Variable>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let text = |value: &str, placeholder: &'static str, window: &mut Window, cx: &mut Context<Self>| {
            let value = value.to_owned();
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder).default_value(value))
        };
        let secret = existing.as_ref().is_some_and(|variable| variable.secret);
        let name = text(existing.as_ref().map_or("", |v| v.name.as_str()), "name_for_workflows", window, cx);
        let description = text(
            existing.as_ref().and_then(|v| v.description.as_deref()).unwrap_or_default(),
            "What it is for (optional)",
            window,
            cx,
        );
        let value = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(if secret { "Leave empty to keep the saved value" } else { "Value" })
                .default_value(existing.as_ref().filter(|v| !v.secret).and_then(|v| v.value.clone()).unwrap_or_default())
                .masked(secret)
        });
        let labels = LabelInputs::new(existing.as_ref().map(|v| &v.labels), window, cx);
        Self { backend, existing, name, value, description, labels, secret, saving: false, error: None }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let mut draft = secrets::variable_draft(
            self.name.read(cx).value().as_ref(),
            self.value.read(cx).value().as_ref(),
            self.secret,
            self.description.read(cx).value().as_ref(),
        );
        draft.labels = self.labels.read(cx);
        self.saving = true;
        self.error = None;
        cx.notify();
        let backend = self.backend.clone();
        let id = self.existing.as_ref().map(|variable| variable.id);
        cx.spawn_in(window, async move |this, cx| {
            let result = match id {
                Some(id) => backend.update_variable(id, &draft).await,
                None => backend.create_variable(&draft).await,
            };
            this.update(cx, |this, cx| {
                this.saving = false;
                match result {
                    Ok(_) => cx.emit(FormEvent::Saved),
                    Err(error) => this.error = Some(error.message().to_owned().into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

impl VariableForm {
    /// The error and the buttons, which stay in view however long the form is.
    fn footer(form: &Entity<Self>, cx: &App) -> impl IntoElement + use<> {
        let this = form.read(cx);
        let (saving, error) = (this.saving, this.error.clone());
        let (save, cancel) = (form.clone(), form.clone());
        v_flex()
            .w_full()
            .gap_2()
            .when_some(error, |column, message| {
                column.child(div().text_sm().text_color(cx.theme().danger).child(message.clone()).test_text(message))
            })
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("save-variable")
                            .primary()
                            .label("Save")
                            .loading(saving)
                            .disabled(saving)
                            .on_click(move |_, window, cx| save.update(cx, |this, cx| this.save(window, cx))),
                    )
                    .child(
                        Button::new("cancel-variable")
                            .label("Cancel")
                            .on_click(move |_, _, cx| cancel.update(cx, |_, cx| cx.emit(FormEvent::Cancelled))),
                    ),
            )
    }
}

impl Render for VariableForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .gap_4()
            .child(
                self.labels
                    .add_to(Form::new()
                    .child(Field::new().label("Name").child(Input::new(&self.name).aria_label("Name")))
                    .child(Field::new().label("Value").child(Input::new(&self.value).mask_toggle().aria_label("Value")))
                    .child(
                        Field::new().label_indent(false).child(
                            Switch::new("variable-secret")
                                .label("Secret: store encrypted and never show the value")
                                .checked(self.secret)
                                .on_change(cx.listener(|this, checked, window, cx| {
                                    this.secret = *checked;
                                    this.value.update(cx, |state, cx| state.set_masked(*checked, window, cx));
                                    cx.notify();
                                })),
                        ),
                    )
                    .child(Field::new().label("Description").child(Input::new(&self.description).aria_label("Description"))),
                        "One of this variable's tags, MIME types or schemas. Read it as $secrets.default_<name>.",
                    ),
            )
    }
}
