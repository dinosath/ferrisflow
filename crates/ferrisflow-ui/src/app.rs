//! The app shell: session gate, the rail (or bottom tabs on a narrow window) and the page host.

use crate::{
    data_tables::DataTables,
    executions::ExecutionList,
    hubs::{KeysPage, SettingsPage},
    nav::{BOTTOM_TABS, Destination, Layout, Navigate, Route, SettingsTab},
    overview::Overview,
    palette::{OpenPalette, Palette},
    page_editor::PageEditor,
    pages::Pages,
    parts,
    plugins::{
        Plugins,
        content_type::ContentTypeViewer,
        detail::PluginDetail,
        novel::NovelViewer,
        view::{PluginView, ViewTarget},
    },
    sign_in::{SignIn, SignInEvent},
    theme,
    workflows::{detail::WorkflowDetail, editor::WorkflowEditor, list::WorkflowList},
};
use ferrisflow_client::{Backend, BackendKind, Principal};
use gpui_kit::assets::IconName;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::WindowExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyView, AppContext as _, Context, Entity, EventEmitter, FocusHandle, IntoElement, ParentElement as _, Render, SharedString,
    InteractiveElement as _, Role, StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _, Window, div, px,
    component::{
        ActiveTheme as _, Icon, Sizable as _,
        button::{Button, ButtonVariants as _},
        h_flex,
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
        // The stored light, dark or system choice takes effect as soon as it is read.
        let for_theme = backend.clone();
        cx.spawn_in(window, async move |this, cx| {
            let choice = theme::load(for_theme.clone()).await;
            let (catalogue, stored) = theme::load_catalogue(for_theme).await;
            this.update(cx, |_, cx| {
                cx.set_global(theme::Chosen(choice));
                theme::install_catalogue(catalogue, stored.as_deref(), cx);
            })
            .ok();
        })
        .detach();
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
        let surface = v_flex().size_full().bg(theme::backdrop(cx)).text_color(cx.theme().foreground);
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

/// The rail (or bottom tabs) and the page for the current route.
struct Workspace {
    backend: Rc<dyn Backend>,
    principal: Principal,
    route: Route,
    page: AnyView,
    /// Listens to the current page; replaced with the page.
    _page_subscription: Option<Subscription>,
    _palette_subscription: Option<Subscription>,
    /// Keeps keystrokes such as the palette's reaching the shell when no page has focus.
    focus: FocusHandle,
}

impl EventEmitter<SignedOut> for Workspace {}

impl Workspace {
    fn new(backend: Rc<dyn Backend>, principal: Principal, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let placeholder = cx.new(|_| Blank).into();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let mut this = Self {
            backend,
            principal,
            route: Route::Overview,
            page: placeholder,
            _page_subscription: None,
            _palette_subscription: None,
            focus,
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
        let principal = self.principal.clone();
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
            Route::Run(execution) => {
                let page = cx.new(|cx| ExecutionList::new(backend, Some(execution), window, cx));
                self.mount(page, window, cx);
            }
            Route::Keys(tab) => {
                let page = cx.new(|_| KeysPage::new(tab));
                self.mount(page, window, cx);
            }
            Route::Settings(tab) => {
                let page = cx.new(|cx| SettingsPage::new(backend, principal, tab, window, cx));
                self.mount(page, window, cx);
            }
            Route::DataTables => {
                let page = cx.new(|cx| DataTables::new(backend, window, cx));
                self.mount(page, window, cx);
            }
            Route::Plugins => {
                let page = cx.new(|cx| Plugins::new(backend, cx));
                self.mount(page, window, cx);
            }
            Route::PluginDetail(uid) => {
                let page = cx.new(|cx| PluginDetail::new(backend, uid, window, cx));
                self.mount(page, window, cx);
            }
            Route::Pages => {
                let page = cx.new(|cx| Pages::new(backend, cx));
                self.mount(page, window, cx);
            }
            Route::PageNew => {
                let page = cx.new(|cx| PageEditor::new(backend, None, window, cx));
                self.mount(page, window, cx);
            }
            Route::PageEdit(record_id) => {
                let page = cx.new(|cx| PageEditor::new(backend, Some(record_id), window, cx));
                self.mount(page, window, cx);
            }
            Route::PluginPage(uid, page_id) => {
                let target = ViewTarget::Page { uid, page_id };
                let page = cx.new(|cx| PluginView::new(backend, target, window, cx));
                self.mount(page, window, cx);
            }
            Route::ContentType(uid) => {
                let page = cx.new(|cx| ContentTypeViewer::new(backend, uid, cx));
                self.mount(page, window, cx);
            }
            Route::Novel(id) => {
                let page = cx.new(|cx| NovelViewer::new(backend, id, window, cx));
                self.mount(page, window, cx);
            }
            Route::PluginView(uid, view_id) => {
                let target = ViewTarget::View { uid, view_id };
                let page = cx.new(|cx| PluginView::new(backend, target, window, cx));
                self.mount(page, window, cx);
            }
        }
        self.route = route;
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

    /// One rail item: its icon above its label. The item that owns the open page is highlighted.
    fn render_rail_item(&self, destination: Destination, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.route.destination() == Some(destination);
        let (_, ink, active_fill) = theme::rail(cx);
        let (text, muted) = if theme::current(cx).rail.is_some() { (ink, ink) } else { (cx.theme().foreground, ink) };
        let accent = active_fill;
        div()
            .id(destination.label())
            .test_support()
            .role(Role::TreeItem)
            .aria_label(destination.label())
            .aria_selected(active)
            .w(px(64.))
            .py_2()
            .rounded(cx.theme().radius_lg)
            .flex()
            .flex_col()
            .items_center()
            .gap_1()
            .cursor_pointer()
            .when(active, |item| item.bg(accent))
            .text_color(if active { text } else { muted })
            .child(Icon::new(destination.icon()))
            .child(div().text_xs().child(destination.label()).test_text(destination.label()))
            .on_click(cx.listener(move |this, _, window, cx| this.go(destination.route(), window, cx)))
    }

    fn render_rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let initial = self.principal.display_name().chars().next().unwrap_or('U').to_uppercase().to_string();
        let mut rail = v_flex()
            .w(px(76.))
            .h_full()
            .flex_none()
            .py_3()
            .gap_1()
            .items_center()
            .border_r_1()
            .border_color(cx.theme().border)
            .bg(theme::rail(cx).0);
        for destination in Destination::RAIL {
            rail = rail.child(self.render_rail_item(destination, cx));
        }
        rail = rail.child(div().flex_1());
        rail = rail.child(
            Button::new("open-account")
                .ghost()
                .small()
                .label(initial)
                .tooltip(self.principal.display_name().to_owned())
                .on_click(cx.listener(|this, _, window, cx| this.go(Route::Settings(SettingsTab::Account), window, cx))),
        );
        if self.backend.kind() == BackendKind::Remote {
            rail = rail.child(
                Button::new("sign-out")
                    .ghost()
                    .small()
                    .icon(IconName::LogOut)
                    .tooltip("Sign out")
                    .on_click(cx.listener(|this, _, window, cx| this.sign_out(window, cx))),
            );
        }
        rail
    }

    /// The bottom tabs on a narrow window. "More" opens the settings hub.
    fn render_tab_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let current = self.route.destination();
        let mut bar = h_flex()
            .w_full()
            .flex_none()
            .justify_around()
            .py_2()
            .border_t_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background);
        for (label, route) in BOTTOM_TABS {
            let active = route.destination() == current;
            let target = route.clone();
            bar = bar.child(
                div()
                    .id(label)
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_1()
                    .py_1()
                    .px_2()
                    .rounded(cx.theme().radius_lg)
                    .cursor_pointer()
                    .when(active, |tab| tab.bg(cx.theme().accent))
                    .child(div().text_xs().child(label).test_text(label))
                    .on_click(cx.listener(move |this, _, window, cx| this.go(target.clone(), window, cx))),
            );
        }
        bar
    }
}

impl Workspace {
    /// Opens the command palette in a dialog. Choosing an entry goes to its route.
    fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        let palette = cx.new(|cx| Palette::new(backend, window, cx));
        self._palette_subscription = Some(cx.subscribe_in(&palette, window, |this, _, event: &Navigate, window, cx| {
            this.go(event.0.clone(), window, cx);
        }));
        let view = palette.clone();
        window.open_dialog(cx, move |dialog, _, _| {
            dialog.title("Command palette").w(px(576.)).child(view.clone()).footer(div())
        });
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shell = match Layout::for_width(f32::from(window.viewport_size().width)) {
            Layout::Rail => h_flex()
                .size_full()
                .child(self.render_rail(cx))
                .child(v_flex().flex_1().min_w_0().h_full().child(self.page.clone()))
                .into_any_element(),
            Layout::Tabs => v_flex()
                .size_full()
                .child(div().flex_1().min_h_0().child(self.page.clone()))
                .child(self.render_tab_bar(cx))
                .into_any_element(),
        };
        div()
            .size_full()
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &OpenPalette, window, cx| this.open_palette(window, cx)))
            .child(shell)
    }
}

/// Shown for the instant before the first page is mounted.
struct Blank;

impl Render for Blank {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        gpui_kit::div()
    }
}
