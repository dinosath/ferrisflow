//! The app shell: session gate, sidebar and the page host.

use crate::{
    executions::ExecutionList,
    nav::Destination,
    parts,
    settings::ai_providers::AiProviders,
    sign_in::{SignIn, SignInEvent},
    workflows::{
        editor::{EditorEvent, WorkflowEditor},
        list::{ListEvent, WorkflowList},
    },
};
use ferrisflow_client::{Backend, BackendKind, Principal};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AppContext as _, Context, Entity, IntoElement, ParentElement as _,
    Render, SharedString, Styled as _, Subscription, Window,
    component::{
        ActiveTheme as _, Sizable as _,
        button::{Button, ButtonVariants as _},
        h_flex,
        sidebar::{Sidebar, SidebarFooter, SidebarGroup, SidebarHeader, SidebarMenu, SidebarMenuItem},
        spinner::Spinner,
        v_flex,
    },
};
use std::rc::Rc;

/// The three states the shell can be in before showing the workspace.
enum Phase {
    /// Asking the backend whether there is a session.
    Checking,
    /// The backend could not be reached.
    Unreachable(SharedString),
    SignedOut(Entity<SignIn>),
    Ready(Entity<Workspace>),
}

/// Root view of every Ferrisflow window.
pub struct FerrisflowApp {
    backend: Rc<dyn Backend>,
    phase: Phase,
    _subscription: Option<Subscription>,
}

impl FerrisflowApp {
    pub fn new(backend: Rc<dyn Backend>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut app = Self { backend, phase: Phase::Checking, _subscription: None };
        app.check_session(window, cx);
        app
    }

    fn check_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.phase = Phase::Checking;
        cx.notify();
        let backend = self.backend.clone();
        cx.spawn_in(window, async move |this, cx| {
            let session = backend.session().await;
            this.update_in(cx, |this, window, cx| match session {
                Ok(Some(principal)) => this.enter(principal, window, cx),
                Ok(None) => this.ask_to_sign_in(window, cx),
                Err(error) => {
                    this.phase = Phase::Unreachable(error.message().to_owned().into());
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn ask_to_sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        let sign_in = cx.new(|cx| SignIn::new(backend, window, cx));
        self._subscription = Some(cx.subscribe_in(&sign_in, window, |this, _, event, window, cx| {
            let SignInEvent::SignedIn(principal) = event;
            this.enter(principal.clone(), window, cx);
        }));
        self.phase = Phase::SignedOut(sign_in);
        cx.notify();
    }

    fn enter(&mut self, principal: Principal, window: &mut Window, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        let workspace = cx.new(|cx| Workspace::new(backend, principal, window, cx));
        self._subscription = Some(cx.subscribe_in(&workspace, window, |this, _, _: &SignedOut, window, cx| {
            this.ask_to_sign_in(window, cx);
        }));
        self.phase = Phase::Ready(workspace);
        cx.notify();
    }
}

impl Render for FerrisflowApp {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let surface = v_flex().size_full().bg(cx.theme().background).text_color(cx.theme().foreground);
        match &self.phase {
            Phase::Checking => surface
                .items_center()
                .justify_center()
                .child(Spinner::new().large())
                .into_any_element(),
            Phase::Unreachable(message) => surface
                .items_center()
                .justify_center()
                .child(parts::load_error(
                    "session-error",
                    message.to_owned().into(),
                    cx.listener(|this, _, window, cx| this.check_session(window, cx)),
                ))
                .into_any_element(),
            Phase::SignedOut(sign_in) => surface.child(sign_in.clone()).into_any_element(),
            Phase::Ready(workspace) => surface.child(workspace.clone()).into_any_element(),
        }
    }
}

/// Emitted by the workspace when the person signs out.
struct SignedOut;

/// Sidebar plus the page for the current destination.
struct Workspace {
    backend: Rc<dyn Backend>,
    principal: Principal,
    destination: Destination,
    workflows: Entity<WorkflowList>,
    editor: Option<Entity<WorkflowEditor>>,
    executions: Entity<ExecutionList>,
    ai_providers: Entity<AiProviders>,
    _subscriptions: Vec<Subscription>,
}

impl gpui_kit::EventEmitter<SignedOut> for Workspace {}

impl Workspace {
    fn new(
        backend: Rc<dyn Backend>, principal: Principal, window: &mut Window, cx: &mut Context<Self>,
    ) -> Self {
        let workflows = cx.new(|cx| WorkflowList::new(backend.clone(), window, cx));
        let executions = cx.new(|cx| ExecutionList::new(backend.clone(), window, cx));
        let ai_providers = cx.new(|cx| AiProviders::new(backend.clone(), window, cx));
        let subscription = cx.subscribe_in(&workflows, window, |this, _, event: &ListEvent, window, cx| {
            let ListEvent::Open(id) = event;
            this.open_editor(*id, window, cx);
        });
        Self {
            backend,
            principal,
            destination: Destination::Workflows,
            workflows,
            editor: None,
            executions,
            ai_providers,
            _subscriptions: vec![subscription],
        }
    }

    fn go(&mut self, destination: Destination, cx: &mut Context<Self>) {
        self.destination = destination;
        self.editor = None;
        cx.notify();
    }

    fn open_editor(&mut self, id: i32, window: &mut Window, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        let editor = cx.new(|cx| WorkflowEditor::new(backend, id, window, cx));
        self._subscriptions.push(cx.subscribe_in(&editor, window, |this, _, event: &EditorEvent, _, cx| {
            match event {
                EditorEvent::Close => {
                    this.editor = None;
                    this.workflows.update(cx, |list, cx| list.reload(cx));
                    cx.notify();
                }
            }
        }));
        self.editor = Some(editor);
        cx.notify();
    }

    fn sign_out(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        cx.spawn_in(window, async move |this, cx| {
            let _ = backend.sign_out().await;
            this.update(cx, |_, cx| cx.emit(SignedOut)).ok();
        })
        .detach();
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let item = |destination: Destination, cx: &mut Context<Self>| {
            SidebarMenuItem::new(destination.label())
                .id(destination.label())
                .icon(destination.icon())
                .active(self.destination == destination)
                .on_click(cx.listener(move |this, _, _, cx| this.go(destination, cx)))
        };
        let account = h_flex()
            .w_full()
            .gap_2()
            .justify_between()
            .child(self.principal.display_name().to_owned())
            .when(self.backend.kind() == BackendKind::Remote, |row| {
                row.child(
                    Button::new("sign-out")
                        .ghost()
                        .small()
                        .icon(IconName::LogOut)
                        .tooltip("Sign out")
                        .on_click(cx.listener(|this, _, window, cx| this.sign_out(window, cx))),
                )
            });
        Sidebar::new("workspace-sidebar")
            .header(SidebarHeader::new().child("Ferrisflow"))
            .child(
                SidebarGroup::new("Workspace").child(
                    SidebarMenu::new()
                        .child(item(Destination::Workflows, cx))
                        .child(item(Destination::Executions, cx)),
                ),
            )
            .child(
                SidebarGroup::new("Settings")
                    .child(SidebarMenu::new().child(item(Destination::AiProviders, cx))),
            )
            .footer(SidebarFooter::new().child(account))
    }
}

impl Render for Workspace {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = match (self.destination, &self.editor) {
            (Destination::Workflows, Some(editor)) => editor.clone().into_any_element(),
            (Destination::Workflows, None) => self.workflows.clone().into_any_element(),
            (Destination::Executions, _) => self.executions.clone().into_any_element(),
            (Destination::AiProviders, _) => self.ai_providers.clone().into_any_element(),
        };
        h_flex()
            .items_stretch()
            .size_full()
            .child(self.render_sidebar(cx))
            .child(v_flex().flex_1().min_w_0().h_full().child(page))
    }
}
