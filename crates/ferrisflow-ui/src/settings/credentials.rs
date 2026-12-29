//! Typed credentials: API keys, bearer tokens, basic auth, OAuth 2, SMTP and database
//! connections. Secret fields are stored encrypted and never come back to the screen.

use crate::parts::{self, Choice, ChoiceState};
use super::{encryption::EncryptionBar, labels::LabelInputs};
use ferrisflow_client::{
    Backend, Credential, CredentialField, CredentialFieldType, CredentialKind, ListQuery, Remote,
    secrets::{self, ScopeTargets},
};
use gpui_kit::assets::IconName;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::Disableable as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Subscription, Task, Window, div,
    component::{
        ActiveTheme as _, IndexPath, Sizable as _, WindowExt as _,
        button::{Button, ButtonVariant, ButtonVariants as _},
        empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyTitle},
        form::{Field, Form},
        h_flex,
        input::{Input, InputState},
        notification::NotificationType,
        select::{Select, SelectEvent, SelectState},
        skeleton::Skeleton,
        table::{Table, TableBody, TableCell, TableHead, TableHeader, TableRow},
        v_flex,
    },
};
use std::{collections::BTreeMap, rc::Rc};

/// What the screen shows: the kinds a credential can have, and the credentials stored.
struct Loaded {
    kinds: Vec<CredentialKind>,
    credentials: Vec<Credential>,
    /// The plugins, groups and workflows a credential can be limited to.
    targets: ScopeTargets,
}

/// The words of the two tabs this screen serves: connections, and every other credential.
struct Words {
    title: &'static str,
    add: &'static str,
    empty: &'static str,
    about: &'static str,
    new: &'static str,
    edit: &'static str,
}

const CREDENTIALS: Words = Words {
    title: "Credentials",
    add: "Add credential…",
    empty: "No credentials configured yet",
    about: "Save what your workflows sign in with: API keys, tokens and passwords. They are stored encrypted.",
    new: "New credential",
    edit: "Edit credential",
};

const CONNECTIONS: Words = Words {
    title: "Connections",
    add: "Add connection…",
    empty: "No connections configured yet",
    about: "Save the databases, mail servers, Redis, Kafka and MongoDB your workflows connect to. Passwords are stored encrypted.",
    new: "New connection",
    edit: "Edit connection",
};

pub struct Credentials {
    backend: Rc<dyn Backend>,
    /// Whether this is the Connections tab.
    connections: bool,
    loaded: Remote<Loaded>,
    key: Entity<EncryptionBar>,
    _load: Option<Task<()>>,
}

impl Credentials {
    pub fn new(backend: Rc<dyn Backend>, connections: bool, _: &mut Window, cx: &mut Context<Self>) -> Self {
        let key = cx.new(|cx| EncryptionBar::new(backend.clone(), cx));
        let mut this = Self { backend, connections, loaded: Remote::default(), key, _load: None };
        this.reload(cx);
        this
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let revision = self.loaded.begin();
        let connections = self.connections;
        let backend = self.backend.clone();
        self._load = Some(cx.spawn(async move |this, cx| {
            let result = async {
                // The lists a scope can point at are a convenience: without them the screen still works.
                let plugins = backend.plugins().await.unwrap_or_default();
                let workflows = backend
                    .list_workflows(&ListQuery { page_size: 500, ..ListQuery::default() })
                    .await
                    .map(|page| page.items)
                    .unwrap_or_default();
                let mut kinds = backend.credential_kinds().await?;
                let mut credentials = backend.credentials().await?;
                // A credential of an unknown kind stays among the credentials, so it can be removed.
                credentials.retain(|credential| {
                    kinds.iter().any(|kind| kind.id == credential.kind && kind.connection) == connections
                });
                kinds.retain(|kind| kind.connection == connections);
                // A new connection is most often a database, so the form starts there.
                kinds.sort_by_key(|kind| kind.id != "database");
                Ok(Loaded {
                    kinds,
                    credentials,
                    targets: ScopeTargets::of(&plugins, &workflows),
                })
            }
            .await;
            this.update(cx, |this, cx| {
                this.loaded.finish(revision, result);
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn words(&self) -> &'static Words {
        if self.connections { &CONNECTIONS } else { &CREDENTIALS }
    }

    fn edit(&mut self, credential: Option<Credential>, window: &mut Window, cx: &mut Context<Self>) {
        let Some((kinds, targets)) =
            self.loaded.value().map(|loaded| (loaded.kinds.clone(), loaded.targets.clone()))
        else {
            return;
        };
        let backend = self.backend.clone();
        let form = cx.new(|cx| CredentialForm::new(backend, kinds, targets, credential.clone(), window, cx));
        cx.subscribe_in(&form, window, |this, _, event: &FormEvent, window, cx| {
            window.close_sheet(cx);
            if matches!(event, FormEvent::Saved) {
                this.reload(cx);
            }
        })
        .detach();
        let title = if credential.is_some() { self.words().edit } else { self.words().new };
        window.open_sheet(cx, move |sheet, _, cx| {
            sheet.title(title).child(form.clone()).footer(CredentialForm::footer(&form, cx))
        });
    }

    fn confirm_delete(&mut self, credential: &Credential, window: &mut Window, cx: &mut Context<Self>) {
        let (id, name) = (credential.id, credential.name.clone());
        let view = cx.entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let view = view.clone();
            alert
                .title(format!("Delete “{name}”?"))
                .description("Its saved secrets are removed with it. Workflows that read it will fail.")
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
            let result = backend.delete_credential(id).await;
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

    fn renew(&mut self, id: i32, window: &mut Window, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = backend.refresh_credential(id).await;
            this.update_in(cx, |this, window, cx| {
                match result {
                    Ok(_) => window.push_notification((NotificationType::Success, "The token was renewed."), cx),
                    Err(error) => {
                        window.push_notification((NotificationType::Error, error.message().to_owned()), cx)
                    }
                }
                this.reload(cx);
            })
            .ok();
        })
        .detach();
    }

    fn render_table(&self, loaded: &Loaded, cx: &mut Context<Self>) -> impl IntoElement {
        Table::new()
            .child(
                TableHeader::new().child(
                    TableRow::new()
                        .child(TableHead::new().w_56().child("Name"))
                        .child(TableHead::new().w_40().child("Kind"))
                        .child(TableHead::new().w_48().child("Used by"))
                        .child(TableHead::new().child("Details"))
                        .child(TableHead::new().w_56().child("")),
                ),
            )
            .child(TableBody::new().children(loaded.credentials.iter().map(|credential| {
                let id = credential.id as usize;
                let kind = loaded.kinds.iter().find(|kind| kind.id == credential.kind);
                let label = secrets::kind_label(&loaded.kinds, &credential.kind).to_owned();
                let summary = secrets::summary(credential, kind);
                let for_edit = credential.clone();
                let for_delete = credential.clone();
                let renewable = credential.kind == "oauth2";
                let (renew_id, name) = (credential.id, credential.name.clone());
                TableRow::new()
                    .id(("credential", id))
                    .child(
                        TableCell::new()
                            .w_56()
                            .child(div().child(credential.name.clone()).test_text(credential.name.clone())),
                    )
                    .child(TableCell::new().w_40().child(div().child(label.clone()).test_text(label)))
                    .child(TableCell::new().w_48().text_color(cx.theme().muted_foreground).child({
                        let used_by = secrets::scope_label(&credential.scope, credential.scope_target.as_deref());
                        div().child(used_by.clone()).test_text(used_by)
                    }))
                    .child(
                        TableCell::new()
                            .text_color(cx.theme().muted_foreground)
                            .child(div().child(summary.clone()).test_text(summary))
                            .when_some(secrets::labels_line(&credential.labels), |cell, line| {
                                cell.child(div().text_xs().child(line.clone()).test_text(line))
                            }),
                    )
                    .child(
                        TableCell::new().w_56().child(
                            h_flex()
                                .gap_2()
                                .justify_end()
                                .when(renewable, |row| {
                                    row.child(
                                        Button::new(("renew-credential", id))
                                            .small()
                                            .ghost()
                                            .icon(IconName::RefreshCw)
                                            .tooltip(format!("Renew the token of {name}"))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.renew(renew_id, window, cx)
                                            })),
                                    )
                                })
                                .child(
                                    Button::new(("edit-credential", id))
                                        .small()
                                        .label("Edit…")
                                        .tooltip(format!("Edit {}", credential.name))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.edit(Some(for_edit.clone()), window, cx)
                                        })),
                                )
                                .child(
                                    Button::new(("delete-credential", id))
                                        .small()
                                        .ghost()
                                        .icon(IconName::Trash)
                                        .tooltip(format!("Delete {}", credential.name))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.confirm_delete(&for_delete, window, cx)
                                        })),
                                ),
                        ),
                    )
            })))
    }
}

impl Render for Credentials {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ready = self.loaded.value().is_some();
        let body = if self.loaded.is_first_load() {
            v_flex().gap_2().children((0..3usize).map(|_| Skeleton::new().h_8().w_full())).into_any_element()
        } else if let (Some(message), None) = (self.loaded.error(), self.loaded.value()) {
            parts::load_error("credentials-error", message.to_owned().into(), cx.listener(|this, _, _, cx| this.reload(cx)))
                .into_any_element()
        } else if let Some(loaded) = self.loaded.value() {
            let words = self.words();
            if loaded.credentials.is_empty() {
                Empty::new()
                    .header(
                        EmptyHeader::new()
                            .title(EmptyTitle::new().child(
                                div().child(words.empty).test_text(words.empty),
                            ))
                            .description(EmptyDescription::new().child(words.about)),
                    )
                    .content(
                        EmptyContent::new().child(
                            Button::new("add-first-credential")
                                .label(words.add)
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
                            .child(if self.connections {
                                "In a workflow node: \"connection\": \"name\", \"default\", or {\"tag\": \"audit\"}. Left out, the node takes the default for its engine.".to_owned()
                            } else {
                                format!("In a workflow: {}", secrets::how_to_use("name"))
                            }),
                    )
                    .child(self.render_table(loaded, cx))
                    .into_any_element()
            }
        } else {
            div().into_any_element()
        };
        v_flex()
            .size_full()
            .child(parts::page_header(
                self.words().title,
                Button::new("add-credential")
                    .icon(IconName::Plus)
                    .label(self.words().add)
                    .disabled(!ready)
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

/// How one field is entered.
enum Control {
    Text(Entity<InputState>),
    Choice(ChoiceState),
}

struct FieldInput {
    spec: CredentialField,
    control: Control,
}

struct CredentialForm {
    backend: Rc<dyn Backend>,
    kinds: Vec<CredentialKind>,
    existing: Option<Credential>,
    name: Entity<InputState>,
    description: Entity<InputState>,
    labels: LabelInputs,
    kind: Entity<SelectState<Vec<Choice>>>,
    targets: ScopeTargets,
    scope: ChoiceState,
    /// What the scope points at. Rebuilt whenever the scope changes.
    target: ChoiceState,
    /// The scope whose targets are listed.
    scope_now: String,
    /// The kind whose fields are shown.
    current: String,
    fields: Vec<FieldInput>,
    saving: bool,
    error: Option<SharedString>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<FormEvent> for CredentialForm {}

impl CredentialForm {
    fn new(
        backend: Rc<dyn Backend>, kinds: Vec<CredentialKind>, targets: ScopeTargets, existing: Option<Credential>,
        window: &mut Window, cx: &mut Context<Self>,
    ) -> Self {
        let scope_now = existing.as_ref().map_or("workspace", |c| c.scope.as_str()).to_owned();
        let saved_target = existing.as_ref().and_then(|c| c.scope_target.clone());
        let scope = parts::choice_state(&secrets::SCOPES, &scope_now, window, cx);
        let target = Self::target_state(&targets, &scope_now, saved_target.as_deref(), window, cx);
        let rescope = cx.subscribe_in(&scope, window, |this, _, event: &SelectEvent<Vec<Choice>>, window, cx| {
            if let SelectEvent::Confirm(Some(id)) = event
                && this.scope_now != id.as_ref()
            {
                this.scope_now = id.to_string();
                this.target = Self::target_state(&this.targets, &this.scope_now, None, window, cx);
                cx.notify();
            }
        });
        let current = existing
            .as_ref()
            .map(|credential| credential.kind.clone())
            .or_else(|| kinds.first().map(|kind| kind.id.clone()))
            .unwrap_or_default();
        let text = |value: &str, placeholder: &'static str, window: &mut Window, cx: &mut Context<Self>| {
            let value = value.to_owned();
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder).default_value(value))
        };
        let name = text(existing.as_ref().map_or("", |c| c.name.as_str()), "name_for_workflows", window, cx);
        let description = text(
            existing.as_ref().and_then(|c| c.description.as_deref()).unwrap_or_default(),
            "What it is for (optional)",
            window,
            cx,
        );
        let choices = kinds.iter().map(|kind| Choice::new(kind.id.clone(), kind.label.clone())).collect::<Vec<_>>();
        let selected = kinds.iter().position(|kind| kind.id == current).unwrap_or(0);
        let kind = cx.new(|cx| {
            SelectState::new(choices, Some(IndexPath::default().row(selected)), window, cx)
        });
        let labels = LabelInputs::new(existing.as_ref().map(|c| &c.labels), window, cx);
        // Choosing another kind swaps the fields. An existing credential keeps its kind.
        let switch = cx.subscribe_in(&kind, window, |this, _, event: &SelectEvent<Vec<Choice>>, window, cx| {
            if let SelectEvent::Confirm(Some(id)) = event
                && this.existing.is_none()
                && this.current != id.as_ref()
            {
                this.current = id.to_string();
                this.fields = this.build_fields(window, cx);
                cx.notify();
            }
        });
        let mut this = Self {
            backend,
            kinds,
            existing,
            name,
            description,
            labels,
            kind,
            targets,
            scope,
            target,
            scope_now,
            current,
            fields: Vec::new(),
            saving: false,
            error: None,
            _subscriptions: vec![switch, rescope],
        };
        this.fields = this.build_fields(window, cx);
        this
    }

    /// The drop-down of what a scope can point at, with `keep` selected when it is offered.
    fn target_state(
        targets: &ScopeTargets, scope: &str, keep: Option<&str>, window: &mut Window, cx: &mut Context<Self>,
    ) -> ChoiceState {
        let choices = targets.choices(scope, keep);
        let items = choices.iter().map(|(value, label)| (value.as_str(), label.as_str())).collect::<Vec<_>>();
        parts::choice_state(&items, keep.unwrap_or_default(), window, cx)
    }

    fn spec(&self) -> Option<&CredentialKind> {
        self.kinds.iter().find(|kind| kind.id == self.current)
    }

    /// An input for every field a person enters, filled with what is saved and readable.
    fn build_fields(&self, window: &mut Window, cx: &mut Context<Self>) -> Vec<FieldInput> {
        let Some(spec) = self.spec().cloned() else {
            return Vec::new();
        };
        let saved = self.existing.as_ref().filter(|credential| credential.kind == spec.id);
        spec.fields
            .into_iter()
            .filter(|field| !field.internal)
            .map(|field| {
                let current = saved
                    .and_then(|credential| credential.fields.get(&field.name).cloned())
                    .or_else(|| field.default.clone())
                    .unwrap_or_default();
                let control = if field.kind == CredentialFieldType::Choice {
                    let items = field.options.iter().map(|option| (option.as_str(), option.as_str())).collect::<Vec<_>>();
                    Control::Choice(parts::choice_state(&items, &current, window, cx))
                } else {
                    let is_set = saved.is_some_and(|credential| credential.secrets_set.contains(&field.name));
                    let placeholder: SharedString = if field.secret && is_set {
                        "Leave empty to keep the saved value".into()
                    } else if field.required {
                        "Required".into()
                    } else {
                        "Optional".into()
                    };
                    let secret = field.secret;
                    Control::Text(cx.new(|cx| {
                        InputState::new(window, cx)
                            .placeholder(placeholder)
                            .default_value(if secret { String::new() } else { current })
                            .masked(secret)
                    }))
                };
                FieldInput { spec: field, control }
            })
            .collect()
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let mut typed = BTreeMap::new();
        for input in &self.fields {
            let value = match &input.control {
                Control::Text(state) => state.read(cx).value().to_string(),
                Control::Choice(state) => {
                    state.read(cx).selected_value().map(|value| value.to_string()).unwrap_or_default()
                }
            };
            typed.insert(input.spec.name.clone(), value);
        }
        let mut draft = secrets::credential_draft(
            self.name.read(cx).value().as_ref(),
            &self.current,
            self.description.read(cx).value().as_ref(),
            &typed,
            &self.scope_now,
            &self
                .target
                .read(cx)
                .selected_value()
                .map(|value| value.to_string())
                .unwrap_or_default(),
        );
        draft.labels = self.labels.read(cx);
        self.saving = true;
        self.error = None;
        cx.notify();
        let backend = self.backend.clone();
        let id = self.existing.as_ref().map(|credential| credential.id);
        cx.spawn_in(window, async move |this, cx| {
            let result = match id {
                Some(id) => backend.update_credential(id, &draft).await,
                None => backend.create_credential(&draft).await,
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

impl CredentialForm {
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
                        Button::new("save-credential")
                            .primary()
                            .label("Save")
                            .loading(saving)
                            .disabled(saving)
                            .on_click(move |_, window, cx| save.update(cx, |this, cx| this.save(window, cx))),
                    )
                    .child(
                        Button::new("cancel-credential")
                            .label("Cancel")
                            .on_click(move |_, _, cx| cancel.update(cx, |_, cx| cx.emit(FormEvent::Cancelled))),
                    ),
            )
    }
}

impl Render for CredentialForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let editing = self.existing.is_some();
        let summary = self.spec().map(|kind| kind.summary.clone()).unwrap_or_default();
        let mut form = Form::new()
            .child(Field::new().label("Name").child(Input::new(&self.name).aria_label("Name")))
            .child(
                Field::new().label("Kind").child(if editing {
                    let label = secrets::kind_label(&self.kinds, &self.current).to_owned();
                    div().child(label.clone()).test_text(label).into_any_element()
                } else {
                    Select::new(&self.kind).into_any_element()
                }),
            );
        form = form.child(
            Field::new()
                .label("Used by")
                .description("Limit this credential to one plugin, workflow group or workflow. Workflows elsewhere cannot read it.")
                .child(Select::new(&self.scope)),
        );
        if self.scope_now != "workspace" {
            let what = match self.scope_now.as_str() {
                "plugin" => "Plugin",
                "group" => "Workflow group",
                _ => "Workflow",
            };
            let none = self.targets.choices(&self.scope_now, None).is_empty()
                && self.existing.as_ref().is_none_or(|c| c.scope != self.scope_now);
            form = form.child(Field::new().label(what).child(if none {
                let message = format!("There is no {} to choose yet.", what.to_lowercase());
                div().text_sm().text_color(cx.theme().muted_foreground).child(message.clone()).test_text(message).into_any_element()
            } else {
                Select::new(&self.target).into_any_element()
            }));
        }
        for input in &self.fields {
            let label = if input.spec.required { format!("{} *", input.spec.label) } else { input.spec.label.clone() };
            let control = match &input.control {
                Control::Text(state) => {
                    let element = Input::new(state).aria_label(input.spec.label.clone());
                    if input.spec.secret { element.mask_toggle().into_any_element() } else { element.into_any_element() }
                }
                Control::Choice(state) => Select::new(state).accessibility_label(input.spec.label.clone()).into_any_element(),
            };
            let field = Field::new().label(label).child(control);
            form = form.child(match &input.spec.help {
                Some(help) => field.description(help.clone()),
                None => field,
            });
        }
        form = form.child(
            Field::new().label("Description").child(Input::new(&self.description).aria_label("Description")),
        );
        let slots = match self.current.as_str() {
            "database" => "`database`, the engine (`sqlite`, `postgres`, `mysql`), or one of its tags, MIME types or schemas.",
            _ => "The kind (such as `redis`), or one of its tags, MIME types or schemas.",
        };
        let form = self.labels.add_to(form, slots);
        v_flex()
            .gap_4()
            .child(div().text_sm().text_color(cx.theme().muted_foreground).child(summary))
            .child(form)
    }
}
