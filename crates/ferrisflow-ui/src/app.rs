//! The app shell: session gate, sidebar and the page host.

use crate::{
    account::Account,
    data_tables::DataTables,
    executions::ExecutionList,
    nav::{Destination, Navigate, Route},
    overview::Overview,
    plugins::Plugins,
    parts,
    resources::Resource,
    settings::ai_providers::AiProviders,
    sign_in::{SignIn, SignInEvent},
    workflows::{detail::WorkflowDetail, editor::WorkflowEditor, list::WorkflowList},
};
use ferrisflow_client::{Backend, BackendKind, Principal};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyView, AppContext as _, Context, Entity, EventEmitter, IntoElement, ParentElement as _,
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

/// Sidebar plus the page for the current route.
struct Workspace {
    backend: Rc<dyn Backend>,
    principal: Principal,
    route: Route,
    page: AnyView,
    /// Listens to the current page; replaced with the page.
    _page_subscription: Option<Subscription>,
}

impl gpui_kit::EventEmitter<SignedOut> for Workspace {}

impl Workspace {
    fn new(
        backend: Rc<dyn Backend>, principal: Principal, window: &mut Window, cx: &mut Context<Self>,
    ) -> Self {
        let placeholder = cx.new(|_| Blank).into();
        let mut this = Self {
            backend,
            principal,
            route: Route::Workflows,
            page: placeholder,
            _page_subscription: None,
        };
        // The app opens on the overview, like the web app always has.
        this.go(Route::Overview, window, cx);
        this
    }

    /// Show `entity` as the page, and follow its navigation requests.
    fn mount<T>(&mut self, entity: Entity<T>, window: &mut Window, cx: &mut Context<Self>)
    where
        T: Render + EventEmitter<Navigate>,
    {
        self._page_subscription = Some(cx.subscribe_in(&entity, window, |this, _, event: &Navigate, window, cx| {
            this.go(event.0.clone(), window, cx);
        }));
        self.page = entity.into();
    }

    fn go(&mut self, route: Route, window: &mut Window, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        match route.clone() {
            Route::Overview => {
                let page = cx.new(|cx| Overview::new(backend, window, cx));
                self.mount(page, window, cx);
            }
            Route::Workflows => {
                let page = cx.new(|cx| WorkflowList::new(backend, window, cx));
                self.mount(page, window, cx);
            }
            Route::NewWorkflow => {
                let page = cx.new(|cx| WorkflowList::new(backend, window, cx));
                page.update(cx, |list, cx| list.ask_for_name(window, cx));
                self.mount(page, window, cx);
            }
            Route::WorkflowDetail(id) => {
                let page = cx.new(|cx| WorkflowDetail::new(backend, id, window, cx));
                self.mount(page, window, cx);
            }
            Route::WorkflowEdit(id) => {
                let page = cx.new(|cx| WorkflowEditor::new(backend, id, window, cx));
                self.mount(page, window, cx);
            }
            Route::Executions => {
                let page = cx.new(|cx| ExecutionList::new(backend, None, window, cx));
                self.mount(page, window, cx);
            }
            Route::AiSettings => {
                let page = cx.new(|cx| AiProviders::new(backend, window, cx));
                self.page = page.into();
                self._page_subscription = None;
            }
            Route::Credentials => self.show_static(Resource::credentials(), cx),
            Route::Variables => self.show_static(Resource::variables(), cx),
            Route::Account => self.show_static(Account::new(self.principal.clone()), cx),
            Route::DataTables => {
                let page = cx.new(|cx| DataTables::new(backend, window, cx));
                self.page = page.into();
                self._page_subscription = None;
            }
            Route::Plugins => {
                let page = cx.new(|cx| Plugins::new(backend, cx));
                self.page = page.into();
                self._page_subscription = None;
            }
            Route::Pages => {
                self.show_static(Resource::not_yet(route.destination().label()), cx)
            }
        }
        self.route = route;
        cx.notify();
    }

    /// A page with no state of its own.
    fn show_static(&mut self, page: impl gpui_kit::IntoElement + 'static, cx: &mut Context<Self>) {
        self._page_subscription = None;
        self.page = cx.new(|_| Static(Some(page.into_any_element()))).into();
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
        let current = self.route.destination();
        let item = |destination: Destination, cx: &mut Context<Self>| {
            SidebarMenuItem::new(destination.label())
                .id(destination.label())
                .icon(destination.icon())
                .active(current == destination)
                .on_click(cx.listener(move |this, _, window, cx| this.go(destination.route(), window, cx)))
        };
        let group = |title: &'static str, items: &[Destination], cx: &mut Context<Self>| {
            let mut menu = SidebarMenu::new();
            for destination in items {
                menu = menu.child(item(*destination, cx));
            }
            SidebarGroup::new(title).child(menu)
        };
        let account = h_flex()
            .w_full()
            .gap_2()
            .justify_between()
            .child(
                Button::new("open-account")
                    .ghost()
                    .small()
                    .icon(IconName::User)
                    .label(self.principal.display_name().to_owned())
                    .on_click(cx.listener(|this, _, window, cx| this.go(Route::Account, window, cx))),
            )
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
            .child(group("General", &[Destination::Overview], cx))
            .child(group(
                "Workspace",
                &[Destination::DataTables, Destination::Pages, Destination::Workflows, Destination::Executions],
                cx,
            ))
            .child(group(
                "Resources",
                &[Destination::Credentials, Destination::Variables, Destination::Plugins],
                cx,
            ))
            .child(group("Settings", &[Destination::AiSettings], cx))
            .footer(SidebarFooter::new().child(account))
    }
}

impl Render for Workspace {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .items_stretch()
            .size_full()
            .child(self.render_sidebar(cx))
            .child(v_flex().flex_1().min_w_0().h_full().child(self.page.clone()))
    }
}

/// Shown for the instant before the first page is mounted.
struct Blank;

impl Render for Blank {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        gpui_kit::div()
    }
}

/// Wraps an element that has no state so it can be a page.
struct Static(Option<gpui_kit::AnyElement>);

impl Render for Static {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.0.take().unwrap_or_else(|| gpui_kit::div().into_any_element())
    }
}
