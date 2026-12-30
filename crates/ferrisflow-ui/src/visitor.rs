//! What someone sees without signing in: the public pages, plugins and workflows, and a way to sign in.
//!
//! The server decides what is public and refuses the rest. This shell only offers screens that can work
//! for a visitor, and the screens it shares with the workspace ask [`is_visiting`] before they offer an
//! action that needs a sign-in.

use crate::{
    app::rail_button,
    nav::{Layout, Navigate, Route},
    page_screen::PageScreen,
    parts, plugin_menu,
    plugins::{
        view::{PluginView, ViewTarget},
    },
    theme,
};
use ferrisflow_client::{Backend, PublicContent, Remote, Workflow, format, plugin_contents::menu_in_order};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AnyView, App, AppContext as _, Context, Entity, EventEmitter, Global, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    Window, div, px,
    base::TestTextExt as _,
    component::{
        ActiveTheme as _,
        button::Button,
        empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle},
        h_flex,
        input::{Textarea, TextareaState},
        scroll::ScrollableElement as _,
        spinner::Spinner,
        v_flex,
    },
};
use std::rc::Rc;

/// Whether the app is showing public content to someone who is not signed in.
struct Visiting(bool);

impl Global for Visiting {}

pub fn is_visiting(cx: &App) -> bool {
    cx.try_global::<Visiting>().is_some_and(|visiting| visiting.0)
}

pub fn set_visiting(visiting: bool, cx: &mut App) {
    cx.set_global(Visiting(visiting));
}

/// Whether a visitor has a screen for this route. The rest belong to the workspace.
pub fn can_open(route: &Route) -> bool {
    matches!(route, Route::Page(..) | Route::PluginPage(..) | Route::PluginView(..) | Route::PluginRecord(..))
}

/// Emitted when the visitor wants to sign in.
pub struct SignInAsked;

/// Where an entry of the public menu leads.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Place {
    /// A screen a plugin adds.
    Screen(Route),
    Workflow(i32),
    /// An address outside the app.
    Link(String),
}

#[derive(Clone)]
struct Entry {
    id: SharedString,
    label: SharedString,
    icon: IconName,
    place: Place,
}

/// The public menu: what plugins add, then stored pages, then workflows.
fn entries_of(content: &PublicContent) -> Vec<Entry> {
    let from_plugins = menu_in_order(&content.menu_items).into_iter().filter_map(|item| {
        let place = match plugin_menu::target(&item)? {
            plugin_menu::Target::Page(route) if can_open(&route) => Place::Screen(route),
            plugin_menu::Target::Page(_) => return None,
            plugin_menu::Target::Link(url) => Place::Link(url),
        };
        Some(Entry {
            id: format!("public-{}-{}", item.plugin_uid, item.label).into(),
            icon: plugin_menu::icon(item.icon.as_deref()),
            label: item.label.into(),
            place,
        })
    });
    let pages = content.pages.iter().filter_map(|page| {
        let record_id = page.record_id?;
        Some(Entry {
            id: format!("public-page-{record_id}").into(),
            label: page.name.clone().into(),
            icon: IconName::SquarePen,
            place: Place::Screen(Route::Page(record_id, Vec::new())),
        })
    });
    let workflows = content.workflows.iter().map(|workflow| Entry {
        id: format!("public-workflow-{}", workflow.id).into(),
        label: workflow.name.clone().into(),
        icon: IconName::Workflow,
        place: Place::Workflow(workflow.id),
    });
    from_plugins.chain(pages).chain(workflows).collect()
}

pub struct Visitor {
    backend: Rc<dyn Backend>,
    entries: Vec<Entry>,
    /// What is open. `None` when the menu only has links to other sites.
    open: Option<(Place, AnyView)>,
    /// Listens to the open screen; replaced with it.
    _screen: Option<Subscription>,
}

impl EventEmitter<SignInAsked> for Visitor {}

impl Visitor {
    pub fn new(backend: Rc<dyn Backend>, content: PublicContent, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self { backend, entries: entries_of(&content), open: None, _screen: None };
        let first = this.entries.iter().map(|entry| entry.place.clone()).find(|place| !matches!(place, Place::Link(_)));
        if let Some(place) = first {
            this.go(place, window, cx);
        }
        this
    }

    fn go(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        let screen: AnyView = match place.clone() {
            Place::Link(url) => return cx.open_url(&url),
            Place::Screen(Route::Page(record_id, params)) => {
                let screen = cx.new(|cx| PageScreen::new(backend, record_id, params, window, cx));
                self.follow(screen, window, cx)
            }
            Place::Workflow(id) => {
                self._screen = None;
                cx.new(|cx| PublicWorkflowView::new(backend, id, window, cx)).into()
            }
            Place::Screen(Route::PluginRecord(uid, view_id, id)) => {
                let target = ViewTarget::Record { uid, view_id, id };
                let screen = cx.new(|cx| PluginView::new(backend, target, window, cx));
                self.follow(screen, window, cx)
            }
            Place::Screen(Route::PluginPage(uid, page_id, params)) => {
                let target = ViewTarget::Page { uid, page_id, params };
                let screen = cx.new(|cx| PluginView::new(backend, target, window, cx));
                self.follow(screen, window, cx)
            }
            Place::Screen(Route::PluginView(uid, view_id)) => {
                let screen = cx.new(|cx| PluginView::new(backend, ViewTarget::View { uid, view_id }, window, cx));
                self.follow(screen, window, cx)
            }
            // `can_open` keeps the other routes out.
            Place::Screen(_) => return,
        };
        self.open = Some((place, screen));
        cx.notify();
    }

    /// Follows the screen's links to other public screens. Links into the workspace do nothing.
    fn follow<T>(&mut self, screen: Entity<T>, window: &mut Window, cx: &mut Context<Self>) -> AnyView
    where
        T: Render + EventEmitter<Navigate>,
    {
        self._screen = Some(cx.subscribe_in(&screen, window, |this, _, event: &Navigate, window, cx| {
            if can_open(&event.0) {
                this.go(Place::Screen(event.0.clone()), window, cx);
            }
        }));
        screen.into()
    }

    fn render_entries(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        self.entries
            .iter()
            .map(|entry| {
                let active = self.open.as_ref().is_some_and(|(place, _)| *place == entry.place);
                let place = entry.place.clone();
                rail_button(entry.id.clone(), entry.label.clone(), entry.icon, active, cx)
                    .on_click(cx.listener(move |this, _, window, cx| this.go(place.clone(), window, cx)))
                    .into_any_element()
            })
            .collect()
    }
}

impl Render for Visitor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let screen = match &self.open {
            Some((_, screen)) => screen.clone().into_any_element(),
            None => Empty::new()
                .header(
                    EmptyHeader::new()
                        .title(EmptyTitle::new().child("Choose something to open"))
                        .description(EmptyDescription::new().child("The entries in the menu open other sites.")),
                )
                .into_any_element(),
        };
        let sign_in =
            Button::new("visitor-sign-in").label("Sign in").on_click(cx.listener(|_, _, _, cx| cx.emit(SignInAsked)));
        let entries = self.render_entries(cx);
        let (rail, border) = (theme::rail(cx), cx.theme().border);
        match Layout::for_width(f32::from(window.viewport_size().width)) {
            Layout::Rail => h_flex()
                .size_full()
                .child(
                    v_flex()
                        .w(px(92.))
                        .h_full()
                        .flex_none()
                        .py_3()
                        .gap_1()
                        .items_center()
                        .border_r_1()
                        .border_color(rail.border)
                        .bg(rail.background)
                        // The entries scroll, so a long menu cannot push the button off the window.
                        .child(
                            v_flex()
                                .id("visitor-menu")
                                .w_full()
                                .flex_1()
                                .min_h_0()
                                .gap_1()
                                .items_center()
                                .overflow_y_scroll()
                                .children(entries),
                        )
                        .child(sign_in),
                )
                .child(v_flex().flex_1().min_w_0().h_full().child(screen)),
            Layout::Tabs => v_flex().size_full().child(div().w_full().flex_1().min_h_0().child(screen)).child(
                h_flex()
                    .w_full()
                    .flex_none()
                    .gap_2()
                    .p_2()
                    .items_center()
                    .border_t_1()
                    .border_color(border)
                    .bg(rail.background)
                    .child(
                        h_flex().id("visitor-menu").flex_1().min_w_0().gap_1().overflow_x_scroll().children(entries),
                    )
                    .child(sign_in),
            ),
        }
    }
}

/// A public workflow, to read. Running and editing it need a sign-in.
struct PublicWorkflowView {
    backend: Rc<dyn Backend>,
    id: i32,
    workflow: Remote<Workflow>,
    definition: Entity<TextareaState>,
}

impl PublicWorkflowView {
    fn new(backend: Rc<dyn Backend>, id: i32, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let definition = cx.new(|cx| TextareaState::new(window, cx).rows(24));
        let mut this = Self { backend, id, workflow: Remote::default(), definition };
        this.load(window, cx);
        this
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let revision = self.workflow.begin();
        let (backend, id) = (self.backend.clone(), self.id);
        cx.spawn_in(window, async move |this, cx| {
            let result = backend.workflow(id).await;
            this.update_in(cx, |this, window, cx| {
                if let Ok(workflow) = &result {
                    let text = format::pretty_json(&workflow.definition_json);
                    this.definition.update(cx, |state, cx| state.set_value(text, window, cx));
                }
                this.workflow.finish(revision, result);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }
}

impl Render for PublicWorkflowView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = self.workflow.value().map_or_else(|| "Workflow".to_owned(), |workflow| workflow.name.clone());
        let body = if let Some(workflow) = self.workflow.value() {
            let description = workflow.description.clone().filter(|text| !text.is_empty());
            v_flex()
                .gap_4()
                .when_some(description, |column, text| {
                    column.child(div().text_color(cx.theme().muted_foreground).child(text.clone()).test_text(text))
                })
                .child(Textarea::new(&self.definition).readonly(true).aria_label("Workflow definition"))
                .into_any_element()
        } else if let Some(message) = self.workflow.error() {
            parts::load_error(
                "public-workflow-error",
                message.to_owned().into(),
                cx.listener(|this, _, window, cx| this.load(window, cx)),
            )
            .into_any_element()
        } else {
            Spinner::new().into_any_element()
        };
        v_flex()
            .size_full()
            .child(parts::page_header(title, div(), cx))
            .child(v_flex().id("public-workflow-body").flex_1().min_h_0().overflow_y_scrollbar().p_6().child(body))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferrisflow_client::{ContentView, MenuItem, PublicWorkflow};

    fn item(label: &str, path: &str, position: usize) -> MenuItem {
        MenuItem {
            plugin_uid: "acme".into(),
            plugin_name: "Acme".into(),
            label: label.into(),
            path: path.into(),
            icon: None,
            position,
        }
    }

    #[test]
    fn the_public_menu_leaves_out_entries_that_lead_into_the_workspace() {
        let content = PublicContent {
            menu_items: vec![
                item("Docs", "https://example.com", 2),
                item("Board", "/plugins/acme/pages/board", 0),
                item("Runs", "/executions", 1),
            ],
            pages: vec![ContentView {
                record_id: Some(4),
                id: "about".into(),
                name: "About".into(),
                view_type: "grid".into(),
                source: "core.page".into(),
                is_default: false,
            }],
            workflows: vec![PublicWorkflow { id: 9, name: "Prices".into(), description: None }],
        };
        let places: Vec<Place> = entries_of(&content).into_iter().map(|entry| entry.place).collect();
        assert_eq!(
            places,
            [
                Place::Screen(Route::PluginPage("acme".into(), "board".into(), vec![])),
                Place::Link("https://example.com".into()),
                Place::Screen(Route::Page(4, vec![])),
                Place::Workflow(9),
            ]
        );
    }

    #[test]
    fn a_visitor_has_no_screen_that_edits() {
        assert!(can_open(&Route::PluginRecord("a".into(), "book".into(), "1".into())));
        for route in [Route::Plugins, Route::PageEdit(1), Route::WorkflowEdit(1), Route::PluginDetail("a".into())] {
            assert!(!can_open(&route), "{route:?}");
        }
    }
}
