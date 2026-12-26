//! Sign-in for remote backends. Local apps never show it.

use ferrisflow_client::{AuthOptions, Backend, Principal};
use gpui_kit::base::TestTextExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::component::Disableable as _;
use gpui_kit::{
    AppContext as _, Context, Entity, EventEmitter, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Subscription, Window, div,
    component::{
        ActiveTheme as _,
        alert::Alert,
        button::{Button, ButtonVariants as _},
        form::{Field, Form},
        h_flex,
        input::{Input, InputEvent, InputState},
        link::Link,
        v_flex,
    },
};
use crate::theme;
use std::rc::Rc;

/// What a [`SignIn`] view reports to its owner.
pub enum SignInEvent {
    SignedIn(Principal),
    /// Go back to what can be read without signing in.
    Browse,
}

pub struct SignIn {
    backend: Rc<dyn Backend>,
    username: Entity<InputState>,
    password: Entity<InputState>,
    options: AuthOptions,
    /// Whether there is public content to go back to.
    public: bool,
    busy: bool,
    error: Option<SharedString>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<SignInEvent> for SignIn {}

impl SignIn {
    pub fn new(backend: Rc<dyn Backend>, public: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let username = cx.new(|cx| InputState::new(window, cx).placeholder("Username"));
        let password = cx.new(|cx| InputState::new(window, cx).placeholder("Password").masked(true));
        let submit_on_enter = cx.subscribe_in(&password, window, |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.submit(window, cx);
            }
        });
        let this = Self {
            backend: backend.clone(),
            username,
            password,
            options: AuthOptions { oidc_enabled: false, internal_auth_enabled: true },
            public,
            busy: false,
            error: None,
            _subscriptions: vec![submit_on_enter],
        };
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(options) = backend.auth_options().await {
                this.update(cx, |this, cx| {
                    this.options = options;
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
        this
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let username = self.username.read(cx).value().trim().to_owned();
        let password = self.password.read(cx).value().to_string();
        if username.is_empty() || password.is_empty() {
            self.error = Some("Enter your username and password.".into());
            cx.notify();
            return;
        }
        self.busy = true;
        self.error = None;
        cx.notify();
        let backend = self.backend.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = backend.sign_in(&username, &password).await;
            this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(principal) => cx.emit(SignInEvent::SignedIn(principal)),
                    Err(error) => this.error = Some(error.message().to_owned().into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

impl Render for SignIn {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let form = Form::new()
            .child(Field::new().label("Username").child(Input::new(&self.username)))
            .child(Field::new().label("Password").child(Input::new(&self.password)))
            .footer(
                Button::new("sign-in")
                    .primary()
                    .label("Sign in")
                    .loading(self.busy)
                    .disabled(self.busy)
                    .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))),
            );
        let (fill, edge) = theme::glass_card(cx);
        v_flex().size_full().items_center().justify_center().child(
            v_flex()
                .w_80()
                .p_8()
                .gap_4()
                .rounded_xl()
                .bg(fill)
                .border_1()
                .border_color(edge)
                .shadow_lg()
                .child(div().text_xl().font_weight(gpui_kit::FontWeight::SEMIBOLD).child("Sign in to Ferrisflow"))
                .when_some(self.error.clone(), |column, message| {
                    column.child(div().child(Alert::error("sign-in-error", message.clone())).test_text(message))
                })
                .when(self.options.internal_auth_enabled, |column| column.child(form))
                .when(self.options.oidc_enabled, |column| {
                    column.child(
                        h_flex().child(
                            Link::new("single-sign-on")
                                .href("/auth/oidc/login")
                                .text_color(cx.theme().link)
                                .child("Continue with single sign-on"),
                        ),
                    )
                })
                .when(self.public, |column| {
                    column.child(
                        Button::new("browse-public")
                            .ghost()
                            .label("Continue without signing in")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(SignInEvent::Browse))),
                    )
                }),
        )
    }
}
