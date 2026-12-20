//! The settings of one node as a form. A node's definition is `{ kind: body, ...siblings }`: the
//! properties of each object-valued key (a task's body, such as `set`'s `message`, or a sibling
//! such as `with`) get a field each, and top-level scalars get one too. Text and numbers get
//! inputs, true/false gets a switch, and anything nested is edited as JSON. The whole definition
//! is also editable as JSON underneath, for what the form does not cover.

use crate::parts::{Choice, ChoiceState, choice_state};
use gpui_kit::component::{
    form::Field,
    input::{Input, InputState, Textarea, TextareaState},
    select::{Select, SelectEvent},
    switch::Switch,
    v_flex,
};
use gpui_kit::{
    App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, SharedString, Styled as _, Subscription,
    Window,
};
use serde_json::{Map, Value};
use std::cell::Cell;
use std::rc::Rc;

/// One property of the node's definition. `group` is the key of the object it sits in, if any.
#[derive(Clone)]
enum Entry {
    /// A string, or a number, which is read back as the same JSON type it was.
    Text { group: Option<String>, key: String, input: Entity<InputState>, original: Value },
    /// true or false.
    Flag { group: Option<String>, key: String, value: Rc<Cell<bool>> },
    /// Anything nested, as JSON text.
    Json { group: Option<String>, key: String, area: Entity<TextareaState> },
}

/// The form for a node's definition.
#[derive(Clone)]
pub(super) struct NodeForm {
    /// The keys whose values are objects; they are rebuilt from their fields on collect.
    groups: Vec<String>,
    entries: Vec<Entry>,
    /// For a call, the service drop-down that writes its target: a preset, or "custom" to type one.
    service: Option<ChoiceState>,
    _subscriptions: Rc<Vec<Subscription>>,
}

impl NodeForm {
    pub(super) fn new<T: 'static>(definition: &Map<String, Value>, window: &mut Window, cx: &mut Context<T>) -> Self {
        let mut groups = Vec::new();
        let mut entries = Vec::new();
        for (key, value) in definition {
            match value {
                Value::Object(properties) => {
                    groups.push(key.clone());
                    for (property, value) in properties {
                        entries.push(entry(Some(key), property, value, window, cx));
                    }
                }
                other => entries.push(entry(None, key, other, window, cx)),
            }
        }
        let call_input = entries.iter().find_map(|entry| match entry {
            Entry::Text { group: None, key, input, .. } if key == "call" => Some(input.clone()),
            _ => None,
        });
        let (service, subscriptions) = match (definition.get("call").and_then(Value::as_str), call_input) {
            (Some(call), Some(input)) => {
                let (service, subscription) = service_select(call, input, window, cx);
                (Some(service), vec![subscription])
            }
            _ => (None, Vec::new()),
        };
        Self { groups, entries, service, _subscriptions: Rc::new(subscriptions) }
    }

    /// The form's fields, one per property.
    pub(super) fn render(&self) -> impl IntoElement {
        let service = self.service.clone();
        v_flex().gap_3().children(self.entries.iter().map(move |entry| match entry {
            Entry::Text { group: None, key, input, .. } if key == "call" && service.is_some() => v_flex()
                .gap_3()
                .children(
                    service
                        .as_ref()
                        .map(|service| {
                            Field::new()
                                .label("Service")
                                .child(Select::new(service).accessibility_label("Service"))
                                .into_any_element()
                        }),
                )
                .child(Field::new().label("Function name").child(Input::new(input).aria_label("Function name")))
                .into_any_element(),
            Entry::Text { key, input, .. } => {
                Field::new().label(key.clone()).child(Input::new(input).aria_label(key.clone())).into_any_element()
            }
            Entry::Flag { key, value, .. } => {
                let flag = value.clone();
                Field::new()
                    .label_indent(false)
                    .child(
                        Switch::new(SharedString::from(format!("flag-{key}")))
                            .label(key.clone())
                            .checked(value.get())
                            .on_change(move |checked: &bool, _, _| flag.set(*checked)),
                    )
                    .into_any_element()
            }
            Entry::Json { key, area, .. } => Field::new()
                .label(key.clone())
                .child(Textarea::new(area).aria_label(format!("{key} as JSON")))
                .into_any_element(),
        }))
    }

    /// The definition the form now describes. Each text field keeps the type it started with.
    pub(super) fn collect(&self, cx: &App) -> Result<Value, String> {
        let mut root = Map::new();
        for group in &self.groups {
            root.insert(group.clone(), Value::Object(Map::new()));
        }
        for entry in &self.entries {
            let (group, key, value) = match entry {
                Entry::Text { group, key, input, original } => {
                    let text = input.read(cx).value().to_string();
                    (group, key, scalar_value(key, original, &text)?)
                }
                Entry::Flag { group, key, value } => (group, key, Value::Bool(value.get())),
                Entry::Json { group, key, area } => {
                    let text = area.read(cx).value().to_string();
                    let value = serde_json::from_str::<Value>(&text)
                        .map_err(|error| format!("{key} must be valid JSON: {error}"))?;
                    (group, key, value)
                }
            };
            match group {
                Some(group) => {
                    if let Some(Value::Object(properties)) = root.get_mut(group) {
                        properties.insert(key.clone(), value);
                    }
                }
                None => {
                    root.insert(key.clone(), value);
                }
            }
        }
        Ok(Value::Object(root))
    }
}

/// The service drop-down of a call. Picking a preset writes it into the function-name input; picking
/// "custom" clears a preset so a name can be typed. `http` and `openapi` are the built-in services;
/// any other target is a registered function.
fn service_select<T: 'static>(
    call: &str, input: Entity<InputState>, window: &mut Window, cx: &mut Context<T>,
) -> (ChoiceState, Subscription) {
    let custom = is_custom_target(call);
    let custom_title = if custom { format!("Custom · {call}") } else { "Custom function…".to_owned() };
    let items = [
        ("", "Select a service…"),
        ("http", "HTTP request"),
        ("openapi", "OpenAPI operation"),
        ("custom", custom_title.as_str()),
    ];
    let current = if call.is_empty() {
        ""
    } else if custom {
        "custom"
    } else {
        call
    };
    let service = choice_state(&items, current, window, cx);
    let subscription = cx.subscribe_in(&service, window, move |_, _, event: &SelectEvent<Vec<Choice>>, window, cx| {
        let SelectEvent::Confirm(Some(value)) = event else { return };
        let picked = value.to_string();
        if picked != "custom" {
            input.update(cx, |state, cx| state.set_value(picked, window, cx));
        } else if matches!(input.read(cx).value().as_ref(), "http" | "openapi") {
            input.update(cx, |state, cx| state.set_value(String::new(), window, cx));
        }
    });
    (service, subscription)
}

/// Whether a call names a registered function rather than a built-in service.
fn is_custom_target(call: &str) -> bool {
    !call.is_empty() && call != "http" && call != "openapi"
}

/// One property as an entry: text and numbers get inputs, booleans switches, the rest JSON.
fn entry(group: Option<&String>, key: &str, value: &Value, window: &mut Window, cx: &mut App) -> Entry {
    let group = group.cloned();
    let key = key.to_owned();
    match value {
        Value::String(_) | Value::Number(_) => {
            let text = match value {
                Value::String(text) => text.clone(),
                other => other.to_string(),
            };
            let input = cx.new(|cx| InputState::new(window, cx));
            input.update(cx, |state, cx| state.set_value(text, window, cx));
            Entry::Text { group, key, input, original: value.clone() }
        }
        Value::Bool(flag) => Entry::Flag { group, key, value: Rc::new(Cell::new(*flag)) },
        other => {
            let area = cx.new(|cx| TextareaState::new(window, cx).rows(4));
            let text = serde_json::to_string_pretty(other).unwrap_or_default();
            area.update(cx, |state, cx| state.set_value(text, window, cx));
            Entry::Json { group, key, area }
        }
    }
}

/// Reads one text field back as the JSON type it had: a string stays a string, and a number
/// must still be a number.
fn scalar_value(key: &str, original: &Value, text: &str) -> Result<Value, String> {
    match original {
        Value::Number(_) => match serde_json::from_str::<Value>(text.trim()) {
            Ok(value) if value.is_number() => Ok(value),
            _ => Err(format!("{key} must be a number.")),
        },
        _ => Ok(Value::String(text.to_owned())),
    }
}

#[cfg(test)]
mod tests {
    use super::scalar_value;
    use serde_json::json;

    #[test]
    fn a_text_field_keeps_its_type() {
        assert_eq!(scalar_value("message", &json!("hi"), "hello").unwrap(), json!("hello"));
        assert_eq!(scalar_value("retries", &json!(3), " 5 ").unwrap(), json!(5));
        assert_eq!(scalar_value("ratio", &json!(0.5), "2.25").unwrap(), json!(2.25));
    }

    #[test]
    fn a_number_field_refuses_text() {
        assert!(scalar_value("retries", &json!(3), "many").is_err());
        assert!(scalar_value("retries", &json!(3), "").is_err());
    }
}
