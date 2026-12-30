//! The app shell: session gate, the rail (or bottom tabs on a narrow window) and the page host.

use crate::{
    data_tables::DataTables,
    executions::ExecutionList,
    hubs::SettingsPage,
    nav::{BOTTOM_TABS, Destination, Layout, Navigate, Route, SettingsTab},
    overview::Overview,
    palette::{OpenPalette, Palette},
    page_builder::PageEditing,
    page_screen::PageScreen,
    pages::Pages,
    parts, plugin_menu,
    plugins::{
        Plugins,
        detail::PluginDetail,
        view::{PluginView, ViewTarget},
    },
    sign_in::{SignIn, SignInEvent},
    theme,
    visitor::{self, Visitor},
    workflows::{deleted::DeletedWorkflows, detail::WorkflowDetail, editor::WorkflowEditor, list::WorkflowList},
};
use ferrisflow_client::{Backend, BackendKind, MenuItem, Principal, PublicContent, plugin_contents::menu_in_order};
use gpui_kit::assets::IconName;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::WindowExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyView, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, IntoElement, ParentElement as _, Render, SharedString,
    InteractiveElement as _, Role, StatefulInteractiveElement, Task, Styled as _, Subscription, TestSupportExt as _, Window, div, px,
    component::{
        ActiveTheme as _, Icon, Sizable as _,
        button::{Button, ButtonVariants as _},
        h_flex,
        spinner::Spinner,
        v_flex,
    },
};
use std::rc::Rc;

/// The states the shell can be in: the last one is the workspace.
enum Phase {
    /// Asking the backend whether there is a session.
    Checking,
    /// The backend could not be reached.
    Unreachable(SharedString),
    SignedOut(Entity<SignIn>),
    /// Not signed in, reading what is public.
    Visiting(Entity<Visitor>),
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
                Ok(None) => this.welcome(window, cx),
                Err(error) => {
                    this.phase = Phase::Unreachable(error.message().to_owned().into());
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Someone who is not signed in sees what is public, or the sign-in form when nothing is.
    fn welcome(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.phase = Phase::Checking;
        cx.notify();
        let backend = self.backend.clone();
        cx.spawn_in(window, async move |this, cx| {
            // A server that cannot say what is public still lets people sign in.
            let content = backend.public_content().await.unwrap_or_default();
            this.update_in(cx, |this, window, cx| {
                if content.is_empty() {
                    this.ask_to_sign_in(false, window, cx);
                } else {
                    this.visit(content, window, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn visit(&mut self, content: PublicContent, window: &mut Window, cx: &mut Context<Self>) {
        visitor::set_visiting(true, cx);
        let backend = self.backend.clone();
        let visitor = cx.new(|cx| Visitor::new(backend, content, window, cx));
        self._subscription = Some(cx.subscribe_in(&visitor, window, |this, _, _: &visitor::SignInAsked, window, cx| {
            this.ask_to_sign_in(true, window, cx);
        }));
        self.phase = Phase::Visiting(visitor);
        cx.notify();
    }

    fn ask_to_sign_in(&mut self, public: bool, window: &mut Window, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        let sign_in = cx.new(|cx| SignIn::new(backend, public, window, cx));
        self._subscription = Some(cx.subscribe_in(&sign_in, window, |this, _, event, window, cx| match event {
            SignInEvent::SignedIn(principal) => this.enter(principal.clone(), window, cx),
            SignInEvent::Browse => this.welcome(window, cx),
        }));
        self.phase = Phase::SignedOut(sign_in);
        cx.notify();
    }

    fn enter(&mut self, principal: Principal, window: &mut Window, cx: &mut Context<Self>) {
        visitor::set_visiting(false, cx);
        let backend = self.backend.clone();
        let workspace = cx.new(|cx| Workspace::new(backend, principal, window, cx));
        self._subscription = Some(cx.subscribe_in(&workspace, window, |this, _, _: &SignedOut, window, cx| {
            this.welcome(window, cx);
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
            Phase::Visiting(visitor) => surface.child(visitor.clone()).into_any_element(),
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
    /// The entries plugins add to the navigation, in the order they are listed.
    plugin_menu: Vec<MenuItem>,
    _menu_load: Option<Task<()>>,
    _menu_watch: Option<Subscription>,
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
            plugin_menu: Vec::new(),
            _menu_load: None,
            _menu_watch: None,
            focus,
        };
        // Plugins that are installed, turned on or off, or removed change the navigation at once.
        this._menu_watch = Some(cx.observe_global::<plugin_menu::PluginsRevision>(|this, cx| this.load_menu(cx)));
        this.load_menu(cx);
        // The app opens on the overview, like the web app always has.
        this.go(Route::Overview, window, cx);
        this
    }

    fn load_menu(&mut self, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        self._menu_load = Some(cx.spawn(async move |this, cx| {
            // A failed read keeps the entries as they were: they are a convenience, not the navigation.
            let items = backend.plugin_menu_items().await;
            this.update(cx, |this, cx| {
                if let Ok(items) = items {
                    this.plugin_menu = menu_in_order(&items)
                        .into_iter()
                        .filter(|item| plugin_menu::target(item).is_some())
                        .collect();
                    cx.notify();
                }
            })
            .ok();
        }));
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
            Route::DeletedWorkflows => {
                let page = cx.new(|cx| DeletedWorkflows::new(backend, cx));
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
                let page = cx.new(|cx| PageEditing::new(backend, None, window, cx));
                self.mount(page, window, cx);
            }
            Route::PageEdit(record_id) => {
                let page = cx.new(|cx| PageEditing::new(backend, Some(record_id), window, cx));
                self.mount(page, window, cx);
            }
            Route::Page(record_id, params) => {
                let page = cx.new(|cx| PageScreen::new(backend, record_id, params, window, cx));
                self.mount(page, window, cx);
            }
            Route::PluginPage(uid, page_id, params) => {
                let target = ViewTarget::Page { uid, page_id, params };
                let page = cx.new(|cx| PluginView::new(backend, target, window, cx));
                self.mount(page, window, cx);
            }
            Route::PluginRecord(uid, view_id, id) => {
                let target = ViewTarget::Record { uid, view_id, id };
                let page = cx.new(|cx| PluginView::new(backend, target, window, cx));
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
        // A plugin entry that leads to the open page owns the highlight instead of Pages.
        let on_plugin_entry = self.plugin_menu.iter().any(|item| self.leads_here(item));
        let active = self.route.destination() == Some(destination)
            && !(destination == Destination::Pages && on_plugin_entry);
        let go = cx.listener(move |this, _, window, cx| this.go(destination.route(), window, cx));
        rail_button(destination.label().into(), destination.label().into(), destination.icon(), active, cx).on_click(go)
    }

    /// Whether this plugin entry leads to the page that is open.
    fn leads_here(&self, item: &MenuItem) -> bool {
        matches!(plugin_menu::target(item), Some(plugin_menu::Target::Page(route)) if route == self.route)
    }

    /// One entry a plugin adds to the navigation.
    fn render_plugin_entry(&self, item: &MenuItem, cx: &mut Context<Self>) -> impl IntoElement {
        let target = plugin_menu::target(item);
        let id = SharedString::from(format!("plugin-menu-{}-{}", item.plugin_uid, item.label));
        let open = cx.listener(move |this, _, window, cx| match target.clone() {
            Some(plugin_menu::Target::Page(route)) => this.go(route, window, cx),
            Some(plugin_menu::Target::Link(url)) => cx.open_url(&url),
            None => {}
        });
        rail_button(id, item.label.clone().into(), plugin_menu::icon(item.icon.as_deref()), self.leads_here(item), cx).on_click(open)
    }

    fn render_rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let initial = self.principal.display_name().chars().next().unwrap_or('U').to_uppercase().to_string();
        let paint = theme::rail(cx);
        let mut rail = v_flex()
            .w(px(76.))
            .h_full()
            .flex_none()
            .py_3()
            .gap_1()
            .items_center()
            .border_r_1()
            .border_color(paint.border)
            .bg(paint.background);
        // The entries scroll, so a plugin with many cannot push the account button off the window.
        let mut items = v_flex().id("rail-items").w_full().flex_1().min_h_0().gap_1().items_center().overflow_y_scroll();
        for destination in Destination::RAIL {
            items = items.child(self.render_rail_item(destination, cx));
        }
        for item in self.plugin_menu.clone() {
            items = items.child(self.render_plugin_entry(&item, cx));
        }
        rail = rail.child(items);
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
        // The tabs scroll sideways, so a plugin's entries can follow the fixed ones on a narrow window.
        let mut bar = h_flex()
            .id("tab-bar")
            .w_full()
            .flex_none()
            .justify_around()
            .overflow_x_scroll()
            .py_2()
            .border_t_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background);
        let on_plugin_entry = self.plugin_menu.iter().any(|item| self.leads_here(item));
        for (label, route) in BOTTOM_TABS {
            let active = route.destination() == current && !(label == "Pages" && on_plugin_entry);
            let target = route.clone();
            bar = bar.child(
                div()
                    .id(label)
                    .flex_none()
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
        for item in self.plugin_menu.clone() {
            let target = plugin_menu::target(&item);
            let label = SharedString::from(item.label.clone());
            let open = cx.listener(move |this, _, window, cx| match target.clone() {
                Some(plugin_menu::Target::Page(route)) => this.go(route, window, cx),
                Some(plugin_menu::Target::Link(url)) => cx.open_url(&url),
                None => {}
            });
            bar = bar.child(
                div()
                    .id(SharedString::from(format!("plugin-tab-{}-{}", item.plugin_uid, item.label)))
                    .test_support()
                    .role(Role::TreeItem)
                    .aria_label(label.clone())
                    .flex_none()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_1()
                    .py_1()
                    .px_2()
                    .rounded(cx.theme().radius_lg)
                    .cursor_pointer()
                    .when(self.leads_here(&item), |tab| tab.bg(cx.theme().accent))
                    .child(Icon::new(plugin_menu::icon(item.icon.as_deref())))
                    .child(div().text_xs().child(label.clone()).test_text(label))
                    .on_click(open),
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

/// The look every rail item shares: an icon above a label, highlighted when it owns the open page. The
/// caller adds what a click does.
pub(crate) fn rail_button(
    id: SharedString, label: SharedString, icon: IconName, active: bool, cx: &App,
) -> impl StatefulInteractiveElement + IntoElement {
    let theme::RailPaint { ink, active: active_fill, .. } = theme::rail(cx);
    let (text, muted) = if theme::current(cx).rail.is_some() { (ink, ink) } else { (cx.theme().foreground, ink) };
    div()
        .id(id)
        .test_support()
        .role(Role::TreeItem)
        .aria_label(label.clone())
        .aria_selected(active)
        .w(px(64.))
        .py_2()
        .rounded(cx.theme().radius_lg)
        .flex()
        .flex_col()
        .items_center()
        .gap_1()
        .cursor_pointer()
        .when(active, |item| item.bg(active_fill))
        .text_color(if active { text } else { muted })
        .child(Icon::new(icon))
        .child(div().text_xs().text_center().w_full().child(label.clone()).test_text(label))
}
