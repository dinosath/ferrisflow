//! `{{ … }}` expressions. An expression reads one value and may pass it through one filter; there is
//! no arithmetic and no code, so logic stays in workflows.
//!
//! Expressions are parsed when a page loads. Rendering only ever sees their results.

use crate::Text;
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as _};
use serde_json::{Map, Value};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::Arc;

/// Where an expression starts reading.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Scope {
    /// The row of the table, list or repeater around the node.
    Item,
    /// The values of the form around the node.
    Form,
    /// The route's parameters.
    Params,
    /// Values the page keeps while it is open.
    State,
    /// The loaded data sources, by id.
    Data,
    /// What a workflow returned. Only for the effects after it.
    Result,
    /// The new value of the control that changed. Only for its `onChange`.
    Value,
    /// The inputs of the widget around the node. Only inside widget templates.
    Props,
}

impl Scope {
    pub const ALL: [Scope; 8] = [
        Scope::Item,
        Scope::Form,
        Scope::Params,
        Scope::State,
        Scope::Data,
        Scope::Result,
        Scope::Value,
        Scope::Props,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Scope::Item => "item",
            Scope::Form => "form",
            Scope::Params => "params",
            Scope::State => "state",
            Scope::Data => "data",
            Scope::Result => "result",
            Scope::Value => "value",
            Scope::Props => "props",
        }
    }
}

/// A set of scopes, for telling what a change can affect.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScopeSet(u8);

impl ScopeSet {
    pub fn of(scope: Scope) -> Self {
        Self(1 << scope as u8)
    }

    pub fn insert(&mut self, scope: Scope) {
        self.0 |= 1 << scope as u8;
    }

    pub fn contains(self, scope: Scope) -> bool {
        self.0 & (1 << scope as u8) != 0
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

/// What a filter does to the value it is given.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Filter {
    /// How many items a list has.
    Count,
    /// The sum of a field over a list.
    Sum(Text),
    /// A number with thousands separators.
    Number,
    /// The value as JSON text.
    Json,
    /// A text to use when the value is missing or empty.
    Default(Text),
}

/// One parsed `{{ … }}` expression.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Binding {
    scope: Scope,
    path: Arc<[Text]>,
    pub(crate) filter: Option<Filter>,
}

/// Why an expression was not understood.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{{{{ {expression} }}}}: {reason}")]
pub struct BindingError {
    expression: String,
    reason: String,
}

/// The values expressions read. Every part is optional: a missing one reads as nothing.
#[derive(Clone, Copy, Default)]
pub struct Scopes<'a> {
    pub item: Option<&'a Value>,
    pub form: Option<&'a Map<String, Value>>,
    /// The controls of the form that opened with a value that is stored somewhere. Emptying one of them
    /// takes that value away, while one that was empty all along says nothing.
    pub stored: Option<&'a HashSet<String>>,
    pub params: Option<&'a Map<String, Value>>,
    pub state: Option<&'a Map<String, Value>>,
    pub data: Option<&'a HashMap<Text, Arc<Value>>>,
    pub result: Option<&'a Value>,
    pub value: Option<&'a Value>,
}

/// Follows a path of object keys and list positions.
pub fn walk<'a>(value: &'a Value, path: &[Text]) -> Option<&'a Value> {
    path.iter().try_fold(value, |value, key| match value {
        Value::Object(map) => map.get(key.as_str()),
        Value::Array(items) => items.get(key.parse::<usize>().ok()?),
        _ => None,
    })
}

/// Splits `a.b.0` into its keys.
pub fn split_path(path: &str) -> Arc<[Text]> {
    path.split('.').map(str::trim).filter(|key| !key.is_empty()).map(Text::from).collect()
}

/// A value as people read it: text as it is, nothing for null, and JSON for lists and objects.
pub fn display(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// Whether a value counts as present: not null, false, zero, or an empty text, list or object.
pub fn is_truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::Number(number) => number.as_f64() != Some(0.),
        Value::String(text) => !text.is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(map) => !map.is_empty(),
    }
}

/// A number from a JSON number, or from text that holds one.
pub fn number_of(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.trim().parse().ok(),
        Value::Bool(value) => Some(f64::from(u8::from(*value))),
        _ => None,
    }
    .filter(|number: &f64| number.is_finite())
}

/// `1234567.5` as `1,234,567.5`, with at most two decimals.
pub fn format_number(number: f64) -> String {
    let rounded = (number * 100.).round() / 100.;
    let text = format!("{}", rounded.abs());
    let (whole, decimals) = text.split_once('.').map_or((text.as_str(), None), |(whole, rest)| (whole, Some(rest)));
    let mut grouped = String::new();
    for (index, digit) in whole.chars().enumerate() {
        if index > 0 && (whole.len() - index) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    if let Some(decimals) = decimals {
        grouped.push('.');
        grouped.push_str(decimals);
    }
    if rounded < 0. { format!("-{grouped}") } else { grouped }
}

impl Binding {
    /// Reads an expression, with or without its braces.
    pub fn parse(source: &str) -> Result<Self, BindingError> {
        let inner = source.trim();
        let inner = inner.strip_prefix("{{").and_then(|rest| rest.strip_suffix("}}")).unwrap_or(inner).trim();
        let fail = |reason: String| BindingError { expression: inner.to_owned(), reason };
        let (path, filter) = match inner.split_once('|') {
            Some((path, filter)) => (path.trim(), Some(filter.trim())),
            None => (inner, None),
        };
        let mut keys = path.split('.').map(str::trim);
        let first = keys.next().unwrap_or_default();
        let scope = Scope::ALL.into_iter().find(|scope| scope.name() == first).ok_or_else(|| {
            let known: Vec<&str> = Scope::ALL.iter().map(|scope| scope.name()).collect();
            fail(format!("start with one of {}", known.join(", ")))
        })?;
        let path: Vec<Text> = keys.map(Text::from).collect();
        if let Some(bad) = path.iter().find(|key| {
            key.is_empty() || !key.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '$' | '@' | ':'))
        }) {
            return Err(fail(format!("'{bad}' is not a field name")));
        }
        if scope == Scope::Data && path.is_empty() {
            return Err(fail("name a data source, such as data.sales".to_owned()));
        }
        let filter = filter
            .map(|filter| {
                let (name, argument) = filter.split_once(':').map_or((filter, ""), |(name, rest)| (name.trim(), rest));
                let argument = argument.trim().trim_matches('"');
                match name {
                    "count" => Ok(Filter::Count),
                    "sum" if !argument.is_empty() => Ok(Filter::Sum(argument.into())),
                    "sum" => Err(fail("sum needs a field, such as sum: total".to_owned())),
                    "number" => Ok(Filter::Number),
                    "json" => Ok(Filter::Json),
                    "default" => Ok(Filter::Default(argument.into())),
                    other => Err(fail(format!("there is no filter '{other}'"))),
                }
            })
            .transpose()?;
        Ok(Self { scope, path: path.into(), filter })
    }

    /// The whole value of a data source.
    pub fn data(source: &str) -> Self {
        Self { scope: Scope::Data, path: Arc::from([Text::from(source)]), filter: None }
    }

    pub fn scope(&self) -> Scope {
        self.scope
    }

    pub fn path(&self) -> &[Text] {
        &self.path
    }

    /// The data source this reads, if it reads one.
    pub fn source_id(&self) -> Option<&Text> {
        (self.scope == Scope::Data).then(|| self.path.first()).flatten()
    }

    fn read<'a>(&self, scopes: &Scopes<'a>) -> Option<Cow<'a, Value>> {
        let map = |map: Option<&'a Map<String, Value>>| {
            let map = map?;
            match self.path.split_first() {
                Some((key, rest)) => walk(map.get(key.as_str())?, rest).map(Cow::Borrowed),
                None => Some(Cow::Owned(Value::Object(map.clone()))),
            }
        };
        let value = |value: Option<&'a Value>| walk(value?, &self.path).map(Cow::Borrowed);
        match self.scope {
            Scope::Item => value(scopes.item),
            Scope::Result => value(scopes.result),
            Scope::Value => value(scopes.value),
            Scope::Form => map(scopes.form),
            Scope::Params => map(scopes.params),
            Scope::State => map(scopes.state),
            Scope::Data => {
                let (source, rest) = self.path.split_first()?;
                walk(scopes.data?.get(source.as_str())?, rest).map(Cow::Borrowed)
            }
            Scope::Props => None,
        }
    }

    /// The value the expression stands for, or `None` when there is nothing there.
    pub fn resolve<'a>(&self, scopes: &Scopes<'a>) -> Option<Cow<'a, Value>> {
        let value = self.read(scopes);
        let Some(filter) = &self.filter else { return value };
        let owned = |value: Value| Some(Cow::Owned(value));
        match filter {
            Filter::Default(fallback) => match value {
                Some(value) if !matches!(&*value, Value::Null) && *value != Value::String(String::new()) => Some(value),
                _ => owned(Value::String(fallback.to_string())),
            },
            Filter::Count => match &*value? {
                Value::Array(items) => owned(items.len().into()),
                Value::Object(map) => owned(map.len().into()),
                _ => None,
            },
            Filter::Sum(field) => {
                let path = split_path(field);
                let value = value?;
                let total: f64 =
                    value.as_array()?.iter().filter_map(|item| number_of(walk(item, &path)?)).sum();
                owned(json_number(total))
            }
            Filter::Number => owned(Value::String(format_number(number_of(&*value?)?))),
            Filter::Json => owned(Value::String(value?.to_string())),
        }
    }
}

/// A JSON number, without a decimal point when it is whole.
pub fn json_number(number: f64) -> Value {
    if number.fract() == 0. && number.abs() < 9e15 {
        Value::from(number as i64)
    } else {
        serde_json::Number::from_f64(number).map_or(Value::Null, Value::Number)
    }
}

impl fmt::Display for Binding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{{{{ {}", self.scope.name())?;
        for key in self.path.iter() {
            write!(f, ".{key}")?;
        }
        match &self.filter {
            None => {}
            Some(Filter::Count) => write!(f, " | count")?,
            Some(Filter::Sum(field)) => write!(f, " | sum: {field}")?,
            Some(Filter::Number) => write!(f, " | number")?,
            Some(Filter::Json) => write!(f, " | json")?,
            Some(Filter::Default(text)) => write!(f, " | default: \"{text}\"")?,
        }
        write!(f, " }}}}")
    }
}

impl Serialize for Binding {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Binding {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::parse(&String::deserialize(deserializer)?).map_err(D::Error::custom)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Part {
    Literal(Text),
    Bound(Binding),
}

/// Text with expressions in it, such as `Hello {{ item.name }}`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Template {
    source: Text,
    /// Empty when the text has no expressions, so plain text costs nothing to show.
    pub(crate) parts: Arc<[Part]>,
}

impl Template {
    /// Parses text. Braces that are not closed yet are plain text.
    pub fn parse(source: impl Into<Text>) -> Result<Self, BindingError> {
        let source = source.into();
        let mut parts = Vec::new();
        let mut rest = source.as_str();
        let mut bound = false;
        while let Some(start) = rest.find("{{") {
            let Some(length) = rest[start..].find("}}") else { break };
            if start > 0 {
                parts.push(Part::Literal(rest[..start].into()));
            }
            parts.push(Part::Bound(Binding::parse(&rest[start..start + length + 2])?));
            bound = true;
            rest = &rest[start + length + 2..];
        }
        if !bound {
            return Ok(Self { source, parts: Arc::from([]) });
        }
        if !rest.is_empty() {
            parts.push(Part::Literal(rest.into()));
        }
        Ok(Self { source, parts: parts.into() })
    }

    /// Text without expressions. Braces in it stay as they are.
    pub fn plain(text: impl Into<Text>) -> Self {
        Self { source: text.into(), parts: Arc::from([]) }
    }

    /// The text as it was written.
    pub fn source(&self) -> &Text {
        &self.source
    }

    pub fn is_empty(&self) -> bool {
        self.source.is_empty()
    }

    pub fn is_bound(&self) -> bool {
        !self.parts.is_empty()
    }

    pub fn bindings(&self) -> impl Iterator<Item = &Binding> {
        self.parts.iter().filter_map(|part| match part {
            Part::Bound(binding) => Some(binding),
            Part::Literal(_) => None,
        })
    }

    pub fn scopes(&self) -> ScopeSet {
        self.bindings().fold(ScopeSet::default(), |mut set, binding| {
            set.insert(binding.scope());
            set
        })
    }

    /// The text with every expression replaced by its value.
    pub fn text(&self, scopes: &Scopes) -> Text {
        self.text_with(scopes, |_, value| display(value))
    }

    /// An address: the values in it are encoded, so one with a slash stays a single part of the path.
    /// A value at the start is taken as it is, because it is the address itself.
    pub fn address(&self, scopes: &Scopes) -> Text {
        self.text_with(scopes, |start, value| {
            if start {
                return display(value);
            }
            let mut encoded = String::new();
            for byte in display(value).bytes() {
                match byte {
                    b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => encoded.push(byte.into()),
                    byte => encoded.push_str(&format!("%{byte:02X}")),
                }
            }
            encoded
        })
    }

    fn text_with(&self, scopes: &Scopes, show: impl Fn(bool, &Value) -> String) -> Text {
        if !self.is_bound() {
            return self.source.clone();
        }
        let mut text = String::new();
        for part in self.parts.iter() {
            match part {
                Part::Literal(literal) => text.push_str(literal),
                Part::Bound(binding) => {
                    if let Some(value) = binding.resolve(scopes) {
                        let shown = show(text.is_empty(), &value);
                        text.push_str(&shown);
                    }
                }
            }
        }
        text.into()
    }

    /// The value the template stands for. An expression on its own keeps its type.
    pub fn value(&self, scopes: &Scopes) -> Value {
        match &*self.parts {
            [Part::Bound(binding)] => binding.resolve(scopes).map_or(Value::Null, Cow::into_owned),
            _ => Value::String(self.text(scopes).to_string()),
        }
    }
}

impl Serialize for Template {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.source.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Template {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        match Value::deserialize(deserializer)? {
            Value::String(text) => Self::parse(text).map_err(D::Error::custom),
            Value::Null => Ok(Self::default()),
            value @ (Value::Number(_) | Value::Bool(_)) => Ok(Self::plain(value.to_string())),
            _ => Err(D::Error::custom("expected text")),
        }
    }
}

/// JSON whose texts may hold expressions, such as the input of a workflow.
#[derive(Clone, Debug, PartialEq)]
pub enum Mapping {
    Literal(Value),
    Template(Template),
    Object(Arc<[(Text, Mapping)]>),
    List(Arc<[Mapping]>),
}

impl Default for Mapping {
    fn default() -> Self {
        Self::Literal(Value::Null)
    }
}

impl Mapping {
    pub fn parse(value: Value) -> Result<Self, BindingError> {
        Ok(match value {
            Value::String(text) => {
                let template = Template::parse(text)?;
                if template.is_bound() {
                    Self::Template(template)
                } else {
                    Self::Literal(Value::String(template.source().to_string()))
                }
            }
            Value::Object(map) => Self::Object(
                map.into_iter().map(|(key, value)| Ok((key.into(), Self::parse(value)?))).collect::<Result<_, _>>()?,
            ),
            Value::Array(items) => Self::List(items.into_iter().map(Self::parse).collect::<Result<_, _>>()?),
            literal => Self::Literal(literal),
        })
    }

    /// Whether this maps nothing: null or no fields.
    pub fn is_empty(&self) -> bool {
        match self {
            Self::Literal(value) => value.is_null(),
            Self::Object(fields) => fields.is_empty(),
            _ => false,
        }
    }

    /// The JSON with every expression replaced by its value. A missing value becomes null.
    ///
    /// A control of the form that is empty leaves its field out, because workflows describe optional
    /// input as a type that may be missing. Emptying a value that is stored sends null, which is how a
    /// workflow learns that it has to go. See [`Scopes::stored`].
    pub fn resolve(&self, scopes: &Scopes) -> Value {
        match self {
            Self::Literal(value) => value.clone(),
            Self::Template(template) => template.value(scopes),
            Self::Object(fields) => {
                let resolved = fields.iter().map(|(key, value)| (key, value, value.resolve(scopes)));
                let says_something = |from: &Mapping, value: &Value| {
                    let control = if value.is_null() { from.control() } else { None };
                    control.is_none_or(|name| scopes.stored.is_some_and(|stored| stored.contains(name.as_str())))
                };
                let sent = resolved.filter(|(_, from, value)| says_something(from, value));
                Value::Object(sent.map(|(key, _, value)| (key.to_string(), value)).collect())
            }
            Self::List(items) => Value::Array(items.iter().map(|item| item.resolve(scopes)).collect()),
        }
    }

    /// The control of the form whose value this is, when it is nothing else.
    fn control(&self) -> Option<&Text> {
        let Self::Template(template) = self else { return None };
        match &*template.parts {
            [Part::Bound(binding)] if binding.scope() == Scope::Form => binding.path().first(),
            _ => None,
        }
    }

    pub fn visit_bindings(&self, visit: &mut dyn FnMut(&Binding)) {
        match self {
            Self::Literal(_) => {}
            Self::Template(template) => template.bindings().for_each(visit),
            Self::Object(fields) => fields.iter().for_each(|(_, value)| value.visit_bindings(visit)),
            Self::List(items) => items.iter().for_each(|item| item.visit_bindings(visit)),
        }
    }

    pub fn scopes(&self) -> ScopeSet {
        let mut set = ScopeSet::default();
        self.visit_bindings(&mut |binding| set.insert(binding.scope()));
        set
    }

    /// The JSON as it was written.
    pub fn to_json(&self) -> Value {
        match self {
            Self::Literal(value) => value.clone(),
            Self::Template(template) => Value::String(template.source().to_string()),
            Self::Object(fields) => {
                Value::Object(fields.iter().map(|(key, value)| (key.to_string(), value.to_json())).collect())
            }
            Self::List(items) => Value::Array(items.iter().map(Self::to_json).collect()),
        }
    }
}

impl Serialize for Mapping {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.to_json().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Mapping {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::parse(Value::deserialize(deserializer)?).map_err(D::Error::custom)
    }
}

/// When something shows. Without `equals` the value only has to be present.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Condition {
    pub value: Binding,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub equals: Option<Value>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub not: bool,
}

impl Condition {
    pub fn holds(&self, scopes: &Scopes) -> bool {
        let value = self.value.resolve(scopes);
        let holds = match &self.equals {
            Some(expected) => value.as_deref().unwrap_or(&Value::Null) == expected,
            None => value.is_some_and(|value| is_truthy(&value)),
        };
        holds != self.not
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_in_an_address_stay_one_part_of_it() {
        let item = serde_json::json!({ "id": "a/b ü", "url": "https://example.com/x" });
        let scopes = Scopes { item: Some(&item), ..Default::default() };
        let address = |source: &str| Template::parse(source).unwrap().address(&scopes).to_string();
        assert_eq!(address("/pages/4/{{ item.id }}"), "/pages/4/a%2Fb%20%C3%BC");
        assert_eq!(address("{{ item.url }}"), "https://example.com/x");
    }

    use serde_json::json;

    fn text(source: &str, scopes: &Scopes) -> String {
        Template::parse(source).unwrap().text(scopes).to_string()
    }

    #[test]
    fn expressions_read_every_scope() {
        let item = json!({ "title": "Dune", "tags": ["a", "b"] });
        let result = json!({ "id": 7 });
        let changed = json!(true);
        let form = json!({ "name": "Ana" });
        let params = json!({ "id": "9" });
        let state = json!({ "tab": 2 });
        let data = HashMap::from([(Text::from("sales"), Arc::new(json!({ "rows": [{ "n": 1 }, { "n": "2.5" }] })))]);
        let scopes = Scopes {
            item: Some(&item),
            form: form.as_object(),
            stored: None,
            params: params.as_object(),
            state: state.as_object(),
            data: Some(&data),
            result: Some(&result),
            value: Some(&changed),
        };
        assert_eq!(text("{{ item.title }} by {{form.name}}", &scopes), "Dune by Ana");
        assert_eq!(text("{{ item.tags.1 }}{{ params.id }}{{ state.tab }}", &scopes), "b92");
        assert_eq!(text("{{ result.id }} {{ value }}", &scopes), "7 true");
        assert_eq!(text("{{ data.sales.rows | count }}", &scopes), "2");
        assert_eq!(text("{{ data.sales.rows | sum: n }}", &scopes), "3.5");
        assert_eq!(text("[{{ item.missing }}]", &scopes), "[]");
        assert_eq!(text("{{ item.missing | default: \"None yet\" }}", &scopes), "None yet");
    }

    #[test]
    fn an_expression_on_its_own_keeps_its_type() {
        let item = json!({ "id": 4, "tags": ["a"] });
        let scopes = Scopes { item: Some(&item), ..Default::default() };
        let mapping = Mapping::parse(json!({
            "id": "{{ item.id }}", "label": "#{{ item.id }}", "all": ["{{ item.tags }}", 1, null], "gone": "{{ item.x }}",
        }))
        .unwrap();
        assert_eq!(
            mapping.resolve(&scopes),
            json!({ "id": 4, "label": "#4", "all": [["a"], 1, null], "gone": null })
        );
    }

    #[test]
    fn mistakes_are_reported_and_unfinished_braces_are_text() {
        assert!(Template::parse("{{ items.name }}").unwrap_err().to_string().contains("start with one of"));
        assert!(Template::parse("{{ item.a b }}").is_err());
        assert!(Template::parse("{{ item.a | shout }}").unwrap_err().to_string().contains("no filter 'shout'"));
        assert!(Template::parse("{{ data }}").is_err());
        assert!(!Template::parse("Hello {{ item.na").unwrap().is_bound());
    }

    #[test]
    fn templates_and_bindings_write_back_what_was_read() {
        for source in ["{{ item.a.0 }}", "{{ data.x | sum: a.b }}", "{{ state.q | default: \"all\" }}"] {
            assert_eq!(Binding::parse(source).unwrap().to_string(), source);
        }
        let source = json!({ "a": "x {{item.b}}", "b": [1, { "c": false }] });
        assert_eq!(Mapping::parse(source.clone()).unwrap().to_json(), source);
    }

    #[test]
    fn numbers_read_well() {
        assert_eq!(format_number(1234567.0), "1,234,567");
        assert_eq!(format_number(-1234.567), "-1,234.57");
        assert_eq!(format_number(-0.001), "0");
        assert_eq!(format_number(999.5), "999.5");
    }

    #[test]
    fn conditions_compare_or_check_presence() {
        let state = json!({ "tab": "open", "empty": "" });
        let scopes = Scopes { state: state.as_object(), ..Default::default() };
        let holds = |condition: Value| serde_json::from_value::<Condition>(condition).unwrap().holds(&scopes);
        assert!(holds(json!({ "value": "{{ state.tab }}", "equals": "open" })));
        assert!(!holds(json!({ "value": "{{ state.tab }}", "equals": "open", "not": true })));
        assert!(!holds(json!({ "value": "{{ state.empty }}" })));
        assert!(holds(json!({ "value": "state.missing", "not": true })));
    }
}
