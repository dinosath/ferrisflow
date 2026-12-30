//! Creating and editing a page or data view: a visual builder over the page document.
//!
//! The canvas shows the elements in order and the inspector edits the selected one. The
//! document is also shown as JSON, which is what the REST API stores. Edits go through
//! `fields` and `ferrisflow_client::page_document`, so both halves agree on the document.

mod canvas;
mod fields;
mod inspector;
mod view_preview;

use crate::nav::{Navigate, Route};
use crate::parts;
use ferrisflow_client::page_document::{self as pd, WorkflowChoice};
use ferrisflow_client::{
    Backend, BackendError, BackendResult, ErrorKind, ListQuery, Remote, format,
};
use fields::{Kind, PAGE};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{InputEvent, InputState, TextareaState, Textarea},
    notification::NotificationType,
    scroll::ScrollableElement as _,
    select::SelectEvent,
    skeleton::Skeleton,
    v_flex,
};
use gpui_kit::{
    AnyElement, AppContext as _, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, Styled as _, Subscription, Window, div, rems,
};
use parts::ChoiceState;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::rc::Rc;

/// The three ways the editor shows a document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    /// The canvas and the inspector, editable.
    Build,
    /// The canvas as visitors see it: buttons run workflows, nothing is edited.
    Preview,
    /// The document itself.
    Json,
}

/// What loading the editor fetched.
struct Loaded {
    doc: Value,
    content_types: Vec<Value>,
    workflows: Vec<WorkflowChoice>,
}

/// The outcome of the last button that ran a page workflow.
#[derive(Default)]
struct ActionState {
    running: bool,
    output: Option<String>,
    error: Option<String>,
}

/// The element a control belongs to, and the control's key.
type Slot = (String, String);

/// A control, with the subscription that writes its edits into the document.
struct Held<S> {
    state: S,
    /// The entries of a choice.
    entries: Vec<(String, String)>,
    _subscription: Subscription,
}

impl<S> Held<S> {
    fn new(state: S, subscription: Subscription) -> Self {
        Self { state, entries: Vec::new(), _subscription: subscription }
    }
}

pub struct PageEditor {
    backend: Rc<dyn Backend>,
    /// The stored record being edited, or `None` while creating one.
    record_id: Option<i32>,
    /// The source and id the stored page was saved with. Neither can change once saved.
    stored: Option<(String, String)>,
    status: Remote<()>,
    doc: Value,
    content_types: Vec<Value>,
    workflows: Vec<WorkflowChoice>,
    mode: Mode,
    /// Whether the page is only shown, to someone who is not signed in. The mode stays on preview.
    viewing: bool,
    /// Whether the canvas shows its grid outline while building. Kept for the editing session.
    show_grid: bool,
    /// `page`, `content`, or the id of the selected component.
    selected: String,
    saving: bool,
    json: Entity<TextareaState>,
    json_error: Option<String>,
    /// Inspector controls by element and control key. They stay when something else is selected.
    lines: HashMap<Slot, Held<Entity<InputState>>>,
    areas: HashMap<Slot, Held<Entity<TextareaState>>>,
    choices: HashMap<Slot, Held<ChoiceState>>,
    /// The search box of each list that shows one, by component id. Its text filters the preview.
    list_searches: HashMap<String, Held<Entity<InputState>>>,
    /// Records the data view shows in its preview.
    preview: Remote<Vec<Value>>,
    /// Items of each workflow-backed list, by component id.
    lists: HashMap<String, Remote<Vec<Value>>>,
    action: ActionState,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<Navigate> for PageEditor {}

/// Someone chose a blank page as the source of a new view. The page builder makes those.
pub struct BlankPage;

impl EventEmitter<BlankPage> for PageEditor {}

/// A canvas element being dragged to a new position.
#[derive(Clone)]
pub(crate) struct DraggedElement(pub String);

/// The chip that follows the pointer while an element is dragged.
pub(crate) struct DragChip(pub String);

impl Render for DragChip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_3()
            .py_1()
            .rounded_md()
            .bg(cx.theme().background)
            .border_1()
            .border_color(cx.theme().border)
            .text_sm()
            .child(self.0.clone())
    }
}

/// Fetches what the editor needs: the document, the content types and the workflows that views
/// may use. A viewer only needs the document, and the content types if they are public.
async fn load_all(backend: &dyn Backend, record_id: Option<i32>, start: Value, viewing: bool) -> BackendResult<Loaded> {
    let doc = match record_id {
        Some(record_id) => pd::normalize(backend.content_view_document(record_id).await?),
        None => start,
    };
    let registry = match backend.api_get("/api/content-type-registry").await {
        Err(_) if viewing => Value::Null,
        registry => registry?,
    };
    let content_types = registry
        .get("output")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if viewing {
        return Ok(Loaded { doc, content_types, workflows: Vec::new() });
    }
    let workflows = backend
        .list_workflows(&ListQuery { page: 1, page_size: 500, ..ListQuery::default() })
        .await?
        .items;
    Ok(Loaded { doc, content_types, workflows: pd::workflow_choices(&workflows) })
}

/// Text of a line or area control, for building one.
fn text_entity(window: &mut Window, cx: &mut Context<PageEditor>, value: &str) -> Entity<InputState> {
    let value = value.to_owned();
    cx.new(|cx| {
        let mut state = InputState::new(window, cx);
        state.set_value(value, window, cx);
        state
    })
}

fn area_entity(window: &mut Window, cx: &mut Context<PageEditor>, value: &str) -> Entity<TextareaState> {
    let value = value.to_owned();
    cx.new(|cx| {
        let mut state = TextareaState::new(window, cx).rows(6);
        state.set_value(value, window, cx);
        state
    })
}

/// Whether text is JSON, for the controls that take JSON.
pub(crate) fn is_json(text: &str) -> bool {
    serde_json::from_str::<Value>(text).is_ok()
}

impl PageEditor {
    pub fn new(backend: Rc<dyn Backend>, record_id: Option<i32>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::open(backend, record_id, None, false, window, cx)
    }

    /// A new view that starts as `doc`.
    pub fn starting_with(backend: Rc<dyn Backend>, doc: Value, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::open(backend, None, Some(doc), false, window, cx)
    }

    /// A public page as visitors see it, without anything that edits it.
    pub fn viewer(backend: Rc<dyn Backend>, record_id: i32, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::open(backend, Some(record_id), None, true, window, cx)
    }

    fn open(
        backend: Rc<dyn Backend>, record_id: Option<i32>, start: Option<Value>, viewing: bool, window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let json = cx.new(|cx| TextareaState::new(window, cx).rows(24));
        let subscriptions = vec![cx.subscribe_in(&json, window, |this, json, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::Change) {
                this.edit_json(&json.read(cx).value().to_string(), window, cx);
            }
        })];
        let mut this = Self {
            backend,
            record_id,
            stored: None,
            status: Remote::default(),
            doc: start.unwrap_or_else(pd::blank_page),
            content_types: Vec::new(),
            workflows: Vec::new(),
            mode: if viewing { Mode::Preview } else { Mode::Build },
            viewing,
            show_grid: false,
            selected: PAGE.to_owned(),
            saving: false,
            json,
            json_error: None,
            lines: HashMap::new(),
            areas: HashMap::new(),
            choices: HashMap::new(),
            list_searches: HashMap::new(),
            preview: Remote::default(),
            lists: HashMap::new(),
            action: ActionState::default(),
            _subscriptions: subscriptions,
        };
        this.load(window, cx);
        this
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let revision = self.status.begin();
        let backend = self.backend.clone();
        let (record_id, start, viewing) = (self.record_id, self.doc.clone(), self.viewing);
        cx.spawn_in(window, async move |this, cx| {
            let result = load_all(backend.as_ref(), record_id, start, viewing).await;
            this.update_in(cx, |this, window, cx| {
                match result {
                    Ok(loaded) => {
                        if this.status.finish(revision, Ok(())) {
                            this.show_loaded(loaded, window, cx);
                        }
                    }
                    Err(error) => {
                        this.status.finish(revision, Err(error));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn show_loaded(&mut self, loaded: Loaded, window: &mut Window, cx: &mut Context<Self>) {
        self.stored = self
            .record_id
            .map(|_| {
                let source = loaded.doc.get("source").and_then(Value::as_str).unwrap_or_default().to_owned();
                let id = loaded.doc.get("id").and_then(Value::as_str).unwrap_or_default().to_owned();
                (source, id)
            });
        self.doc = loaded.doc;
        self.content_types = loaded.content_types;
        self.workflows = loaded.workflows;
        self.selected = PAGE.to_owned();
        self.update_controls(window, cx);
        self.refresh_previews(cx);
    }

    /// The source and id the stored page was saved with, or the current ones while creating.
    fn is_stored(&self) -> bool {
        self.record_id.is_some()
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        cx.emit(Navigate(Route::Pages));
    }

    fn toggle_grid(&mut self, cx: &mut Context<Self>) {
        self.show_grid = !self.show_grid;
        cx.notify();
    }

    fn set_mode(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        if mode == Mode::Json {
            let text = pd::document_text(&self.doc);
            self.json.update(cx, |state, cx| state.set_value(text, window, cx));
            self.json_error = None;
        } else {
            self.refresh_previews(cx);
        }
        cx.notify();
    }

    /// Selects an element. Its controls show the element's current values.
    fn select(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode != Mode::Build || self.selected == id {
            return;
        }
        self.selected = id;
        self.update_controls(window, cx);
        cx.notify();
    }

    /// The control of the selection with this key.
    fn slot(&self, key: &str) -> Slot {
        (self.selected.clone(), key.to_owned())
    }

    /// Brings the controls of the selection up to date with the document. A control that is already
    /// there is kept, and only changes when it says something else than the document.
    fn update_controls(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let controls = fields::controls(&self.doc, &self.selected);
        let order = pd::canvas_order(&self.doc);
        let selected = self.selected.clone();
        let wanted = |slot: &Slot| {
            if slot.0 == selected {
                controls.iter().any(|control| control.key == slot.1)
            } else {
                slot.0 == PAGE || slot.0 == fields::CONTENT || order.contains(&slot.0)
            }
        };
        self.lines.retain(|slot, _| wanted(slot));
        self.areas.retain(|slot, _| wanted(slot));
        self.choices.retain(|slot, _| wanted(slot));
        for control in &controls {
            let (slot, key) = (self.slot(&control.key), control.key.clone());
            match control.kind {
                Kind::Line => {
                    let value = fields::text_value(&self.doc, &self.selected, &key);
                    if let Some(held) = self.lines.get(&slot) {
                        if held.state.read(cx).value().as_ref() != value {
                            held.state.update(cx, |state, cx| state.set_value(value, window, cx));
                        }
                        continue;
                    }
                    let state = text_entity(window, cx, &value);
                    let subscription =
                        cx.subscribe_in(&state, window, move |this, state, event: &InputEvent, window, cx| {
                            if matches!(event, InputEvent::Change) {
                                let text = state.read(cx).value().to_string();
                                this.edit_text(&key, &text, window, cx);
                            }
                        });
                    self.lines.insert(slot, Held::new(state, subscription));
                }
                Kind::Area => {
                    let value = fields::text_value(&self.doc, &self.selected, &key);
                    if let Some(held) = self.areas.get(&slot) {
                        if held.state.read(cx).value().as_ref() != value {
                            held.state.update(cx, |state, cx| state.set_value(value, window, cx));
                        }
                        continue;
                    }
                    let state = area_entity(window, cx, &value);
                    let subscription =
                        cx.subscribe_in(&state, window, move |this, state, event: &InputEvent, window, cx| {
                            if matches!(event, InputEvent::Change) {
                                let text = state.read(cx).value().to_string();
                                this.edit_text(&key, &text, window, cx);
                            }
                        });
                    self.areas.insert(slot, Held::new(state, subscription));
                }
                Kind::Choice => {
                    let entries =
                        fields::choice_options(&self.doc, &self.selected, &key, &self.content_types, &self.workflows);
                    let current = fields::choice_value(&self.doc, &self.selected, &key);
                    if let Some(held) = self.choices.get(&slot).filter(|held| held.entries == entries) {
                        if held.state.read(cx).selected_value().is_none_or(|value| *value != current) {
                            let current = SharedString::from(current);
                            held.state.update(cx, |state, cx| state.set_selected_value(&current, window, cx));
                        }
                        continue;
                    }
                    let pairs: Vec<(&str, &str)> =
                        entries.iter().map(|(value, title)| (value.as_str(), title.as_str())).collect();
                    let state = parts::choice_state(&pairs, &current, window, cx);
                    let subscription = cx.subscribe_in(
                        &state,
                        window,
                        move |this, _, event: &SelectEvent<Vec<parts::Choice>>, window, cx| {
                            if let SelectEvent::Confirm(Some(value)) = event {
                                this.edit_choice(&key, value, window, cx);
                            }
                        },
                    );
                    self.choices.insert(slot, Held { entries, ..Held::new(state, subscription) });
                }
            }
        }
        let searched: Vec<String> = order
            .into_iter()
            .filter(|id| {
                pd::component_kind_of(&self.doc, id).as_deref() == Some("list")
                    && pd::component_property(&self.doc, id, "showSearch").as_bool() == Some(true)
            })
            .collect();
        self.list_searches.retain(|id, _| searched.contains(id));
        for id in searched {
            if self.list_searches.contains_key(&id) {
                continue;
            }
            let state = text_entity(window, cx, "");
            let subscription = cx.subscribe_in(&state, window, |_, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            });
            self.list_searches.insert(id, Held::new(state, subscription));
        }
        cx.notify();
    }

    /// Writes a line or area control into the document. Typing does not touch the controls,
    /// so the field keeps its focus.
    fn edit_text(&mut self, key: &str, text: &str, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(next) = fields::write_text(&self.doc, &self.selected, key, text, self.is_stored()) else {
            return;
        };
        if next != self.doc {
            self.doc = next;
            cx.notify();
        }
    }

    fn edit_choice(&mut self, key: &str, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        if key == "source" && value == pd::PAGE_TYPE && !self.is_stored() {
            cx.emit(BlankPage);
            return;
        }
        let Some(next) = fields::write_choice(&self.doc, &self.selected, key, value, &self.content_types, &self.workflows)
        else {
            return;
        };
        if next == self.doc {
            return;
        }
        let changes_source = key == "source" || key == "workflow" || key == "visualization";
        self.doc = next;
        if changes_source {
            self.refresh_previews(cx);
        }
        // The choice that changed is inside its own event. Changing it after the event is safe.
        cx.defer_in(window, |this, window, cx| this.update_controls(window, cx));
        cx.notify();
    }

    /// Applies an edit made by a switch, button or the canvas. Their controls may change, so
    /// the inspector is brought up to date.
    fn apply(&mut self, next: Value, window: &mut Window, cx: &mut Context<Self>) {
        if next == self.doc {
            return;
        }
        self.doc = next;
        self.update_controls(window, cx);
    }

    fn edit_json(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode != Mode::Json {
            return;
        }
        match serde_json::from_str::<Value>(text) {
            Ok(mut next) if next.is_object() => {
                if let Some(record_id) = self.doc.get("recordId").cloned() {
                    next["recordId"] = record_id;
                }
                self.json_error = None;
                self.doc = next;
                self.update_controls(window, cx);
            }
            Ok(_) => self.json_error = Some("The page document must be a JSON object.".into()),
            Err(error) => self.json_error = Some(error.to_string()),
        }
        cx.notify();
    }

    /// Changes the selected element's position on the canvas, from a drag or the inspector.
    fn move_element(&mut self, id: &str, target: usize, window: &mut Window, cx: &mut Context<Self>) {
        let next = pd::move_component(self.doc.clone(), id, target);
        self.selected = id.to_owned();
        self.apply(next, window, cx);
    }

    /// Adds an element of `kind` at the end of the canvas and selects it.
    fn add_element(&mut self, kind: &str, window: &mut Window, cx: &mut Context<Self>) {
        let index = pd::canvas_order(&self.doc).len();
        let (next, id) = pd::add_component(self.doc.clone(), kind, index);
        self.selected = id;
        self.mode = Mode::Build;
        self.apply(next, window, cx);
    }

    fn remove_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.selected.clone();
        let next = pd::remove_component(self.doc.clone(), &id);
        self.selected = PAGE.to_owned();
        self.apply(next, window, cx);
    }

    /// Saves the document, creating it or replacing the stored one.
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        if let Some(message) = self.json_error.clone() {
            window.push_notification((NotificationType::Error, message), cx);
            return;
        }
        let doc = pd::normalize(self.doc.clone());
        if let Err(message) = pd::validate(&doc) {
            window.push_notification((NotificationType::Error, message), cx);
            return;
        }
        let mut saved = doc;
        if let Some(object) = saved.as_object_mut() {
            object.remove("recordId");
            object.remove("updatedAt");
        }
        let source = saved.get("source").and_then(Value::as_str).unwrap_or_default().to_owned();
        let id = saved.get("id").and_then(Value::as_str).unwrap_or_default().to_owned();
        if saved.get("name").and_then(Value::as_str).is_none_or(|name| name.trim().is_empty()) {
            window.push_notification((NotificationType::Error, "Give the page a name."), cx);
            return;
        }
        if source.is_empty() || id.is_empty() {
            window.push_notification((NotificationType::Error, "Choose a source for the page."), cx);
            return;
        }
        self.saving = true;
        cx.notify();
        let backend = self.backend.clone();
        let stored = self.stored.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = match &stored {
                Some((stored_source, stored_id)) => {
                    backend.update_content_view(stored_source, stored_id, &saved).await
                }
                None => backend.create_content_view(&source, &saved).await,
            };
            this.update_in(cx, |this, window, cx| {
                this.saving = false;
                match result {
                    // Like the web app, a saved page returns to the list whether it is new or edited.
                    Ok(()) => this.close(cx),
                    Err(error) => {
                        window.push_notification(
                            (NotificationType::Error, format!("Couldn’t save. {}", error.message())),
                            cx,
                        );
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Reloads the records the data view and the workflow-backed lists show.
    fn refresh_previews(&mut self, cx: &mut Context<Self>) {
        self.refresh_records(cx);
        self.refresh_lists(cx);
    }

    fn refresh_records(&mut self, cx: &mut Context<Self>) {
        let source = self.doc.get("source").and_then(Value::as_str).unwrap_or_default().to_owned();
        if source.is_empty() || source == pd::PAGE_TYPE {
            return;
        }
        let revision = self.preview.begin();
        let backend = self.backend.clone();
        let view_id = self.doc.get("id").and_then(Value::as_str).unwrap_or_default().to_owned();
        let has_workflow = self.doc.pointer("/workflows/dataSource/workflow").is_some();
        let page_size = self.doc.pointer("/query/pageSize").and_then(Value::as_u64).unwrap_or(20);
        let stored = self.is_stored();
        cx.spawn(async move |this, cx| {
            let result = if stored && has_workflow {
                let request = json!({
                    "filters": json!({}),
                    "sort": json!([]),
                    "page": { "size": page_size },
                });
                backend
                    .execute_content_view_workflow(&source, &view_id, "dataSource", &request)
                    .await
                    .and_then(|payload| {
                        payload
                            .pointer("/result/rows")
                            .and_then(Value::as_array)
                            .cloned()
                            .ok_or_else(|| {
                                BackendError::new(
                                    ErrorKind::Failed,
                                    "The associated workflow must map its output to a rows array.",
                                )
                            })
                    })
            } else {
                backend
                    .api_get(&format!("/api/content/{source}"))
                    .await
                    .and_then(|payload| {
                        payload.get("output").and_then(Value::as_array).cloned().ok_or_else(|| {
                            BackendError::new(ErrorKind::Failed, "Content API returned an invalid preview result")
                        })
                    })
            };
            this.update(cx, |this, cx| {
                this.preview.finish(revision, result);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Loads the items of every list whose source is a workflow. Lists need a saved page.
    fn refresh_lists(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<String> = pd::canvas_order(&self.doc)
            .into_iter()
            .filter(|id| {
                pd::component_kind_of(&self.doc, id).as_deref() == Some("list")
                    && pd::component_property(&self.doc, id, "sourceMode").as_str() == Some("workflow")
            })
            .collect();
        self.lists.retain(|id, _| ids.contains(id));
        if !self.is_stored() {
            return;
        }
        let (source, view_id) = match &self.stored {
            Some(stored) => stored.clone(),
            None => return,
        };
        for id in ids {
            let revision = self.lists.entry(id.clone()).or_default().begin();
            let items_path = pd::component_property(&self.doc, &id, "itemsPath")
                .as_str()
                .unwrap_or("items")
                .to_owned();
            let backend = self.backend.clone();
            let (source, view_id) = (source.clone(), view_id.clone());
            let slot = format!("component-{id}");
            cx.spawn(async move |this, cx| {
                let request = json!({
                    "event": { "uid": source, "filters": {}, "sort": [], "page": { "size": 50 } }
                });
                let result = backend
                    .execute_content_view_workflow(&source, &view_id, &slot, &request)
                    .await
                    .and_then(|payload| {
                        if payload.get("success").and_then(Value::as_bool) != Some(true) {
                            return Err(BackendError::new(
                                ErrorKind::Failed,
                                pd::execution_error(&payload, "List workflow did not complete successfully."),
                            ));
                        }
                        let output = payload.get("result").cloned().unwrap_or(Value::Null);
                        pd::workflow_items(&output, &items_path)
                            .map_err(|message| BackendError::new(ErrorKind::Failed, message))
                    });
                this.update(cx, |this, cx| {
                    if let Some(list) = this.lists.get_mut(&id) {
                        list.finish(revision, result);
                    }
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
        cx.notify();
    }

    /// Runs the page workflow that a button points at, with the button's JSON input.
    fn run_page_action(&mut self, event_json: &str, cx: &mut Context<Self>) {
        if self.action.running {
            return;
        }
        let event = match serde_json::from_str::<Value>(event_json) {
            Ok(event) => event,
            Err(error) => {
                self.action = ActionState { error: Some(format!("Workflow input must be valid JSON: {error}")), ..Default::default() };
                cx.notify();
                return;
            }
        };
        let Some((source, view_id)) = self.stored.clone() else {
            return;
        };
        self.action = ActionState { running: true, ..Default::default() };
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let request = json!({ "event": event });
            let result = backend
                .execute_content_view_workflow(&source, &view_id, "pageAction", &request)
                .await
                .and_then(|payload| {
                    if payload.get("success").and_then(Value::as_bool) != Some(true) {
                        return Err(BackendError::new(
                            ErrorKind::Failed,
                            pd::execution_error(&payload, "Workflow did not complete successfully."),
                        ));
                    }
                    Ok(format::pretty_json(&payload.get("result").cloned().unwrap_or(Value::Null).to_string()))
                });
            this.update(cx, |this, cx| {
                this.action = match result {
                    Ok(output) => ActionState { output: Some(output), ..Default::default() },
                    Err(error) => ActionState { error: Some(error.message().to_owned()), ..Default::default() },
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn header_actions(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let mode_button = |id: &'static str, label: &'static str, mode: Mode, cx: &mut Context<Self>| {
            let button = Button::new(id).label(label);
            let button = if self.mode == mode { button.primary() } else { button.ghost() };
            button.on_click(cx.listener(move |this, _, window, cx| this.set_mode(mode, window, cx)))
        };
        h_flex()
            .gap_2()
            .child(
                Button::new("close-page")
                    .ghost()
                    .icon(IconName::ArrowLeft)
                    .label("Pages")
                    .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
            )
            .child(mode_button("page-mode-build", "Build", Mode::Build, cx))
            .child(mode_button("page-mode-preview", "Preview", Mode::Preview, cx))
            .child(mode_button("page-mode-json", "JSON", Mode::Json, cx))
            .child(
                Button::new("save-page")
                    .primary()
                    .label("Save")
                    .loading(self.saving)
                    .disabled(self.saving || self.status.value().is_none())
                    .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
            )
    }

    fn json_body(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        v_flex()
            .gap_2()
            .child(
                div()
                    .font_family(cx.theme().mono_font_family.clone())
                    .child(Textarea::new(&self.json).aria_label("Page document")),
            )
            .when_some(self.json_error.clone(), |column, message| {
                column.child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().danger)
                        .child(format!("Not saved yet. {message}")),
                )
            })
    }
}

impl Render for PageEditor {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = match self.doc.get("name").and_then(Value::as_str) {
            Some(name) if self.viewing => SharedString::from(name.to_owned()),
            _ if self.record_id.is_some() => "Edit page".into(),
            _ => "New page".into(),
        };
        let body: AnyElement = if self.status.is_first_load() {
            v_flex()
                .gap_2()
                .child(Skeleton::new().h_16().w_full())
                .child(Skeleton::new().h_64().w_full())
                .into_any_element()
        } else if let (Some(message), None) = (self.status.error(), self.status.value()) {
            parts::load_error(
                "page-error",
                SharedString::from(message.to_owned()),
                cx.listener(|this, _, window, cx| this.load(window, cx)),
            )
            .into_any_element()
        } else {
            match self.mode {
                Mode::Json => self.json_body(cx).into_any_element(),
                Mode::Preview | Mode::Build => self.workspace(cx).into_any_element(),
            }
        };
        let actions = if self.viewing { div().into_any_element() } else { self.header_actions(cx).into_any_element() };
        v_flex()
            .size_full()
            .child(parts::page_header(title, actions, cx))
            .child(
                v_flex()
                    .id("page-editor-body")
                    .flex_1()
                    .min_h_0()
                    .when(self.mode == Mode::Json, |body| body.p_6())
                    .overflow_y_scrollbar()
                    .child(body),
            )
    }
}

impl PageEditor {
    /// The canvas, with the inspector beside it while building.
    fn workspace(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let building = self.mode == Mode::Build;
        let canvas = v_flex()
            .id("page-canvas")
            .flex_1()
            .min_w_0()
            .p_6()
            .overflow_y_scrollbar()
            .child(self.canvas(cx));
        let mut row = h_flex().size_full().items_start().child(canvas);
        if building {
            row = row.child(
                v_flex()
                    .id("page-inspector")
                    .w(rems(21.))
                    .h_full()
                    .p_4()
                    .gap_3()
                    .border_l_1()
                    .border_color(cx.theme().border)
                    .overflow_y_scrollbar()
                    .child(self.inspector(cx)),
            );
        }
        row
    }
}

/// Drop-down options as owned pairs, for tests of the editor's wiring.
#[cfg(test)]
fn options_for(doc: &Value, key: &str) -> Vec<(String, String)> {
    fields::choice_options(doc, PAGE, key, &[], &[])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_offers_its_blank_source_first() {
        let options = options_for(&pd::blank_page(), "source");
        assert_eq!(options[0].0, pd::PAGE_TYPE);
    }

    #[test]
    fn json_detection_accepts_only_json() {
        assert!(is_json("{\"a\": 1}"));
        assert!(!is_json("{oops"));
    }
}
