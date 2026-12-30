//! Workspace variables. A secret one is stored encrypted and its value never comes back.

use super::{encryption::EncryptionBar, labels::LabelInputs};
use crate::{parts, records};
use ferrisflow_client::{Backend, Remote, Variable, secrets};
use gpui_kit::assets::IconName;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::Disableable as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Task, WeakEntity, Window, div,
    component::{
        ActiveTheme as _, WindowExt as _,
        button::{Button, ButtonVariants as _},
        form::{Field, Form},
        h_flex,
        input::{Input, InputState},
        switch::Switch,
        v_flex,
    },
};
use gpui_kit_json::render::table::{RecordColumn, RecordTableSpec, RecordTableState, RowAction};
use gpui_kit_json::table::Wording;
use std::rc::Rc;

pub struct Variables {
    backend: Rc<dyn Backend>,
    variables: Remote<Vec<Variable>>,
    table: Entity<RecordTableState<Variable>>,
    key: Entity<EncryptionBar>,
    _load: Option<Task<()>>,
}

impl Variables {
    pub fn new(backend: Rc<dyn Backend>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let key = cx.new(|cx| EncryptionBar::new(backend.clone(), cx));
        let spec = table_spec(&backend, cx.weak_entity());
        let table = cx.new(|cx| RecordTableState::new(spec, window, cx));
        let mut this = Self { backend, variables: Remote::default(), table, key, _load: None };
        this.reload(cx);
        this
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let revision = self.variables.begin();
        let backend = self.backend.clone();
        self._load = Some(cx.spawn(async move |this, cx| {
            let result = backend.variables().await;
            this.update(cx, |this, cx| {
                if this.variables.finish(revision, result)
                    && let Some(variables) = this.variables.value().cloned()
                {
                    this.table.update(cx, |table, cx| table.set_rows(variables, cx));
                }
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

}

fn table_spec(backend: &Rc<dyn Backend>, view: WeakEntity<Variables>) -> RecordTableSpec<Variable> {
    let delete = records::delete(
        Wording::delete("variable", "variables"),
        "Workflows that read a deleted variable will fail until it is defined again.",
        backend,
        view.clone(),
        |backend, variable: Rc<Variable>| async move { backend.delete_variable(variable.id).await },
        |this, _, cx| this.reload(cx),
    );
    let kind = |variable: &Variable| if variable.secret { "Secret" } else { "Plain" };
    let columns = vec![
        RecordColumn::new("name", "Name", |variable: &Variable| variable.name.clone()).width(14.).cell(|variable, _, cx| {
            records::two_lines(records::line(variable.name.clone()), secrets::labels_line(&variable.labels), cx)
        }),
        RecordColumn::new("value", "Value", secrets::variable_value).grow().width(16.).cell(|variable, _, cx| {
            let value = records::line(secrets::variable_value(variable));
            if variable.secret { value.text_color(cx.theme().muted_foreground) } else { value }.into_any_element()
        }),
        RecordColumn::new("type", "Type", kind).width(7.),
        RecordColumn::new("description", "Description", |variable: &Variable| variable.description.clone().unwrap_or_default())
            .width(16.)
            .hidden(),
    ];
    RecordTableSpec::new("Variables", |variable: &Variable| variable.id.to_string(), |variable| variable.name.clone(), columns)
        .searchable("Search variables")
        .row_height(3.)
        .layout(records::layout(backend, "variables"))
        .row_action(
            RowAction::new("edit", "Edit…", move |variable: &Rc<Variable>, window, cx| {
                let variable = (**variable).clone();
                view.update(cx, |this, cx| this.edit(Some(variable), window, cx)).ok();
            })
            .icon(IconName::Pencil)
            .primary(),
        )
        .row_action(RowAction::from_bulk(delete.clone()))
        .bulk_action(delete)
}

impl Render for Variables {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let hint = format!("In a workflow: {}", secrets::how_to_use("name"));
        let some = self.variables.value().is_some_and(|variables| !variables.is_empty());
        let add = Button::new("add-first-variable")
            .label("Add variable…")
            .on_click(cx.listener(|this, _, window, cx| this.edit(None, window, cx)));
        let table = records::table(&self.table, &self.variables, "variables-error", cx.listener(|this, _, _, cx| this.reload(cx)))
            .empty(records::nothing_yet(
                "No variables defined",
                "Keep values your workflows share, and mark the sensitive ones as secret so they are stored encrypted.",
                Some(add),
            ));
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
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .gap_3()
                    .p_6()
                    .when(some, |page| page.child(div().text_sm().text_color(cx.theme().muted_foreground).child(hint)))
                    .child(table),
            )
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
