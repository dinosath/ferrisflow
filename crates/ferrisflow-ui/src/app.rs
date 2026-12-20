//! The app shell: session gate, sidebar and the page host.

use crate::{
    account::Account,
    data_tables::DataTables,
    executions::ExecutionList,
    nav::{Destination, Navigate, Route},
    overview::Overview,
    page_editor::PageEditor,
    pages::Pages,
    plugins::{
        Plugins,
        content_type::ContentTypeViewer,
        detail::PluginDetail,
        novel::NovelViewer,
        view::{PluginView, ViewTarget},
    },
    parts,
    resources::Resource,
    settings::ai_providers::AiProviders,
    sign_in::{SignIn, SignInEvent},
    workflows::{detail::WorkflowDetail, editor::WorkflowEditor, list::WorkflowList},
};
use ferrisflow_client::{Backend, BackendKind, MenuItem, Principal};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyView, AppContext as _, Context, Entity, EventEmitter, IntoElement, ParentElement as _,
    Render, SharedString, Styled as _, Subscription, Task, Window,
    component::{
        ActiveTheme as _, Sizable as _, WindowExt as _,
        button::{Button, ButtonVariants as _},
        h_flex,
        menu::{DropdownMenu as _, PopupMenuItem},
        notification::NotificationType,
        resizable::{ResizablePanelEvent, ResizableState, h_resizable, resizable_panel},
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
        // The stored light, dark or system choice takes effect as soon as it is read.
        let for_theme = backend.clone();
        cx.spawn_in(window, async move |this, cx| {
            let choice = crate::theme::load(for_theme).await;
            this.update(cx, |_, cx| crate::theme::apply(choice, cx)).ok();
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
        let surface = v_flex().size_full().bg(crate::theme::backdrop(cx)).text_color(cx.theme().foreground);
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
    /// The sidebar's width, which the user drags between the sidebar's limits.
    split: Entity<ResizableState>,
    /// The sidebar width in pixels, as last loaded or saved.
    sidebar_width: f32,
    _split_subscription: Option<Subscription>,
    _width_load: Option<Task<()>>,
    _width_save: Option<Task<()>>,
    /// The workspace shown in the sidebar header. It only changes the label for now.
    tenant: SharedString,
    /// Entries that enabled plugins add to the sidebar.
    plugin_menu: Vec<MenuItem>,
    _menu_load: Option<Task<()>>,
}

/// The workspaces offered in the sidebar header.
const TENANTS: [(&str, &str); 3] =
    [("Ferrisflow", "Personal workspace"), ("Platform", "Engineering team"), ("Operations", "Operations team")];

/// The preference that remembers the sidebar width between runs.
const SIDEBAR_WIDTH_PREFERENCE: &str = "ui.sidebar.width";
const SIDEBAR_DEFAULT_WIDTH: f32 = 255.;
const SIDEBAR_MIN_WIDTH: f32 = 210.;
const SIDEBAR_MAX_WIDTH: f32 = 380.;

/// Reads a stored sidebar width, keeping it inside the sidebar's limits.
/// Anything that is not a number falls back to the default width.
fn sidebar_width_from_preference(stored: Option<&str>) -> f32 {
    match stored.and_then(|value| value.trim().parse::<f32>().ok()) {
        Some(width) if width.is_finite() => width.clamp(SIDEBAR_MIN_WIDTH, SIDEBAR_MAX_WIDTH),
        _ => SIDEBAR_DEFAULT_WIDTH,
    }
}

impl gpui_kit::EventEmitter<SignedOut> for Workspace {}

impl Workspace {
    fn new(
        backend: Rc<dyn Backend>, principal: Principal, window: &mut Window, cx: &mut Context<Self>,
    ) -> Self {
        let placeholder = cx.new(|_| Blank).into();
        let split = cx.new(|_| ResizableState::default());
        let split_subscription = cx.subscribe_in(&split, window, |this, split, _: &ResizablePanelEvent, _, cx| {
            this.remember_sidebar_width(split, cx);
        });
        let mut this = Self {
            backend,
            principal,
            route: Route::Workflows,
            page: placeholder,
            _page_subscription: None,
            split,
            sidebar_width: SIDEBAR_DEFAULT_WIDTH,
            _split_subscription: Some(split_subscription),
            _width_load: None,
            _width_save: None,
            tenant: TENANTS[0].0.into(),
            plugin_menu: Vec::new(),
            _menu_load: None,
        };
        this.load_sidebar_width(window, cx);
        // The app opens on the overview, like the web app always has.
        this.go(Route::Overview, window, cx);
        this
    }

    /// Restores the width the user last chose. A failed read keeps the default.
    fn load_sidebar_width(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        self._width_load = Some(cx.spawn_in(window, async move |this, cx| {
            let stored = backend.preference(SIDEBAR_WIDTH_PREFERENCE).await.ok().flatten();
            let width = sidebar_width_from_preference(stored.as_deref());
            this.update_in(cx, |this, window, cx| {
                this.sidebar_width = width;
                // Panels only exist after the first render, so this is a no-op until then.
                this.split.update(cx, |split, cx| split.resize_panel(0, gpui_kit::px(width), window, cx));
                cx.notify();
            })
            .ok();
        }));
    }

    /// Saves the width after the user drags the sidebar edge.
    fn remember_sidebar_width(&mut self, split: &Entity<ResizableState>, cx: &mut Context<Self>) {
        let Some(width) = split.read(cx).sizes().first().map(|width| f32::from(*width)) else {
            return;
        };
        let width = width.clamp(SIDEBAR_MIN_WIDTH, SIDEBAR_MAX_WIDTH);
        if (width - self.sidebar_width).abs() < 0.5 {
            return;
        }
        self.sidebar_width = width;
        let backend = self.backend.clone();
        self._width_save = Some(cx.spawn(async move |_, _| {
            // The width is a convenience; losing it only means the default next run.
            backend.set_preference(SIDEBAR_WIDTH_PREFERENCE, &format!("{width:.0}")).await.ok();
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
            Route::Credentials => self.show_static(|| Resource::credentials().into_any_element(), cx),
            Route::Variables => self.show_static(|| Resource::variables().into_any_element(), cx),
            Route::Account => {
                let page = cx.new(|cx| Account::new(backend, self.principal.clone(), window, cx));
                self.page = page.into();
                self._page_subscription = None;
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
        // Turning a plugin on or off, or installing one, changes the menu, so it is read again on every move.
        self.reload_menu(cx);
        cx.notify();
    }

    fn reload_menu(&mut self, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        self._menu_load = Some(cx.spawn(async move |this, cx| {
            // A failed read keeps the menu as it was: it is a convenience, not the page.
            if let Ok(mut items) = backend.plugin_menu_items().await {
                items.sort_by_key(|item| item.position);
                this.update(cx, |this, cx| {
                    this.plugin_menu = items;
                    cx.notify();
                })
                .ok();
            }
        }));
    }

    /// Open the screen a plugin menu entry points at.
    fn open_menu_item(&mut self, item: &MenuItem, window: &mut Window, cx: &mut Context<Self>) {
        match Route::from_path(&item.path) {
            Some(route) => self.go(route, window, cx),
            None => window.push_notification(
                (NotificationType::Warning, format!("This app has no screen for {} yet.", item.path)),
                cx,
            ),
        }
    }

    /// Shows a page with no state of its own. The element is built again on every render: a
    /// page drawn once and kept would come back empty the next time the shell redraws it.
    fn show_static(&mut self, page: impl Fn() -> gpui_kit::AnyElement + 'static, cx: &mut Context<Self>) {
        self._page_subscription = None;
        self.page = cx.new(|_| Static(Box::new(page))).into();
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
                .active(current == Some(destination))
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
        let route = self.route.clone();
        let mut plugin_menu = SidebarMenu::new();
        for item in &self.plugin_menu {
            let target = item.clone();
            plugin_menu = plugin_menu.child(
                SidebarMenuItem::new(item.label.clone())
                    .id(SharedString::from(format!("plugin-menu-{}-{}", item.plugin_uid, item.path)))
                    .icon(IconName::Plug)
                    .active(Route::from_path(&item.path).is_some_and(|path_route| path_route == route))
                    .on_click(cx.listener(move |this, _, window, cx| this.open_menu_item(&target, window, cx))),
            );
        }
        let current_tenant = self.tenant.clone();
        let view = cx.entity();
        let tenant_switcher = Button::new("tenant-switcher")
            .ghost()
            .label(self.tenant.clone())
            .dropdown_menu(move |menu, window, _| {
                let view = view.clone();
                let mut menu = menu.item(PopupMenuItem::label("Workspaces"));
                for (name, subtitle) in TENANTS {
                    let selected = current_tenant.as_ref() == name;
                    let target: SharedString = name.into();
                    menu = menu.item(
                        PopupMenuItem::new(format!("{name} · {subtitle}"))
                            .checked(selected)
                            .on_click(window.listener_for(&view, move |this, _, _, cx| {
                                this.tenant = target.clone();
                                cx.notify();
                            })),
                    );
                }
                menu.separator().item(PopupMenuItem::label(
                    "Only the label changes for now.",
                ))
            });
        Sidebar::new("workspace-sidebar")
            .w_full()
            .header(SidebarHeader::new().child(tenant_switcher))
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
            .when(!self.plugin_menu.is_empty(), |sidebar| sidebar.child(SidebarGroup::new("Plugin menu").child(plugin_menu)))
            .child(group("Settings", &[Destination::AiSettings], cx))
            .footer(SidebarFooter::new().child(account))
    }
}

impl Render for Workspace {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        h_resizable("workspace")
            .with_state(&self.split)
            .child(
                resizable_panel()
                    .size(gpui_kit::px(self.sidebar_width))
                    .size_range(gpui_kit::px(SIDEBAR_MIN_WIDTH)..gpui_kit::px(SIDEBAR_MAX_WIDTH))
                    .child(self.render_sidebar(cx)),
            )
            .child(resizable_panel().child(v_flex().size_full().min_w_0().child(self.page.clone())))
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
struct Static(Box<dyn Fn() -> gpui_kit::AnyElement>);

impl Render for Static {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        (self.0)()
    }
}

#[cfg(test)]
mod tests {
    use super::{SIDEBAR_DEFAULT_WIDTH, SIDEBAR_MAX_WIDTH, SIDEBAR_MIN_WIDTH, sidebar_width_from_preference};

    #[test]
    fn a_stored_sidebar_width_is_restored_within_its_limits() {
        assert_eq!(sidebar_width_from_preference(Some("300")), 300.);
        assert_eq!(sidebar_width_from_preference(Some(" 245.5 ")), 245.5);
        assert_eq!(sidebar_width_from_preference(Some("100")), SIDEBAR_MIN_WIDTH);
        assert_eq!(sidebar_width_from_preference(Some("900")), SIDEBAR_MAX_WIDTH);
    }

    #[test]
    fn a_missing_or_garbled_sidebar_width_falls_back_to_the_default() {
        assert_eq!(sidebar_width_from_preference(None), SIDEBAR_DEFAULT_WIDTH);
        assert_eq!(sidebar_width_from_preference(Some("wide")), SIDEBAR_DEFAULT_WIDTH);
        assert_eq!(sidebar_width_from_preference(Some("NaN")), SIDEBAR_DEFAULT_WIDTH);
        assert_eq!(sidebar_width_from_preference(Some("inf")), SIDEBAR_DEFAULT_WIDTH);
    }
}
