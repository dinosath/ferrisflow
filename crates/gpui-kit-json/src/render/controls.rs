//! Form controls. Each keeps its state for as long as its node is on the page, so changing something
//! else never loses what someone typed, the cursor or the focus.

use super::{PageView, style::shared};
use crate::binding::{display, json_number, number_of};
use crate::{ControlProps, Node, NodeId, NodeKind};
use gpui_kit::component::{
    Disableable as _, IndexPath,
    checkbox::Checkbox,
    combobox::{Combobox, ComboboxEvent, ComboboxState},
    date_picker::{DatePicker, DatePickerEvent, DatePickerState},
    input::{Input, InputEvent, InputState, NumberInput, Textarea, TextareaState},
    radio::RadioGroup,
    searchable_list::SearchableVec,
    select::{Select, SelectEvent, SelectItem, SelectState},
    slider::{Slider, SliderEvent, SliderState, SliderValue},
    switch::Switch,
    time_field::{TimeField, TimeFieldEvent, TimeFieldState},
};
use gpui_kit::{AnyElement, AppContext as _, Context, Entity, IntoElement as _, SharedString, Subscription, Window};
use jiff::civil;
use serde_json::Value;
use std::sync::Arc;

/// An entry of a select, combobox or radio group.
#[derive(Clone, Debug, PartialEq)]
pub struct ControlChoice {
    /// The value as text, which is what the lists compare.
    key: SharedString,
    title: SharedString,
    pub value: Value,
}

impl ControlChoice {
    pub(crate) fn new(value: Value, title: impl Into<SharedString>) -> Self {
        let title = title.into();
        let key: SharedString = value.to_string().into();
        Self { title: if title.is_empty() { display(&value).into() } else { title }, key, value }
    }
}

impl SelectItem for ControlChoice {
    type Value = SharedString;

    fn title(&self) -> SharedString {
        self.title.clone()
    }

    fn value(&self) -> &SharedString {
        &self.key
    }
}

type SelectList = SelectState<Vec<ControlChoice>>;
type ComboList = ComboboxState<SearchableVec<ControlChoice>>;

/// The state behind a control. Checkboxes, switches and radio groups draw straight from the form.
enum State {
    Line(Entity<InputState>),
    Number(Entity<InputState>),
    Area(Entity<TextareaState>),
    Select(Entity<SelectList>),
    Combobox(Entity<ComboList>),
    Date(Entity<DatePickerState>),
    Time(Entity<TimeFieldState>),
    Slider(Entity<SliderState>),
    Drawn,
}

pub(crate) struct Control {
    component: &'static str,
    state: State,
    pub choices: Vec<ControlChoice>,
    /// Whether someone changed it, so a default that arrives late does not replace their value.
    pub touched: bool,
    /// Limits the state was made with. New ones need a new state.
    limits: (Option<f64>, Option<f64>, Option<f64>, Option<u8>),
    _changes: Option<Subscription>,
}

fn limits(props: &ControlProps) -> (Option<f64>, Option<f64>, Option<f64>, Option<u8>) {
    (props.min, props.max, props.step, props.lines)
}

/// A date as `2026-12-30`.
fn parse_date(value: &Value) -> Option<civil::Date> {
    value.as_str().and_then(|text| text.get(..10)).and_then(|text| text.parse().ok())
}

fn parse_time(value: &Value) -> Option<civil::Time> {
    value.as_str().and_then(|text| text.parse().ok())
}

/// The number someone typed, or their text when it is not one, so the form can say so.
fn typed_number(text: &str) -> Value {
    match text.trim() {
        "" => Value::Null,
        text => text.parse().ok().filter(|number: &f64| number.is_finite()).map_or_else(|| text.into(), json_number),
    }
}

impl Control {
    pub fn new(node: &Arc<Node>, window: &mut Window, cx: &mut Context<PageView>) -> Option<Self> {
        let props = node.kind.control()?;
        let id = node.id.clone();
        let mut changes = None;
        let state = match &node.kind {
            NodeKind::Input(_) => {
                let state = cx.new(|cx| InputState::new(window, cx));
                changes = Some(cx.subscribe_in(&state, window, move |page, state, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => page.control_changed(&id, state.read(cx).value().to_string().into(), window, cx),
                    InputEvent::PressEnter { .. } => page.submit_around(&id, window, cx),
                    _ => {}
                }));
                State::Line(state)
            }
            NodeKind::NumberInput(_) => {
                let state = cx.new(|cx| {
                    let mut state = InputState::new(window, cx).step(props.step.unwrap_or(1.));
                    if let Some(min) = props.min {
                        state = state.min(min);
                    }
                    if let Some(max) = props.max {
                        state = state.max(max);
                    }
                    state
                });
                changes = Some(cx.subscribe_in(&state, window, move |page, state, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => page.control_changed(&id, typed_number(&state.read(cx).value()), window, cx),
                    InputEvent::PressEnter { .. } => page.submit_around(&id, window, cx),
                    _ => {}
                }));
                State::Number(state)
            }
            NodeKind::Textarea(_) => {
                let lines = usize::from(props.lines.unwrap_or(4).clamp(2, 30));
                let state = cx.new(|cx| TextareaState::new(window, cx).rows(lines));
                changes = Some(cx.subscribe_in(&state, window, move |page, state, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::Change) {
                        page.control_changed(&id, state.read(cx).value().to_string().into(), window, cx);
                    }
                }));
                State::Area(state)
            }
            NodeKind::Select(_) => {
                let state = cx.new(|cx| SelectState::new(Vec::new(), None, window, cx));
                changes = Some(cx.subscribe_in(&state, window, move |page, _, event: &SelectEvent<Vec<ControlChoice>>, window, cx| {
                    let SelectEvent::Confirm(key) = event;
                    page.choice_confirmed(&id, key.as_ref(), window, cx);
                }));
                State::Select(state)
            }
            NodeKind::Combobox(_) => {
                let state =
                    cx.new(|cx| ComboboxState::new(SearchableVec::new(Vec::new()), Vec::new(), window, cx).searchable(true));
                changes = Some(cx.subscribe_in(
                    &state,
                    window,
                    move |page, _, event: &ComboboxEvent<SearchableVec<ControlChoice>>, window, cx| {
                        if let ComboboxEvent::Confirm(keys) = event {
                            page.choice_confirmed(&id, keys.first(), window, cx);
                        }
                    },
                ));
                State::Combobox(state)
            }
            NodeKind::DatePicker(_) => {
                let state = cx.new(|cx| DatePickerState::new(window, cx));
                changes = Some(cx.subscribe_in(&state, window, move |page, _, event: &DatePickerEvent, window, cx| {
                    let DatePickerEvent::Change(date) = event;
                    let value = date.format("%Y-%m-%d").map_or(Value::Null, |text| text.to_string().into());
                    page.control_changed(&id, value, window, cx);
                }));
                State::Date(state)
            }
            NodeKind::TimeField(_) => {
                let state = cx.new(|cx| TimeFieldState::new(window, cx));
                changes = Some(cx.subscribe_in(&state, window, move |page, _, event: &TimeFieldEvent, window, cx| {
                    let TimeFieldEvent::Change(time) = event;
                    page.control_changed(&id, time.strftime("%H:%M").to_string().into(), window, cx);
                }));
                State::Time(state)
            }
            NodeKind::Slider(_) => {
                let (min, max) = (props.min.unwrap_or(0.) as f32, props.max.unwrap_or(100.) as f32);
                let step = props.step.unwrap_or(1.) as f32;
                let state = cx.new(|_| SliderState::new().min(min).max(max.max(min + step)).step(step).default_value(min));
                changes = Some(cx.subscribe_in(&state, window, move |page, _, event: &SliderEvent, window, cx| {
                    if let SliderEvent::Release(value) = event {
                        page.control_changed(&id, json_number(f64::from(value.end())), window, cx);
                    }
                }));
                State::Slider(state)
            }
            _ => State::Drawn,
        };
        Some(Self {
            component: node.kind.component(),
            state,
            choices: Vec::new(),
            touched: false,
            limits: limits(props),
            _changes: changes,
        })
    }

    /// Whether this state still fits the node after an edit.
    pub fn fits(&self, node: &Node) -> bool {
        self.component == node.kind.component() && node.kind.control().is_some_and(|props| limits(props) == self.limits)
    }

    /// The value the control starts with when the page gives none.
    pub fn blank(node: &Node) -> Value {
        match &node.kind {
            NodeKind::Checkbox(_) | NodeKind::Switch(_) => false.into(),
            NodeKind::Input(_) | NodeKind::Textarea(_) => "".into(),
            NodeKind::Slider(props) => json_number(props.min.unwrap_or(0.)),
            _ => Value::Null,
        }
    }

    /// Shows a value without reporting it as a change.
    pub fn show(&self, value: &Value, window: &mut Window, cx: &mut Context<PageView>) {
        match &self.state {
            State::Line(state) | State::Number(state) => {
                let text = display(value);
                if *state.read(cx).value() != *text {
                    state.update(cx, |state, cx| state.set_value(text, window, cx));
                }
            }
            State::Area(state) => {
                let text = display(value);
                if *state.read(cx).value() != *text {
                    state.update(cx, |state, cx| state.set_value(text, window, cx));
                }
            }
            State::Select(state) => {
                let index = self.position(value).map(|row| IndexPath::default().row(row));
                state.update(cx, |state, cx| state.set_selected_index(index, window, cx));
            }
            State::Combobox(state) => {
                let index = self.position(value).map(|row| IndexPath::default().row(row));
                state.update(cx, |state, cx| state.set_selected_indices(index, window, cx));
            }
            State::Date(state) => {
                let date = gpui_kit::component::calendar::Date::Single(parse_date(value));
                state.update(cx, |state, cx| state.set_date(date, window, cx));
            }
            State::Time(state) => {
                let time = parse_time(value).unwrap_or_default();
                state.update(cx, |state, cx| state.set_time(time, window, cx));
            }
            State::Slider(state) => {
                if let Some(number) = number_of(value) {
                    state.update(cx, |state, cx| state.set_value(SliderValue::Single(number as f32), window, cx));
                }
            }
            State::Drawn => {}
        }
    }

    pub fn position(&self, value: &Value) -> Option<usize> {
        self.choices.iter().position(|choice| choice.value == *value)
    }

    /// Replaces the entries of a list when they changed. Returns whether they did.
    pub fn set_choices(&mut self, choices: Vec<ControlChoice>, window: &mut Window, cx: &mut Context<PageView>) -> bool {
        if choices == self.choices {
            return false;
        }
        self.choices = choices.clone();
        match &self.state {
            State::Select(state) => state.update(cx, |state, cx| state.set_items(choices, window, cx)),
            State::Combobox(state) => {
                state.update(cx, |state, cx| state.set_items(SearchableVec::new(choices), window, cx));
            }
            _ => {}
        }
        true
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<PageView>) {
        match &self.state {
            State::Line(state) | State::Number(state) => state.update(cx, |state, cx| state.focus(window, cx)),
            State::Area(state) => state.update(cx, |state, cx| state.focus(window, cx)),
            _ => {}
        }
    }

    /// The input behind a text or number control, for tests that check it is kept.
    #[cfg(any(test, feature = "test-support"))]
    pub fn input(&self) -> Option<Entity<InputState>> {
        match &self.state {
            State::Line(state) | State::Number(state) => Some(state.clone()),
            _ => None,
        }
    }

    pub fn draw(
        &self, node: &NodeId, value: &Value, label: SharedString, placeholder: SharedString, disabled: bool,
        cx: &mut Context<PageView>,
    ) -> AnyElement {
        let element_id = SharedString::from(node.to_shared());
        let name = if label.is_empty() { element_id.clone() } else { label.clone() };
        match &self.state {
            State::Line(state) => {
                Input::new(state).aria_label(name).disabled(disabled).into_any_element()
            }
            State::Number(state) => {
                NumberInput::new(state).placeholder(placeholder).accessibility_label(name).disabled(disabled).into_any_element()
            }
            State::Area(state) => Textarea::new(state).aria_label(name).disabled(disabled).into_any_element(),
            State::Select(state) => {
                let select = Select::new(state).accessibility_label(name).disabled(disabled);
                if placeholder.is_empty() { select } else { select.placeholder(placeholder) }.into_any_element()
            }
            State::Combobox(state) => {
                let combobox = Combobox::new(state).disabled(disabled);
                if placeholder.is_empty() { combobox.placeholder(name) } else { combobox.placeholder(placeholder) }
                    .into_any_element()
            }
            State::Date(state) => {
                let picker = DatePicker::new(state).accessibility_label(name).cleanable(true).disabled(disabled);
                if placeholder.is_empty() { picker } else { picker.placeholder(placeholder) }.into_any_element()
            }
            State::Time(state) => TimeField::new(state).into_any_element(),
            State::Slider(state) => Slider::new(state).accessibility_label(name).disabled(disabled).into_any_element(),
            State::Drawn => {
                let id = node.clone();
                let on = value.as_bool().unwrap_or(false);
                match self.component {
                    "Checkbox" => Checkbox::new(element_id)
                        .checked(on)
                        .label(label)
                        .disabled(disabled)
                        .on_change(cx.listener(move |page, on: &bool, window, cx| {
                            page.control_changed(&id, (*on).into(), window, cx);
                        }))
                        .into_any_element(),
                    "Switch" => Switch::new(element_id)
                        .checked(on)
                        .label(label)
                        .disabled(disabled)
                        .on_change(cx.listener(move |page, on: &bool, window, cx| {
                            page.control_changed(&id, (*on).into(), window, cx);
                        }))
                        .into_any_element(),
                    _ => RadioGroup::vertical(element_id)
                        .selected_index(self.position(value))
                        .disabled(disabled)
                        .children(self.choices.iter().map(|choice| choice.title.clone()))
                        .on_change(cx.listener(move |page, index: &usize, window, cx| {
                            page.radio_chosen(&id, *index, window, cx);
                        }))
                        .into_any_element(),
                }
            }
        }
    }

    /// Shows the placeholder of a text control, which its state holds.
    pub fn set_placeholder(&self, placeholder: SharedString, window: &mut Window, cx: &mut Context<PageView>) {
        match &self.state {
            State::Line(state) => state.update(cx, |state, cx| state.set_placeholder(placeholder, window, cx)),
            State::Area(state) => state.update(cx, |state, cx| state.set_placeholder(placeholder, window, cx)),
            _ => {}
        }
    }
}

impl From<&crate::ChoiceOption> for ControlChoice {
    fn from(option: &crate::ChoiceOption) -> Self {
        Self::new(option.value.clone(), shared(&option.label))
    }
}
