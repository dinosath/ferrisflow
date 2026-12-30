//! Building a page: layers and components on the left, the page in the middle, settings on the right.
//!
//! [`store::DocumentStore`] has the page and its history. The panels are entities of their own that
//! listen to it, so an edit redraws only what shows the edited part.

mod canvas;
mod drag;
mod inspector;
mod navigator;
mod screen;
mod store;
#[cfg(test)]
mod tests;

pub use screen::PageEditing;

use crate::nav::{Navigate, Route};
use crate::page_host::Catalogue;
use crate::{page_screen, parts};
use canvas::CanvasView;
use drag::DropTarget;
use ferrisflow_client::page_document as pd;
use ferrisflow_client::page_inspector::Subject;
use ferrisflow_client::{Backend, page_migration};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{InputEvent, Textarea, TextareaState},
    notification::NotificationType,
    resizable::{ResizableState, h_resizable, resizable_panel},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Action, AnyElement, App, AppContext as _, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, KeyBinding, ParentElement as _, Pixels, Render, SharedString, Styled as _,
    Subscription, Task, Window, div,
};
use gpui_kit_json::{Breakpoint, NodeId, PageDocument, WidgetRegistry};
use inspector::InspectorPanel;
use navigator::NavigatorPanel;
use serde_json::Value;
use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;
use store::{DocumentStore, StoreEvent};

#[derive(Clone, PartialEq, Eq, Action)]
pub struct Undo;
#[derive(Clone, PartialEq, Eq, Action)]
pub struct Redo;
#[derive(Clone, PartialEq, Eq, Action)]
pub struct RemoveNode;
#[derive(Clone, PartialEq, Eq, Action)]
pub struct DuplicateNode;
#[derive(Clone, PartialEq, Eq, Action)]
pub struct CopyNode;
#[derive(Clone, PartialEq, Eq, Action)]
pub struct CopyStyle;
#[derive(Clone, PartialEq, Eq, Action)]
pub struct PasteNode;
#[derive(Clone, PartialEq, Eq, Action)]
pub struct MoveNodeUp;
#[derive(Clone, PartialEq, Eq, Action)]
pub struct MoveNodeDown;

/// The key context of the page builder. Text fields in it handle their own editing keys first.
const CONTEXT: &str = "PageBuilder";

pub fn bind_keys(cx: &mut App) {
    // The browser does not say here which system it is on, so both modifiers are bound everywhere.
    let context = Some(CONTEXT);
    cx.bind_keys([
        KeyBinding::new("ctrl-z", Undo, context),
        KeyBinding::new("cmd-z", Undo, context),
        KeyBinding::new("ctrl-shift-z", Redo, context),
        KeyBinding::new("cmd-shift-z", Redo, context),
        KeyBinding::new("delete", RemoveNode, context),
        KeyBinding::new("backspace", RemoveNode, context),
        KeyBinding::new("ctrl-d", DuplicateNode, context),
        KeyBinding::new("cmd-d", DuplicateNode, context),
        KeyBinding::new("ctrl-c", CopyNode, context),
        KeyBinding::new("cmd-c", CopyNode, context),
        KeyBinding::new("ctrl-alt-c", CopyStyle, context),
        KeyBinding::new("cmd-alt-c", CopyStyle, context),
        KeyBinding::new("ctrl-v", PasteNode, context),
        KeyBinding::new("cmd-v", PasteNode, context),
        KeyBinding::new("alt-up", MoveNodeUp, context),
        KeyBinding::new("alt-down", MoveNodeDown, context),
    ]);
}

/// What the panels offer to choose from. It loads beside the page, which does not wait for it.
pub struct Resources {
    pub catalogue: Rc<Catalogue>,
    pub widgets: Rc<WidgetRegistry>,
}

impl Resources {
    pub fn new(backend: Rc<dyn Backend>, cx: &mut Context<Self>) -> Self {
        let this = Self { catalogue: Catalogue::new(backend.clone()), widgets: Rc::default() };
        let catalogue = this.catalogue.clone();
        cx.spawn(async move |this, cx| {
            if catalogue.load().await.is_ok() {
                this.update(cx, |_, cx| cx.notify()).ok();
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let widgets = page_screen::widgets(&*backend).await;
            if !widgets.is_empty() {
                this.update(cx, |this, cx| {
                    this.widgets = Rc::new(widgets);
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
        this
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Build,
    /// The page as people see it: its buttons run workflows.
    Preview,
    Json,
}

/// The part of the builder a narrow window shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Panel {
    Layers,
    Page,
    Settings,
}

/// A window narrower than this shows one panel at a time.
const ONE_PANEL: f32 = 62.;
/// How wide the panels at the sides are at first, and how far they can be dragged, in rems.
const LAYERS: (f32, Range<f32>) = (15., 12.5..25.);
const SETTINGS: (f32, Range<f32>) = (18.75, 16.25..30.);
/// How long to wait for more typing before the page's JSON is read.
const READ_JSON: Duration = Duration::from_millis(300);

/// How the room is shared between the panels. The panels are measured in pixels, so when the size of the
/// text changes they are laid out again, each at the width in rems it had.
struct Sides {
    state: Entity<ResizableState>,
    rem: Pixels,
    layers: f32,
    settings: f32,
}

impl Sides {
    fn new(window: &Window, cx: &mut App) -> Self {
        Self { state: cx.new(|_| ResizableState::default()), rem: window.rem_size(), layers: LAYERS.0, settings: SETTINGS.0 }
    }

    fn follow_rem(&mut self, rem: Pixels, cx: &mut App) {
        if self.rem == rem {
            return;
        }
        if let [layers, _, settings] = self.state.read(cx).sizes()[..] {
            (self.layers, self.settings) = (layers / self.rem, settings / self.rem);
        }
        self.rem = rem;
        self.state = cx.new(|_| ResizableState::default());
    }
}

pub struct PageBuilder {
    backend: Rc<dyn Backend>,
    /// The source and id the page was saved with. Neither changes after that.
    stored: Option<(String, String)>,
    store: Entity<DocumentStore>,
    resources: Entity<Resources>,
    navigator: Entity<NavigatorPanel>,
    canvas: Entity<CanvasView>,
    inspector: Entity<InspectorPanel>,
    json: Entity<TextareaState>,
    json_error: Option<SharedString>,
    reading: Option<Task<()>>,
    mode: Mode,
    panel: Panel,
    sides: Sides,
    saving: bool,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<Navigate> for PageBuilder {}

impl Focusable for PageBuilder {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Reads the JSON someone wrote. Parts that do not fit together yet are kept, so they can be fixed here.
fn read_draft(text: &str) -> Result<PageDocument, String> {
    let value: Value = serde_json::from_str(text).map_err(|error| error.to_string())?;
    if PageDocument::is_page(&value) {
        PageDocument::draft(value).map_err(|error| error.to_string())
    } else {
        page_migration::read_page(value).map_err(|error| error.to_string())
    }
}

impl PageBuilder {
    pub fn new(
        backend: Rc<dyn Backend>, page: PageDocument, stored: Option<(String, String)>, resources: Entity<Resources>,
        window: &mut Window, cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        let store = cx.new(|_| DocumentStore::new(page));
        let target = cx.new(|_| DropTarget::default());
        let navigator =
            cx.new(|cx| NavigatorPanel::new(store.clone(), resources.clone(), target.clone(), window, cx));
        let builder = cx.weak_entity();
        let go: Rc<dyn Fn(Route, &mut App)> = Rc::new(move |route, cx| {
            builder.update(cx, |_, cx| cx.emit(Navigate(route))).ok();
        });
        let canvas = cx.new(|cx| {
            CanvasView::new(
                backend.clone(), store.clone(), resources.clone(), target, focus.clone(), go, window, cx,
            )
        });
        let data = canvas.read(cx).page().read(cx).data().clone();
        let inspector =
            cx.new(|cx| InspectorPanel::new(store.clone(), resources.clone(), data, stored.is_some(), window, cx));
        let json = cx.new(|cx| TextareaState::new(window, cx).rows(24));
        let subscriptions = vec![
            // The header shows whether there is something to undo.
            cx.subscribe(&store, |_, _, event: &StoreEvent, cx| {
                if *event == StoreEvent::Page {
                    cx.notify();
                }
            }),
            cx.subscribe_in(&json, window, |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::Change) && this.mode == Mode::Json {
                    this.reading = Some(cx.spawn_in(window, async move |this, cx| {
                        cx.background_executor().timer(READ_JSON).await;
                        this.update(cx, |this, cx| this.read_json(cx)).ok();
                    }));
                }
            }),
        ];
        window.focus(&focus, cx);
        Self {
            backend,
            stored,
            store,
            resources,
            navigator,
            canvas,
            inspector,
            json,
            json_error: None,
            reading: None,
            mode: Mode::Build,
            panel: Panel::Page,
            sides: Sides::new(window, cx),
            saving: false,
            focus,
            _subscriptions: subscriptions,
        }
    }

    /// Takes the JSON someone wrote into the page.
    fn read_json(&mut self, cx: &mut Context<Self>) {
        self.reading = None;
        let text = self.json.read(cx).value().to_string();
        match read_draft(&text) {
            Ok(mut page) => {
                self.json_error = None;
                // A stored page keeps its address, which other things may link to.
                let now = self.store.read(cx).page().clone();
                for key in ["source", "recordId"] {
                    if let (true, Some(value)) = (self.stored.is_some(), now.host.get(key)) {
                        page.host.insert(key.into(), value.clone());
                    }
                }
                if self.stored.is_some() {
                    page.id = now.id.clone();
                }
                self.store.update(cx, |store, cx| store.replace(page, cx));
            }
            Err(error) => self.json_error = Some(error.into()),
        }
        cx.notify();
    }

    fn set_mode(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode == mode {
            return;
        }
        if self.reading.is_some() {
            self.read_json(cx);
        }
        // Leaving would throw away what was written.
        if let Some(error) = &self.json_error {
            window.push_notification((NotificationType::Error, format!("Correct the JSON first. {error}")), cx);
            return;
        }
        self.mode = mode;
        if mode == Mode::Json {
            let text = serde_json::to_string_pretty(&self.store.read(cx).page().to_json()).unwrap_or_default();
            self.json.update(cx, |json, cx| json.set_value(text, window, cx));
        }
        self.canvas.update(cx, |canvas, cx| canvas.set_building(mode == Mode::Build, cx));
        cx.notify();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        if self.reading.is_some() {
            self.read_json(cx);
        }
        let page = self.store.read(cx).page().clone();
        let problem = if let Some(error) = &self.json_error {
            Some(error.to_string())
        } else if page.name.trim().is_empty() {
            self.store.update(cx, |store, cx| store.select(Subject::Page, cx));
            Some("Give the page a name.".to_owned())
        } else {
            page.issues().into_iter().next().map(|issue| {
                let subject = issue.node.map_or(Subject::Page, Subject::Node);
                self.store.update(cx, |store, cx| store.select(subject, cx));
                issue.message
            })
        };
        if let Some(problem) = problem {
            window.push_notification((NotificationType::Error, problem), cx);
            return;
        }
        let mut doc = page.to_json();
        if let Some(map) = doc.as_object_mut() {
            map.remove("recordId");
            map.remove("updatedAt");
            map.entry("source").or_insert_with(|| pd::PAGE_TYPE.into());
        }
        self.saving = true;
        cx.notify();
        let (backend, stored) = (self.backend.clone(), self.stored.clone());
        cx.spawn_in(window, async move |this, cx| {
            let result = match &stored {
                Some((source, id)) => backend.update_content_view(source, id, &doc).await,
                None => {
                    let source = doc["source"].as_str().unwrap_or(pd::PAGE_TYPE).to_owned();
                    backend.create_content_view(&source, &doc).await
                }
            };
            this.update_in(cx, |this, window, cx| {
                this.saving = false;
                match result {
                    Ok(()) => cx.emit(Navigate(Route::Pages)),
                    Err(error) => window.push_notification(
                        (NotificationType::Error, format!("Couldn’t save. {}", error.message())),
                        cx,
                    ),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Shows the page as Rust code, to copy into an app of one's own.
    fn export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let page = self.store.read(cx).drawn(&self.resources.read(cx).widgets);
        if let Some(issue) = page.issues().into_iter().next() {
            window.push_notification((NotificationType::Error, format!("Fix this first. {}", issue.message)), cx);
            return;
        }
        let code = SharedString::from(gpui_kit_json::export::rust(&page));
        let state = cx.new(|cx| {
            let mut state = TextareaState::new(window, cx).rows(20);
            state.set_value(code.clone(), window, cx);
            state
        });
        window.open_dialog(cx, move |dialog, window, cx| {
            let (copied, width) = (code.clone(), window.rem_size() * 52.);
            dialog.title("Rust code").w(width).child(
                v_flex()
                    .gap_3()
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child("The page as a GPUI Kit view. Add it to an app that uses the gpui-kit crate."),
                    )
                    .child(
                        div()
                            .font_family(cx.theme().mono_font_family.clone())
                            .child(Textarea::new(&state).disabled(true).aria_label("Exported Rust code")),
                    )
                    .child(h_flex().justify_end().child(
                        Button::new("copy-rust").primary().icon(IconName::Copy).label("Copy code").on_click(
                            move |_, window, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copied.to_string()));
                                window.push_notification((NotificationType::Success, "Copied the code."), cx);
                            },
                        ),
                    )),
            )
        });
    }

    /// Runs a command on the selected node, while building.
    fn on_node(&mut self, cx: &mut Context<Self>, run: impl FnOnce(&mut DocumentStore, &NodeId, &mut Context<DocumentStore>)) {
        if self.mode != Mode::Build {
            return;
        }
        self.store.update(cx, |store, cx| {
            let id = match store.selected() {
                Subject::Node(id) => id.clone(),
                Subject::Page => store.page().root.id.clone(),
            };
            run(store, &id, cx);
        });
    }

    fn go_back(&mut self, cx: &mut Context<Self>) {
        if self.mode != Mode::Json {
            self.store.update(cx, |store, cx| store.undo(cx));
        }
    }

    fn go_forward(&mut self, cx: &mut Context<Self>) {
        if self.mode != Mode::Json {
            self.store.update(cx, |store, cx| store.redo(cx));
        }
    }

    fn step(&mut self, id: &NodeId, down: bool, cx: &mut Context<Self>) {
        self.store.update(cx, |store, cx| {
            if let Some(place) = store.neighbour_place(id, down) {
                store.move_node(id, &place, cx);
            }
        });
    }

    fn step_selected(&mut self, down: bool, cx: &mut Context<Self>) {
        if let (Mode::Build, Subject::Node(id)) = (self.mode, self.store.read(cx).selected().clone()) {
            self.step(&id, down, cx);
        }
    }

    fn header(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let mode = |id: &'static str, label: &'static str, mode: Mode, cx: &mut Context<Self>| {
            Button::new(id)
                .ghost()
                .label(label)
                .selected(self.mode == mode)
                .on_click(cx.listener(move |this, _, window, cx| this.set_mode(mode, window, cx)))
        };
        let shown = self.canvas.read(cx).size();
        let size = |id: &'static str, symbol: &'static str, label: &'static str, size: Breakpoint, cx: &mut Context<Self>| {
            Button::new(id)
                .ghost()
                .icon(navigator::icon(symbol))
                .tooltip(label)
                .selected(shown == size)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.canvas.update(cx, |canvas, cx| canvas.set_size(size, cx));
                    cx.notify();
                }))
        };
        let store = self.store.read(cx);
        let (can_undo, can_redo) = (store.can_undo(), store.can_redo());
        // The JSON text has its own undo.
        let writing = self.mode == Mode::Json;
        h_flex()
            .gap_4()
            .flex_wrap()
            .child(
                Button::new("close-page")
                    .ghost()
                    .icon(IconName::ArrowLeft)
                    .label("Pages")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Navigate(Route::Pages)))),
            )
            .when(self.mode != Mode::Json, |row| {
                row.child(
                    h_flex()
                        .gap_1()
                        .child(size("size-compact", "smartphone", "Compact width", Breakpoint::Compact, cx))
                        .child(size("size-medium", "tablet", "Medium width", Breakpoint::Medium, cx))
                        .child(size("size-expanded", "monitor", "Full width", Breakpoint::Expanded, cx)),
                )
            })
            .child(
                h_flex()
                    .gap_1()
                    .child(
                        Button::new("undo").ghost().icon(IconName::Undo).tooltip("Undo").disabled(!can_undo || writing).on_click(
                            cx.listener(|this, _, _, cx| this.go_back(cx)),
                        ),
                    )
                    .child(
                        Button::new("redo").ghost().icon(IconName::Redo).tooltip("Redo").disabled(!can_redo || writing).on_click(
                            cx.listener(|this, _, _, cx| this.go_forward(cx)),
                        ),
                    ),
            )
            .child(
                h_flex()
                    .gap_1()
                    .child(mode("page-mode-build", "Build", Mode::Build, cx))
                    .child(mode("page-mode-preview", "Preview", Mode::Preview, cx))
                    .child(mode("page-mode-json", "JSON", Mode::Json, cx)),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("export-rust")
                            .outline()
                            .label("Export Rust…")
                            .on_click(cx.listener(|this, _, window, cx| this.export(window, cx))),
                    )
                    .child(
                        Button::new("save-page")
                            .primary()
                            .label("Save")
                            .loading(self.saving)
                            .disabled(self.saving)
                            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                    ),
            )
    }

    fn json_body(&self, cx: &mut Context<Self>) -> AnyElement {
        v_flex()
            .size_full()
            .p_4()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .font_family(cx.theme().mono_font_family.clone())
                    .child(Textarea::new(&self.json).h_full().aria_label("Page document")),
            )
            .children(self.json_error.clone().map(|message| {
                div().text_sm().text_color(cx.theme().danger).child(format!("The page has not changed yet. {message}"))
            }))
            .into_any_element()
    }

    fn workspace(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        if self.mode == Mode::Preview {
            return self.canvas.clone().into_any_element();
        }
        if window.viewport_size().width < window.rem_size() * ONE_PANEL {
            let choose = |id: &'static str, label: &'static str, panel: Panel, cx: &mut Context<Self>| {
                Button::new(id).ghost().small().label(label).selected(self.panel == panel).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.panel = panel;
                        cx.notify();
                    },
                ))
            };
            return v_flex()
                .size_full()
                .child(
                    h_flex()
                        .p_2()
                        .gap_1()
                        .border_b_1()
                        .border_color(cx.theme().border)
                        .child(choose("panel-layers", "Layers and components", Panel::Layers, cx))
                        .child(choose("panel-page", "Page", Panel::Page, cx))
                        .child(choose("panel-settings", "Settings", Panel::Settings, cx)),
                )
                .child(div().flex_1().min_h_0().map(|body| match self.panel {
                    Panel::Layers => body.child(self.navigator.clone()),
                    Panel::Page => body.child(self.canvas.clone()),
                    Panel::Settings => body.child(self.inspector.clone()),
                }))
                .into_any_element();
        }
        let rem = window.rem_size();
        self.sides.follow_rem(rem, cx);
        let side = |width: f32, range: &Range<f32>| {
            resizable_panel().size(rem * width).size_range(rem * range.start..rem * range.end)
        };
        h_resizable("page-builder-panels")
            .with_state(&self.sides.state)
            .child(side(self.sides.layers, &LAYERS.1).child(self.navigator.clone()))
            .child(resizable_panel().child(self.canvas.clone()))
            .child(side(self.sides.settings, &SETTINGS.1).child(self.inspector.clone()))
            .into_any_element()
    }
}

impl Render for PageBuilder {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = if self.stored.is_some() { "Edit page" } else { "New page" };
        let body = if self.mode == Mode::Json { self.json_body(cx) } else { self.workspace(window, cx) };
        v_flex()
            .size_full()
            .key_context(CONTEXT)
            .on_action(cx.listener(|this, _: &Undo, _, cx| this.go_back(cx)))
            .on_action(cx.listener(|this, _: &Redo, _, cx| this.go_forward(cx)))
            .on_action(cx.listener(|this, _: &RemoveNode, window, cx| {
                // A key pressed on a setting is not about the component.
                if this.inspector.focus_handle(cx).contains_focused(window, cx) {
                    cx.propagate();
                } else {
                    this.on_node(cx, |store, id, cx| store.remove(id, cx));
                }
            }))
            .on_action(cx.listener(|this, _: &DuplicateNode, _, cx| {
                this.on_node(cx, |store, id, cx| store.duplicate(id, cx));
            }))
            .on_action(cx.listener(|this, _: &CopyNode, _, cx| {
                this.on_node(cx, |store, id, cx| store.copy(id, false, cx));
            }))
            .on_action(cx.listener(|this, _: &CopyStyle, _, cx| {
                this.on_node(cx, |store, id, cx| store.copy(id, true, cx));
            }))
            .on_action(cx.listener(|this, _: &PasteNode, _, cx| this.on_node(cx, |store, id, cx| store.paste(id, cx))))
            .on_action(cx.listener(|this, _: &MoveNodeUp, _, cx| this.step_selected(false, cx)))
            .on_action(cx.listener(|this, _: &MoveNodeDown, _, cx| this.step_selected(true, cx)))
            .child(parts::page_header(title, self.header(cx), cx))
            .child(div().flex_1().min_h_0().child(body))
    }
}
