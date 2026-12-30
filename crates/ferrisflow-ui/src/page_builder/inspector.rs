//! The right panel: the settings of what is selected. What they are comes from
//! `ferrisflow_client::page_inspector`; this keeps one control for each and shows them.

use super::Resources;
use super::navigator::{icon, node_menu};
use super::store::{DocumentStore, StoreEvent};
use crate::parts::{self, ChoiceState};
use ferrisflow_client::WorkflowSummary;
use ferrisflow_client::page_inspector::{self as inspect, Control, Offers, Row, Subject, Tab as Section};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
    menu::{DropdownMenu as _, PopupMenuItem},
    scroll::ScrollableElement as _,
    select::{Select, SelectEvent},
    switch::Switch,
    tab::{Tab, TabBar},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, Focusable, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, Window, div,
};
use gpui_kit_json::render::{PageDataStore, SourceChanged};
use gpui_kit_json::{PageDocument, WidgetRegistry};
use serde_json::Value;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

enum Field {
    Line(Entity<InputState>),
    Area(Entity<TextareaState>),
    Choice(ChoiceState, Vec<(String, String)>),
}

/// The control of one setting. It stays for as long as its node does, so what is typed, the cursor and
/// the scroll position survive selecting something else.
struct Held {
    field: Field,
    /// The text the page had for the setting when the control last agreed with it.
    text: String,
    _subscription: Subscription,
}

type Key = (Subject, String);

/// What the rows were worked out from. While it stays the same, so do they.
struct Shown {
    subject: Subject,
    section: Section,
    page: Arc<PageDocument>,
    workflows: Rc<Vec<WorkflowSummary>>,
    widgets: Rc<WidgetRegistry>,
    /// The data the settings take their fields from.
    samples: Vec<Option<Arc<Value>>>,
}

impl Shown {
    fn is_like(&self, now: &Self) -> bool {
        let same = |a: &Option<Arc<Value>>, b: &Option<Arc<Value>>| match (a, b) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        self.subject == now.subject
            && self.section == now.section
            && Rc::ptr_eq(&self.workflows, &now.workflows)
            && Rc::ptr_eq(&self.widgets, &now.widgets)
            && self.samples.len() == now.samples.len()
            && self.samples.iter().zip(&now.samples).all(|(a, b)| same(a, b))
            && (Arc::ptr_eq(&self.page, &now.page) || inspect::same_settings(&self.page, &now.page, &self.subject))
    }
}

pub struct InspectorPanel {
    store: Entity<DocumentStore>,
    resources: Entity<Resources>,
    /// What the page on the canvas has loaded.
    data: Entity<PageDataStore>,
    stored: bool,
    node_tab: Section,
    page_tab: Section,
    shown: Option<Shown>,
    rows: Vec<Row>,
    /// The JSON the rows point into.
    json: Value,
    held: HashMap<Key, Held>,
    /// Why what was typed cannot be used, by setting.
    problems: HashMap<Key, SharedString>,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for InspectorPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl InspectorPanel {
    pub fn new(
        store: Entity<DocumentStore>, resources: Entity<Resources>, data: Entity<PageDataStore>, stored: bool,
        window: &mut Window, cx: &mut Context<Self>,
    ) -> Self {
        let subscriptions = vec![
            cx.subscribe_in(&store, window, |this, _, _: &StoreEvent, window, cx| this.refresh(window, cx)),
            cx.observe_in(&resources, window, |this, _, window, cx| this.refresh(window, cx)),
            cx.subscribe_in(&data, window, |this, _, _: &SourceChanged, window, cx| this.refresh(window, cx)),
        ];
        let mut this = Self {
            store,
            resources,
            data,
            stored,
            node_tab: Section::Content,
            page_tab: Section::Page,
            shown: None,
            rows: Vec::new(),
            json: Value::Null,
            held: HashMap::new(),
            problems: HashMap::new(),
            focus: cx.focus_handle(),
            _subscriptions: subscriptions,
        };
        this.refresh(window, cx);
        this
    }

    fn subject(&self, cx: &Context<Self>) -> Subject {
        self.store.read(cx).selected().clone()
    }

    fn section(&self, subject: &Subject) -> Section {
        if *subject == Subject::Page { self.page_tab } else { self.node_tab }
    }

    /// Works out the rows for the selection, and brings their controls up to date. Controls that
    /// already say what the page says are left alone, and nothing happens at all when what changed is
    /// not about the selection.
    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let subject = self.subject(cx);
        let page = self.store.read(cx).page().clone();
        let resources = self.resources.read(cx);
        let loaded = self.data.read(cx).values();
        let samples = inspect::sources_of(&page, &subject).into_iter().map(|source| loaded.get(source).cloned()).collect();
        let now = Shown {
            section: self.section(&subject),
            workflows: resources.catalogue.known(),
            widgets: resources.widgets.clone(),
            subject: subject.clone(),
            page: page.clone(),
            samples,
        };
        let store = self.store.read(cx);
        let kept = |key: &Key| match &key.0 {
            Subject::Node(id) => store.has(id),
            Subject::Page => true,
        };
        self.held.retain(|key, _| kept(key));
        self.problems.retain(|key, _| kept(key));
        if self.shown.as_ref().is_some_and(|shown| shown.is_like(&now)) {
            self.shown = Some(now);
            return;
        }
        let offers = Offers { workflows: &now.workflows, samples: Some(loaded), widgets: Some(&now.widgets) };
        self.rows = inspect::rows(&page, &subject, now.section, offers);
        self.json = inspect::settings(&page, &subject).unwrap_or_default();
        self.shown = Some(now);
        for row in std::mem::take(&mut self.rows) {
            if let Row::Setting { key, control, .. } = &row {
                if !matches!(control, Control::Toggle | Control::Member(_)) {
                    self.place(&subject, key, control, window, cx);
                }
            }
            self.rows.push(row);
        }
        cx.notify();
    }

    fn place(&mut self, subject: &Subject, key: &str, control: &Control, window: &mut Window, cx: &mut Context<Self>) {
        let text = inspect::read(&self.json, key, control);
        let at = (subject.clone(), key.to_owned());
        let entries = if control.is_typed() { Vec::new() } else { inspect::choices(control) };
        if let Some(held) = self.held.get_mut(&at) {
            let same_kind = match &held.field {
                Field::Line(_) => control.is_typed() && !matches!(control, Control::Area | Control::Json),
                Field::Area(_) => matches!(control, Control::Area | Control::Json),
                Field::Choice(_, known) => *known == entries,
            };
            if same_kind {
                if held.text != text {
                    match &held.field {
                        Field::Line(state) => state.update(cx, |state, cx| state.set_value(text.clone(), window, cx)),
                        Field::Area(state) => state.update(cx, |state, cx| state.set_value(text.clone(), window, cx)),
                        Field::Choice(state, _) => {
                            let value = SharedString::from(text.clone());
                            state.update(cx, |state, cx| state.set_selected_value(&value, window, cx));
                        }
                    }
                    held.text = text;
                    self.problems.remove(&at);
                }
                return;
            }
        }
        let (field, subscription) = match control {
            Control::Area | Control::Json => {
                let state = cx.new(|cx| {
                    let mut state = TextareaState::new(window, cx).rows(4);
                    state.set_value(text.clone(), window, cx);
                    state
                });
                let (at, control) = (at.clone(), control.clone());
                let subscription = cx.subscribe_in(&state, window, move |this, state, event: &InputEvent, _, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.typed(&at, &control, state.read(cx).value().to_string(), cx);
                    }
                });
                (Field::Area(state), subscription)
            }
            control if control.is_typed() => {
                let state = cx.new(|cx| {
                    let mut state = InputState::new(window, cx);
                    state.set_value(text.clone(), window, cx);
                    state
                });
                let (at, control) = (at.clone(), control.clone());
                let subscription = cx.subscribe_in(&state, window, move |this, state, event: &InputEvent, _, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.typed(&at, &control, state.read(cx).value().to_string(), cx);
                    }
                });
                (Field::Line(state), subscription)
            }
            control => {
                let pairs: Vec<(&str, &str)> = entries.iter().map(|(value, title)| (value.as_str(), title.as_str())).collect();
                let state = parts::choice_state(&pairs, &text, window, cx);
                let (at, control) = (at.clone(), control.clone());
                let subscription =
                    cx.subscribe_in(&state, window, move |this, _, event: &SelectEvent<Vec<parts::Choice>>, _, cx| {
                        if let SelectEvent::Confirm(Some(value)) = event {
                            this.chosen(&at, &control, value, cx);
                        }
                    });
                (Field::Choice(state, entries), subscription)
            }
        };
        self.held.insert(at, Held { field, text, _subscription: subscription });
    }

    /// Takes what is in a typed control into the page.
    fn typed(&mut self, at: &Key, control: &Control, text: String, cx: &mut Context<Self>) {
        let (subject, key) = at;
        let names_page = key == "/name" && *subject == Subject::Page && !self.stored;
        let result = self.store.update(cx, |store, cx| {
            store.type_into(key, cx, |page, _| {
                inspect::write(page, subject, key, control, &text)?;
                if names_page {
                    page.id = inspect::page_id(&text).into();
                }
                Ok::<_, String>(())
            })
        });
        match result {
            Ok(()) => {
                // The control already shows this, however the page writes it down.
                let page = self.store.read(cx).page();
                let now = inspect::settings(page, subject).map(|json| inspect::read(&json, key, control));
                if let (Some(held), Some(now)) = (self.held.get_mut(at), now) {
                    held.text = now;
                }
                self.problems.remove(at);
            }
            Err(problem) => {
                self.problems.insert(at.clone(), problem.into());
            }
        }
        cx.notify();
    }

    fn chosen(&mut self, at: &Key, control: &Control, text: &str, cx: &mut Context<Self>) {
        let (subject, key) = at;
        if let Some(held) = self.held.get_mut(at) {
            held.text = text.to_owned();
        }
        self.edit(at, cx, |page| inspect::write(page, subject, key, control, text));
    }

    fn edit(
        &mut self, at: &Key, cx: &mut Context<Self>,
        edit: impl FnOnce(&mut PageDocument) -> Result<(), String>,
    ) {
        match self.store.update(cx, |store, cx| store.edit(cx, |page, _| edit(page))) {
            Ok(()) => {
                self.problems.remove(at);
            }
            Err(problem) => {
                self.problems.insert(at.clone(), problem.into());
            }
        }
        cx.notify();
    }

    fn field(&self, subject: &Subject, key: &str, label: &str, control: &Control, cx: &mut Context<Self>) -> AnyElement {
        let at = (subject.clone(), key.to_owned());
        let muted = cx.theme().muted_foreground;
        let problem = self.problems.get(&at).cloned();
        let id = SharedString::from(key.to_owned());
        let label = SharedString::from(label.to_owned());
        let field = match control {
            Control::Toggle | Control::Member(_) => {
                let on = inspect::read(&self.json, key, control) == "true";
                // Two switches may belong to the same list, so the label is part of the id.
                let switch = Switch::new(SharedString::from(format!("{key}-{label}")))
                    .checked(on)
                    .accessibility_label(label.clone())
                    .on_change(cx.listener({
                        let (at, control) = (at, control.clone());
                        move |this, on: &bool, _, cx| {
                            let (subject, key) = &at;
                            this.edit(&at, cx, |page| inspect::write(page, subject, key, &control, &on.to_string()));
                        }
                    }));
                h_flex().w_full().gap_2().justify_between().child(div().min_w_0().text_sm().child(label)).child(switch)
            }
            control => {
                let Some(held) = self.held.get(&at) else { return div().into_any_element() };
                let element = match &held.field {
                    Field::Line(state) => {
                        let input = Input::new(state).small().aria_label(label.clone());
                        match control {
                            Control::Suggest(_) => input.suffix(self.suggestions(id, &label, state, control)),
                            _ => input,
                        }
                        .into_any_element()
                    }
                    Field::Area(state) => Textarea::new(state).aria_label(label.clone()).into_any_element(),
                    Field::Choice(state, _) => {
                        Select::new(state).small().w_full().accessibility_label(label.clone()).into_any_element()
                    }
                };
                v_flex().w_full().gap_1().child(div().text_sm().text_color(muted).child(label)).child(element)
            }
        };
        v_flex()
            .w_full()
            .gap_1()
            .child(field)
            .children(problem.map(|problem| div().text_xs().text_color(cx.theme().danger).child(problem)))
            .into_any_element()
    }

    /// The button that offers values for a text setting.
    fn suggestions(&self, id: SharedString, label: &str, state: &Entity<InputState>, control: &Control) -> impl IntoElement + use<> {
        let (entries, state) = (inspect::choices(control), state.clone());
        Button::new(id)
            .ghost()
            .xsmall()
            .icon(IconName::ChevronDown)
            .tooltip(format!("Choose {}", label.to_lowercase()))
            .disabled(entries.is_empty())
            .dropdown_menu(move |menu, _, _| {
                entries.iter().fold(menu.scrollable(true), |menu, (value, title)| {
                    let (state, value) = (state.clone(), value.clone());
                    menu.item(PopupMenuItem::new(title.clone()).on_click(move |_, window, cx| {
                        state.update(cx, |state, cx| {
                            state.set_value(value.clone(), window, cx);
                            cx.emit(InputEvent::Change);
                        });
                    }))
                })
            })
    }

    fn row(&self, subject: &Subject, row: &Row, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        match row {
            Row::Heading(text) => {
                div().pt_2().text_sm().font_weight(FontWeight::SEMIBOLD).child(text.clone()).into_any_element()
            }
            Row::Note(text) => div().text_xs().text_color(muted).child(text.clone()).into_any_element(),
            Row::Setting { key, label, control } => self.field(subject, key, label, control, cx),
            Row::Add { key, label, item } => {
                let (at, item) = ((subject.clone(), key.clone()), item.clone());
                h_flex()
                    .child(
                        Button::new(SharedString::from(format!("add-{key}-{label}")))
                            .outline()
                            .small()
                            .icon(IconName::Plus)
                            .label(label.clone())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.edit(&at, cx, |page| inspect::add(page, &at.0, &at.1, item.clone()));
                            })),
                    )
                    .into_any_element()
            }
            Row::Remove { key, label } => {
                let at = (subject.clone(), key.clone());
                h_flex()
                    .justify_end()
                    .child(
                        Button::new(SharedString::from(format!("remove-{key}")))
                            .ghost()
                            .small()
                            .label(label.clone())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                // The items after it move up, so their controls start over.
                                this.held.retain(|(subject, _), _| *subject != at.0);
                                this.problems.clear();
                                this.shown = None;
                                this.edit(&at, cx, |page| inspect::remove(page, &at.0, &at.1));
                                this.refresh(window, cx);
                            })),
                    )
                    .into_any_element()
            }
        }
    }

    fn title(&self, subject: &Subject, cx: &mut Context<Self>) -> AnyElement {
        let store = self.store.read(cx);
        let Some(node) = store.selected_node().cloned() else {
            return div().text_base().font_weight(FontWeight::SEMIBOLD).child("Page settings").into_any_element();
        };
        let Subject::Node(id) = subject.clone() else { return div().into_any_element() };
        let movable = store.page().place_of(&id).is_some();
        let (up, down) = (store.neighbour_place(&id, false), store.neighbour_place(&id, true));
        let shift = |name: &'static str, symbol: IconName, place: Option<gpui_kit_json::Place>| {
            let (store, id) = (self.store.clone(), id.clone());
            Button::new(name).ghost().small().icon(symbol).tooltip(name).disabled(place.is_none()).on_click(
                move |_, _, cx| {
                    if let Some(place) = &place {
                        store.update(cx, |store, cx| store.move_node(&id, place, cx));
                    }
                },
            )
        };
        let (remove_store, menu_store, removed, menu_id) = (self.store.clone(), self.store.clone(), id.clone(), id.clone());
        h_flex()
            .w_full()
            .gap_1()
            .child(icon(node.spec().icon).small().text_color(cx.theme().muted_foreground))
            .child(
                div().flex_1().min_w_0().truncate().text_base().font_weight(FontWeight::SEMIBOLD).child(node.spec().label),
            )
            .child(shift("Move up", IconName::ArrowUp, up))
            .child(shift("Move down", IconName::ArrowDown, down))
            .child(
                Button::new("remove-node")
                    .ghost()
                    .small()
                    .icon(icon("trash"))
                    .tooltip("Remove component")
                    .disabled(!movable)
                    .on_click(move |_, _, cx| remove_store.update(cx, |store, cx| store.remove(&removed, cx))),
            )
            .child(
                Button::new("node-menu")
                    .ghost()
                    .small()
                    .icon(IconName::Ellipsis)
                    .tooltip("More commands")
                    .dropdown_menu(move |menu, _, cx| node_menu(menu, &menu_store, &menu_id, cx)),
            )
            .into_any_element()
    }

    /// The entity that a setting is edited with.
    #[cfg(test)]
    pub fn control(&self, subject: &Subject, key: &str) -> Option<gpui_kit::EntityId> {
        Some(match &self.held.get(&(subject.clone(), key.to_owned()))?.field {
            Field::Line(state) => state.entity_id(),
            Field::Area(state) => state.entity_id(),
            Field::Choice(state, _) => state.entity_id(),
        })
    }
}

impl Render for InspectorPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let subject = self.subject(cx);
        let sections = Section::of(&subject);
        let open = sections.iter().position(|section| *section == self.section(&subject)).unwrap_or_default();
        let rows: Vec<AnyElement> = self.rows.iter().map(|row| self.row(&subject, row, cx)).collect();
        let nothing = rows.is_empty();
        v_flex()
            .size_full()
            .min_w_0()
            .track_focus(&self.focus)
            .child(div().px_4().pt_3().pb_1().child(self.title(&subject, cx)))
            .child(
                TabBar::new("inspector-tabs")
                    .w_full()
                    .px_4()
                    .underline()
                    .selected_index(open)
                    .children(sections.map(|section| Tab::new().label(section.title())))
                    .on_click(cx.listener(move |this, index: &usize, window, cx| {
                        let section = sections[(*index).min(2)];
                        if this.subject(cx) == Subject::Page { this.page_tab = section } else { this.node_tab = section }
                        this.refresh(window, cx);
                    })),
            )
            .child(
                v_flex()
                    // Each tab of each kind of selection scrolls on its own.
                    .id(SharedString::from(format!("inspector-{}", sections[open].title())))
                    .flex_1()
                    .min_h_0()
                    .p_4()
                    .gap_3()
                    .overflow_y_scrollbar()
                    .children(rows)
                    .when(nothing, |body| {
                        body.child(
                            div().text_sm().text_color(cx.theme().muted_foreground).child("There is nothing to set here."),
                        )
                    }),
            )
    }
}
