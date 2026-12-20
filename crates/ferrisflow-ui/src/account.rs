//! Who is signed in, what they may do, and workspace user accounts.

use crate::{parts, theme};
use ferrisflow_client::theme_palette::{THEME_PREFERENCE, ThemeChoice};
use ferrisflow_client::{Backend, BackendKind, Principal, Remote, User, UserDraft, format};
use gpui_kit::base::TestTextExt as _;
use gpui_kit::assets::IconName;
use gpui_kit::component::Disableable as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AppContext as _, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    Styled as _, Subscription, Task, Window, div,
    component::{
        ActiveTheme as _, Sizable as _, WindowExt as _,
        alert::Alert,
        button::{Button, ButtonVariants as _},
        empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyTitle},
        form::{Field, Form},
        h_flex,
        input::{Input, InputEvent, InputState},
        notification::NotificationType,
        scroll::ScrollableElement as _,
        skeleton::Skeleton,
        table::{Table, TableBody, TableCell, TableHead, TableHeader, TableRow},
        v_flex,
    },
};
use std::rc::Rc;

/// Whether user administration is available for this session and auth configuration.
#[derive(Clone, Copy, PartialEq, Eq)]
enum UserAdminAccess {
    Checking,
    Available,
    ManagedExternally,
    Restricted,
}

pub struct Account {
    backend: Rc<dyn Backend>,
    principal: Principal,
    access: UserAdminAccess,
    users: Remote<Vec<User>>,
    appearance: ThemeChoice,
    _load: Option<Task<()>>,
    _appearance: Option<Task<()>>,
}

impl Account {
    pub fn new(
        backend: Rc<dyn Backend>, principal: Principal, window: &mut Window, cx: &mut Context<Self>,
    ) -> Self {
        let access = if backend.kind() == BackendKind::Local {
            UserAdminAccess::Available
        } else if !principal.is_admin() {
            UserAdminAccess::Restricted
        } else {
            UserAdminAccess::Checking
        };
        let mut this = Self {
            backend,
            principal,
            access,
            users: Remote::default(),
            appearance: ThemeChoice::System,
            _load: None,
            _appearance: None,
        };
        match access {
            UserAdminAccess::Available => this.reload_users(cx),
            UserAdminAccess::Checking => this.check_access(window, cx),
            UserAdminAccess::ManagedExternally | UserAdminAccess::Restricted => {}
        }
        this.load_appearance(cx);
        this
    }

    /// Shows the stored choice. The theme itself was applied when the app started.
    fn load_appearance(&mut self, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        self._appearance = Some(cx.spawn(async move |this, cx| {
            let choice = theme::load(backend).await;
            this.update(cx, |this, cx| {
                this.appearance = choice;
                cx.notify();
            })
            .ok();
        }));
    }

    /// Applies a light, dark or system theme now, and remembers it for the next start.
    fn choose_appearance(&mut self, choice: ThemeChoice, cx: &mut Context<Self>) {
        self.appearance = choice;
        theme::apply(choice, cx);
        let backend = self.backend.clone();
        cx.spawn(async move |_, _| {
            backend.set_preference(THEME_PREFERENCE, choice.as_preference()).await.ok();
        })
        .detach();
        cx.notify();
    }

    fn render_appearance(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let current = self.appearance;
        let mut choices = h_flex().gap_2();
        for choice in [ThemeChoice::Light, ThemeChoice::Dark, ThemeChoice::System] {
            let button = Button::new(SharedString::from(format!("appearance-{}", choice.as_preference())))
                .label(choice.label())
                .on_click(cx.listener(move |this, _, _, cx| this.choose_appearance(choice, cx)));
            choices = choices.child(if choice == current { button.primary() } else { button.outline() });
        }
        // Recorded for the end-to-end tests, which read the chosen theme as text.
        let recorded = format!("Theme: {}", current.label());
        v_flex()
            .gap_3()
            .p_4()
            .rounded(cx.theme().radius)
            .border_1()
            .border_color(cx.theme().border)
            .child(div().font_weight(gpui_kit::FontWeight::SEMIBOLD).child("Appearance"))
            .child(
                div()
                    .text_sm()
                    .text_color(muted)
                    .child("Light and dark follow your choice. System follows this computer."),
            )
            .child(choices)
            .child(div().text_sm().child(recorded.clone()).test_text(recorded))
    }

    fn check_access(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        cx.spawn_in(window, async move |this, cx| {
            let internal = backend.auth_options().await.map_or(true, |options| options.internal_auth_enabled);
            this.update(cx, |this, cx| {
                if internal {
                    this.access = UserAdminAccess::Available;
                    this.reload_users(cx);
                } else {
                    this.access = UserAdminAccess::ManagedExternally;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn reload_users(&mut self, cx: &mut Context<Self>) {
        let revision = self.users.begin();
        let backend = self.backend.clone();
        self._load = Some(cx.spawn(async move |this, cx| {
            let result = backend.users().await;
            this.update(cx, |this, cx| {
                this.users.finish(revision, result);
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn open_user_form(&mut self, existing: Option<User>, window: &mut Window, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        let form = cx.new(|cx| UserForm::new(backend, existing.clone(), window, cx));
        cx.subscribe_in(&form, window, |this, _, event: &UserFormEvent, window, cx| {
            window.close_dialog(cx);
            if matches!(event, UserFormEvent::Saved) {
                this.reload_users(cx);
            }
        })
        .detach();
        let title = if existing.is_some() { "Edit user" } else { "New user" };
        window.open_dialog(cx, move |dialog, _, _| {
            dialog.title(title).w(gpui_kit::px(480.)).child(form.clone()).footer(div())
        });
    }

    fn confirm_delete(&mut self, user: &User, window: &mut Window, cx: &mut Context<Self>) {
        let (id, label) = (user.id, user.display_name.clone());
        let view = cx.entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let view = view.clone();
            alert
                .title(format!("Delete “{label}”?"))
                .description("This account will be permanently removed and can no longer sign in.")
                .confirm()
                .ok_text("Delete")
                .show_cancel(true)
                .on_ok(move |_, window, cx| {
                    view.update(cx, |this, cx| this.delete_user(id, window, cx));
                    true
                })
        });
    }

    fn delete_user(&mut self, id: i32, window: &mut Window, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = backend.delete_user(id).await;
            this.update_in(cx, |this, window, cx| {
                if let Err(error) = result {
                    window.push_notification((NotificationType::Error, error.message().to_owned()), cx);
                }
                this.reload_users(cx);
            })
            .ok();
        })
        .detach();
    }

    fn render_profile(&self, cx: &Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let name = self.principal.display_name().to_owned();
        let initial = name.chars().next().unwrap_or('U').to_uppercase().to_string();
        let role = if self.principal.is_admin() { "Administrator" } else { "Workspace user" };
        let permissions = if self.principal.scopes.is_empty() {
            "No additional permissions".to_owned()
        } else {
            self.principal.scopes.join(", ")
        };
        let detail = |label: &'static str, value: String| {
            v_flex()
                .gap_0p5()
                .child(div().text_sm().text_color(theme.muted_foreground).child(label))
                .child(div().font_weight(gpui_kit::FontWeight::SEMIBOLD).child(value))
        };
        h_flex()
            .gap_6()
            .p_6()
            .items_start()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .child(
                div()
                    .size_16()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(theme.primary)
                    .text_color(theme.primary_foreground)
                    .text_2xl()
                    .child(initial),
            )
            .child(
                v_flex()
                    .gap_3()
                    .child(detail("Username", name))
                    .child(detail("Account type", role.to_owned()))
                    .child(detail("Permissions", permissions)),
            )
    }

    fn render_users_table(&self, users: &[User], cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        Table::new()
            .child(
                TableHeader::new().child(
                    TableRow::new()
                        .child(TableHead::new().child("Display name"))
                        .child(TableHead::new().w_40().child("Username"))
                        .child(TableHead::new().child("Email"))
                        .child(TableHead::new().w_40().child("Updated"))
                        .child(TableHead::new().w_32().child("")),
                ),
            )
            .child(TableBody::new().children(users.iter().map(|user| {
                let id = user.id as usize;
                let for_edit = user.clone();
                let for_delete = user.clone();
                TableRow::new()
                    .id(("user-row", id))
                    .child(TableCell::new().child(user.display_name.clone()))
                    .child(TableCell::new().w_40().text_color(muted).child(user.username.clone()))
                    .child(
                        TableCell::new()
                            .text_color(muted)
                            .child(user.email.clone().unwrap_or_else(|| "—".to_owned())),
                    )
                    .child(TableCell::new().w_40().text_color(muted).child(format::timestamp(&user.updated_at)))
                    .child(
                        TableCell::new().w_32().child(
                            h_flex()
                                .gap_1()
                                .justify_end()
                                .child(
                                    Button::new(("edit-user", id))
                                        .small()
                                        .ghost()
                                        .icon(IconName::SquarePen)
                                        .tooltip(format!("Edit {}", user.username))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.open_user_form(Some(for_edit.clone()), window, cx)
                                        })),
                                )
                                .child(
                                    Button::new(("delete-user", id))
                                        .small()
                                        .ghost()
                                        .icon(IconName::Trash)
                                        .tooltip(format!("Delete {}", user.username))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.confirm_delete(&for_delete, window, cx)
                                        })),
                                ),
                        ),
                    )
            })))
    }

    fn render_users_section(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let muted = cx.theme().muted_foreground;
        match self.access {
            UserAdminAccess::Restricted => None,
            UserAdminAccess::ManagedExternally => Some(
                v_flex()
                    .gap_2()
                    .child(div().text_lg().font_weight(gpui_kit::FontWeight::SEMIBOLD).child("Workspace users"))
                    .child(div().text_sm().text_color(muted).child("Users are managed by your identity provider."))
                    .into_any_element(),
            ),
            UserAdminAccess::Checking => Some(
                v_flex()
                    .gap_2()
                    .child(div().text_lg().font_weight(gpui_kit::FontWeight::SEMIBOLD).child("Workspace users"))
                    .child(Skeleton::new().h_16().w_full())
                    .into_any_element(),
            ),
            UserAdminAccess::Available => {
                let body = if self.users.is_first_load() {
                    v_flex()
                        .gap_2()
                        .children((0..3usize).map(|_| Skeleton::new().h_8().w_full()))
                        .into_any_element()
                } else if let (Some(message), None) = (self.users.error(), self.users.value()) {
                    parts::load_error(
                        "users-error",
                        message.to_owned().into(),
                        cx.listener(|this, _, _, cx| this.reload_users(cx)),
                    )
                    .into_any_element()
                } else if let Some(users) = self.users.value() {
                    if users.is_empty() {
                        Empty::new()
                            .header(
                                EmptyHeader::new()
                                    .title(EmptyTitle::new().child("No workspace users yet"))
                                    .description(
                                        EmptyDescription::new()
                                            .child("Create an account for people who sign in to this workspace."),
                                    ),
                            )
                            .content(
                                EmptyContent::new().child(
                                    Button::new("add-first-user")
                                        .label("New user…")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.open_user_form(None, window, cx)
                                        })),
                                ),
                            )
                            .into_any_element()
                    } else {
                        self.render_users_table(users, cx).into_any_element()
                    }
                } else {
                    div().into_any_element()
                };
                Some(
                    v_flex()
                        .gap_3()
                        .child(
                            h_flex()
                                .justify_between()
                                .items_center()
                                .child(
                                    v_flex()
                                        .gap_0p5()
                                        .child(
                                            div()
                                                .text_lg()
                                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                                .child("Workspace users"),
                                        )
                                        .child(
                                            div()
                                                .text_sm()
                                                .text_color(muted)
                                                .child("Manage accounts stored in this workspace."),
                                        ),
                                )
                                .child(
                                    Button::new("new-user")
                                        .outline()
                                        .icon(IconName::Plus)
                                        .label("New user…")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.open_user_form(None, window, cx)
                                        })),
                                ),
                        )
                        .child(body)
                        .into_any_element(),
                )
            }
        }
    }
}

impl Render for Account {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .child(parts::page_header("Account", div(), cx))
            .child(
                v_flex()
                    .id("account-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .p_6()
                    .gap_6()
                    .child(self.render_profile(cx))
                    .child(self.render_appearance(cx))
                    .children(self.render_users_section(cx)),
            )
    }
}

enum UserFormEvent {
    Saved,
    Cancelled,
}

struct UserForm {
    backend: Rc<dyn Backend>,
    existing: Option<User>,
    username: Entity<InputState>,
    display_name: Entity<InputState>,
    email: Entity<InputState>,
    password: Entity<InputState>,
    saving: bool,
    error: Option<SharedString>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<UserFormEvent> for UserForm {}

impl UserForm {
    fn new(
        backend: Rc<dyn Backend>, existing: Option<User>, window: &mut Window, cx: &mut Context<Self>,
    ) -> Self {
        let field = |value: Option<&str>, placeholder: &'static str, window: &mut Window, cx: &mut Context<Self>| {
            let value = value.unwrap_or_default().to_owned();
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder).default_value(value))
        };
        let username = field(existing.as_ref().map(|u| u.username.as_str()), "ada", window, cx);
        let display_name = field(existing.as_ref().map(|u| u.display_name.as_str()), "Ada Lovelace", window, cx);
        let email = field(existing.as_ref().and_then(|u| u.email.as_deref()), "ada@example.com", window, cx);
        let password_hint = if existing.is_some() {
            "Leave blank to keep the current password"
        } else {
            "At least 12 characters (optional)"
        };
        let password = cx.new(|cx| InputState::new(window, cx).placeholder(password_hint).masked(true));
        let submit = |state: &Entity<InputState>, window: &mut Window, cx: &mut Context<Self>| {
            cx.subscribe_in(state, window, |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.save(window, cx);
                }
            })
        };
        let subscriptions = vec![
            submit(&username, window, cx),
            submit(&display_name, window, cx),
            submit(&email, window, cx),
            submit(&password, window, cx),
        ];
        Self {
            backend,
            existing,
            username,
            display_name,
            email,
            password,
            saving: false,
            error: None,
            _subscriptions: subscriptions,
        }
    }

    fn draft(&self, cx: &Context<Self>) -> UserDraft {
        let email = self.email.read(cx).value().trim().to_owned();
        let password = self.password.read(cx).value().to_string();
        UserDraft {
            username: self.username.read(cx).value().trim().to_owned(),
            email: (!email.is_empty()).then_some(email),
            display_name: self.display_name.read(cx).value().trim().to_owned(),
            password: (!password.is_empty()).then_some(password),
        }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let draft = self.draft(cx);
        if let Err(message) = validate_draft(&draft) {
            self.error = Some(message.into());
            cx.notify();
            return;
        }
        self.saving = true;
        self.error = None;
        cx.notify();
        let backend = self.backend.clone();
        let id = self.existing.as_ref().map(|user| user.id);
        cx.spawn_in(window, async move |this, cx| {
            let result = match id {
                Some(id) => backend.update_user(id, &draft).await,
                None => backend.create_user(&draft).await,
            };
            this.update(cx, |this, cx| {
                this.saving = false;
                match result {
                    Ok(_) => cx.emit(UserFormEvent::Saved),
                    Err(error) => this.error = Some(error.message().to_owned().into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

/// Checks fields before calling the backend so blank names and short passwords stay in the form.
fn validate_draft(draft: &UserDraft) -> Result<(), &'static str> {
    if draft.username.trim().is_empty() {
        return Err("Enter a username.");
    }
    if draft.display_name.trim().is_empty() {
        return Err("Enter a display name.");
    }
    if draft.password.as_ref().is_some_and(|password| password.len() < 12) {
        return Err("Use at least 12 characters for the password.");
    }
    Ok(())
}

impl Render for UserForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let save_label = if self.existing.is_some() { "Save" } else { "Create user" };
        v_flex()
            .gap_4()
            .when_some(self.error.clone(), |column, message| {
                column.child(Alert::error("user-form-error", message))
            })
            .child(
                Form::new()
                    .child(Field::new().label("Username").child(Input::new(&self.username).aria_label("Username")))
                    .child(
                        Field::new()
                            .label("Display name")
                            .child(Input::new(&self.display_name).aria_label("Display name")),
                    )
                    .child(Field::new().label("Email").child(Input::new(&self.email).aria_label("Email")))
                    .child(
                        Field::new()
                            .label("Password")
                            .child(Input::new(&self.password).mask_toggle().aria_label("Password")),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .justify_end()
                    .child(
                        Button::new("cancel-user-form")
                            .outline()
                            .label("Cancel")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(UserFormEvent::Cancelled))),
                    )
                    .child(
                        Button::new("save-user-form")
                            .primary()
                            .label(save_label)
                            .loading(self.saving)
                            .disabled(self.saving)
                            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(username: &str, display_name: &str, password: Option<&str>) -> UserDraft {
        UserDraft {
            username: username.into(),
            email: None,
            display_name: display_name.into(),
            password: password.map(str::to_owned),
        }
    }

    #[test]
    fn rejects_blank_names_and_short_passwords() {
        assert!(validate_draft(&draft("", "Ada", None)).is_err());
        assert!(validate_draft(&draft("ada", "   ", None)).is_err());
        assert!(validate_draft(&draft("ada", "Ada", Some("too short"))).is_err());
        assert!(validate_draft(&draft("ada", "Ada", None)).is_ok());
        assert!(validate_draft(&draft("ada", "Ada", Some("a long enough password"))).is_ok());
    }
}
