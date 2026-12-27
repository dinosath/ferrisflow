//! Settings that live inside a workflow definition's `document.metadata`.
//!
//! The editor shows them as form fields; the definition stays the single source of truth,
//! so reading and writing them are pure functions over the JSON text.

use serde_json::{Value, json};

fn parse(definition_json: &str) -> Value {
    serde_json::from_str(definition_json).unwrap_or_default()
}

/// Make sure `document.metadata` is an object and return it.
fn metadata_mut(definition: &mut Value) -> &mut Value {
    if !definition["document"]["metadata"].is_object() {
        definition["document"]["metadata"] = json!({});
    }
    &mut definition["document"]["metadata"]
}

fn pretty(definition: &Value, fallback: &str) -> String {
    serde_json::to_string_pretty(definition).unwrap_or_else(|_| fallback.to_owned())
}

/// Whether the workflow can be called as an HTTP route, and where.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RestApi {
    pub enabled: bool,
    pub method: String,
    pub path: String,
}

impl RestApi {
    /// `workflow_id` picks the default route for a workflow that has none yet.
    pub fn read(definition_json: &str, workflow_id: Option<i32>) -> Self {
        let definition = parse(definition_json);
        let metadata = &definition["document"]["metadata"];
        let rest_api = &metadata["rest_api"];
        // Older definitions declared an `http` trigger instead.
        let legacy = metadata["triggers"]
            .as_array()
            .and_then(|triggers| triggers.iter().find(|trigger| trigger["type"] == "http"));
        Self {
            enabled: rest_api["enabled"].as_bool().unwrap_or(legacy.is_some()),
            method: rest_api["method"]
                .as_str()
                .or_else(|| legacy.and_then(|trigger| trigger["method"].as_str()))
                .unwrap_or("POST")
                .to_owned(),
            path: rest_api["path"]
                .as_str()
                .or_else(|| legacy.and_then(|trigger| trigger["path"].as_str()))
                .map(str::to_owned)
                .unwrap_or_else(|| match workflow_id {
                    Some(id) => format!("/api/workflows/{id}/run"),
                    None => "/api/workflows/run".into(),
                }),
        }
    }

    pub fn apply(&self, definition_json: &str) -> String {
        let mut definition = parse_or_empty(definition_json);
        metadata_mut(&mut definition)["rest_api"] =
            json!({ "enabled": self.enabled, "method": self.method, "path": self.path });
        pretty(&definition, definition_json)
    }
}

/// Who may read the workflow without signing in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Access {
    /// The workflow says so itself.
    Own { public: bool },
    /// It follows the plugin it belongs to, named by its id.
    Plugin(String),
}

/// Workflows the app creates for its content types carry this id. That plugin cannot be made
/// public, so those workflows choose for themselves.
const CONTENT_TYPES_PLUGIN: &str = "ferrisflow.content-types";

impl Access {
    pub fn read(definition_json: &str) -> Self {
        let definition = parse(definition_json);
        let metadata = &definition["document"]["metadata"];
        match metadata["ferrisflow"]["plugin"].as_str() {
            Some(plugin) if plugin != CONTENT_TYPES_PLUGIN => Self::Plugin(plugin.to_owned()),
            _ => Self::Own { public: metadata["visibility"] == "public" },
        }
    }

    /// Writes the choice into the definition. A workflow that follows its plugin stays as it is.
    pub fn apply(&self, definition_json: &str) -> String {
        let Self::Own { public } = self else { return definition_json.to_owned() };
        let mut definition = parse_or_empty(definition_json);
        let metadata = metadata_mut(&mut definition);
        if *public {
            metadata["visibility"] = json!("public");
        } else if let Some(metadata) = metadata.as_object_mut() {
            metadata.remove("visibility");
        }
        pretty(&definition, definition_json)
    }
}

/// How the workflow appears where it can be launched from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Display {
    pub show_text: bool,
    pub show_icon: bool,
    /// `"default"` or `"custom"`.
    pub icon_mode: String,
    pub icon: String,
    /// `"button-1"` … `"button-4"`, or empty for none.
    pub hardware_button: String,
}

impl Default for Display {
    fn default() -> Self {
        Self {
            show_text: true,
            show_icon: true,
            icon_mode: "default".into(),
            icon: "workflow".into(),
            hardware_button: String::new(),
        }
    }
}

impl Display {
    pub fn read(definition_json: &str) -> Self {
        let definition = parse(definition_json);
        let settings = &definition["document"]["metadata"]["workflow_settings"];
        Self {
            show_text: settings["show_text"].as_bool().unwrap_or(true),
            show_icon: settings["show_icon"].as_bool().unwrap_or(true),
            icon_mode: settings["icon_mode"].as_str().unwrap_or("default").to_owned(),
            icon: settings["icon"].as_str().unwrap_or("workflow").to_owned(),
            hardware_button: settings["hardware_button"].as_str().unwrap_or("").to_owned(),
        }
    }

    pub fn apply(&self, definition_json: &str) -> String {
        let mut definition = parse_or_empty(definition_json);
        metadata_mut(&mut definition)["workflow_settings"] = json!({
            "show_text": self.show_text,
            "show_icon": self.show_icon,
            "icon_mode": self.icon_mode,
            "icon": self.icon,
            "hardware_button": if self.hardware_button.is_empty() { Value::Null } else { Value::String(self.hardware_button.clone()) },
        });
        pretty(&definition, definition_json)
    }
}

/// How the person is asked for the workflow's starting input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputView {
    /// JSON Schema for the input, as pretty-printed JSON.
    pub schema: String,
    /// `"json"`, `"form"` or `"custom"`.
    pub view_type: String,
    /// Configuration for the custom view, as pretty-printed JSON.
    pub config: String,
}

impl Default for InputView {
    fn default() -> Self {
        Self::read("{}")
    }
}

impl InputView {
    pub fn read(definition_json: &str) -> Self {
        let definition = parse(definition_json);
        let ui = &definition["document"]["metadata"]["ui"];
        let schema = ui
            .get("input_schema")
            .filter(|value| value.is_object())
            .cloned()
            .unwrap_or_else(|| json!({ "type": "object", "properties": {} }));
        let config = if ui["view"]["config"].is_object() { ui["view"]["config"].clone() } else { json!({}) };
        Self {
            schema: pretty(&schema, "{}"),
            view_type: ui["view"]["type"].as_str().unwrap_or("json").to_owned(),
            config: pretty(&config, "{}"),
        }
    }

    /// Check the form and write it into the definition. Errors say what to fix.
    pub fn apply(&self, definition_json: &str) -> Result<String, String> {
        let schema: Value = serde_json::from_str(&self.schema)
            .map_err(|error| format!("Input schema must be valid JSON: {error}"))?;
        if !schema.is_object() || !schema.get("properties").is_some_and(Value::is_object) {
            return Err("Input schema must be a JSON object with a properties object.".into());
        }
        if !matches!(self.view_type.as_str(), "json" | "form" | "custom") {
            return Err("Input view must be JSON, form, or custom.".into());
        }
        let config: Value = serde_json::from_str(&self.config)
            .map_err(|error| format!("Custom view configuration must be valid JSON: {error}"))?;
        if !config.is_object() {
            return Err("Custom view configuration must be a JSON object.".into());
        }
        let mut definition: Value = serde_json::from_str(definition_json)
            .map_err(|error| format!("Workflow definition must be valid JSON: {error}"))?;
        metadata_mut(&mut definition)["ui"] =
            json!({ "input_schema": schema, "view": { "type": self.view_type, "config": config } });
        serde_json::to_string_pretty(&definition).map_err(|error| error.to_string())
    }
}

fn parse_or_empty(definition_json: &str) -> Value {
    serde_json::from_str(definition_json).unwrap_or_else(|_| json!({}))
}

/// One field of the generated input form.
#[derive(Clone, Debug, PartialEq)]
pub struct InputField {
    pub name: String,
    pub label: String,
    /// JSON Schema type: `string`, `number`, `integer`, `boolean`, …
    pub kind: String,
    pub placeholder: String,
    pub required: bool,
}

/// What the run dialog shows for a workflow.
#[derive(Clone, Debug, PartialEq)]
pub struct RunForm {
    pub title: Option<String>,
    pub description: Option<String>,
    pub fields: Vec<InputField>,
}

impl RunForm {
    /// The generated form for a `form` or `custom` input view; `None` means "ask for raw JSON".
    pub fn read(definition_json: &str) -> Option<Self> {
        let definition = parse(definition_json);
        let ui = &definition["document"]["metadata"]["ui"];
        let view_type = ui["view"]["type"].as_str().unwrap_or("json");
        if !matches!(view_type, "form" | "custom") {
            return None;
        }
        let config = &ui["view"]["config"];
        let required: Vec<&str> = ui["input_schema"]["required"]
            .as_array()
            .map(|items| items.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let properties = ui["input_schema"]["properties"].as_object()?;
        let field = |name: &str, schema: &Value, label: Option<&str>, placeholder: Option<&str>| InputField {
            name: name.to_owned(),
            label: label.or_else(|| schema["title"].as_str()).unwrap_or(name).to_owned(),
            kind: schema["type"].as_str().unwrap_or("string").to_owned(),
            placeholder: placeholder.or_else(|| schema["placeholder"].as_str()).unwrap_or("").to_owned(),
            required: required.contains(&name),
        };
        // A custom view lists which schema properties to show, and may relabel them.
        let fields: Vec<InputField> = if view_type == "custom" {
            config["fields"]
                .as_array()
                .map(|fields| {
                    fields
                        .iter()
                        .filter_map(|item| {
                            let name = item["name"].as_str()?;
                            let schema = properties.get(name)?;
                            Some(field(name, schema, item["label"].as_str(), item["placeholder"].as_str()))
                        })
                        .collect()
                })
                .unwrap_or_else(|| properties.iter().map(|(name, schema)| field(name, schema, None, None)).collect())
        } else {
            properties.iter().map(|(name, schema)| field(name, schema, None, None)).collect()
        };
        // Ask for what is required first.
        let mut fields = fields;
        fields.sort_by_key(|field| !field.required);
        if fields.is_empty() {
            return None;
        }
        Some(Self {
            title: config["title"].as_str().map(str::to_owned),
            description: config["description"].as_str().map(str::to_owned),
            fields,
        })
    }

    /// Turn the typed-in strings into the JSON input object. Numbers and booleans are
    /// parsed per the field's type; an empty optional field is left out.
    pub fn input_from(&self, values: &[(String, String)]) -> Result<Value, String> {
        let mut object = serde_json::Map::new();
        for field in &self.fields {
            let raw = values.iter().find(|(name, _)| *name == field.name).map_or("", |(_, value)| value.trim());
            if raw.is_empty() {
                if field.required {
                    return Err(format!("{} is required.", field.label));
                }
                continue;
            }
            let value = match field.kind.as_str() {
                "integer" => raw.parse::<i64>().map(Value::from).map_err(|_| format!("{} must be a whole number.", field.label))?,
                "number" => raw.parse::<f64>().map(Value::from).map_err(|_| format!("{} must be a number.", field.label))?,
                "boolean" => Value::Bool(matches!(raw.to_ascii_lowercase().as_str(), "true" | "yes" | "1" | "on")),
                "object" => serde_json::from_str::<Value>(raw)
                    .ok()
                    .filter(Value::is_object)
                    .ok_or_else(|| format!("{} must be a JSON object.", field.label))?,
                "array" => serde_json::from_str::<Value>(raw)
                    .ok()
                    .filter(Value::is_array)
                    .ok_or_else(|| format!("{} must be a JSON array.", field.label))?,
                _ => Value::String(raw.to_owned()),
            };
            object.insert(field.name.clone(), value);
        }
        Ok(Value::Object(object))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = r#"{"document":{"name":"x","metadata":{}},"do":[]}"#;

    fn form_with(kind: &str) -> RunForm {
        let field = InputField {
            name: "value".into(),
            label: "Value".into(),
            kind: kind.into(),
            placeholder: String::new(),
            required: true,
        };
        RunForm { title: None, description: None, fields: vec![field] }
    }

    #[test]
    fn a_workflow_is_private_until_it_says_public_and_a_plugins_follows_its_plugin() {
        let plain = r#"{"document":{"name":"x"},"do":[]}"#;
        assert_eq!(Access::read(plain), Access::Own { public: false });
        let public = Access::Own { public: true }.apply(plain);
        assert_eq!(Access::read(&public), Access::Own { public: true });
        let private: Value = serde_json::from_str(&Access::Own { public: false }.apply(&public)).unwrap();
        assert!(private["document"]["metadata"].get("visibility").is_none());

        let owned = r#"{"document":{"metadata":{"ferrisflow":{"plugin":"acme"}}}}"#;
        assert_eq!(Access::read(owned), Access::Plugin("acme".into()));
        assert_eq!(Access::read(owned).apply(owned), owned);
        let built_in = owned.replace("acme", CONTENT_TYPES_PLUGIN);
        assert_eq!(Access::read(&built_in), Access::Own { public: false });
    }

    #[test]
    fn object_and_array_fields_are_sent_as_json_not_as_text() {
        let input = |kind: &str, text: &str| form_with(kind).input_from(&[("value".into(), text.into())]);
        assert_eq!(input("object", r#"{"a":1}"#).unwrap(), serde_json::json!({ "value": { "a": 1 } }));
        assert_eq!(input("array", "[1, 2]").unwrap(), serde_json::json!({ "value": [1, 2] }));
        assert_eq!(input("object", "[1]").unwrap_err(), "Value must be a JSON object.");
        assert_eq!(input("object", "not json").unwrap_err(), "Value must be a JSON object.");
        assert_eq!(input("array", "{}").unwrap_err(), "Value must be a JSON array.");
        assert_eq!(input("string", r#"{"a":1}"#).unwrap(), serde_json::json!({ "value": "{\"a\":1}" }));
    }

    #[test]
    fn rest_api_round_trips_and_defaults_to_the_workflow_route() {
        assert_eq!(RestApi::read(BASE, Some(7)).path, "/api/workflows/7/run");
        assert!(!RestApi::read(BASE, Some(7)).enabled);
        let api = RestApi { enabled: true, method: "GET".into(), path: "/api/hello".into() };
        assert_eq!(RestApi::read(&api.apply(BASE), Some(7)), api);
    }

    #[test]
    fn rest_api_reads_a_legacy_http_trigger() {
        let legacy = r#"{"document":{"metadata":{"triggers":[{"type":"http","method":"PUT","path":"/old"}]}}}"#;
        let api = RestApi::read(legacy, None);
        assert!(api.enabled);
        assert_eq!((api.method.as_str(), api.path.as_str()), ("PUT", "/old"));
    }

    #[test]
    fn display_round_trips_and_clears_an_unset_button() {
        let display = Display { hardware_button: "button-2".into(), show_text: false, ..Display::default() };
        let written = display.apply(BASE);
        assert_eq!(Display::read(&written), display);
        assert_eq!(Display::read(&Display::default().apply(&written)).hardware_button, "");
    }

    #[test]
    fn input_view_rejects_bad_input_with_a_reason() {
        let mut view = InputView::read(BASE);
        assert_eq!(view.view_type, "json");
        view.schema = "[1]".into();
        assert!(view.apply(BASE).unwrap_err().contains("properties"));
        view.schema = "{not json".into();
        assert!(view.apply(BASE).unwrap_err().contains("valid JSON"));
        view = InputView::read(BASE);
        view.view_type = "wizard".into();
        assert!(view.apply(BASE).is_err());
    }

    #[test]
    fn run_form_follows_the_custom_view_and_builds_typed_input() {
        let definition = r#"{"document":{"metadata":{"ui":{
            "input_schema":{"required":["name"],"properties":{
                "name":{"type":"string"},"age":{"type":"integer"},"ok":{"type":"boolean"},"skip":{"type":"string"}}},
            "view":{"type":"custom","config":{"title":"Hello","fields":[
                {"name":"name","label":"Your name","placeholder":"Ada"},{"name":"age"},{"name":"ok"}]}}}}}}"#;
        let form = RunForm::read(definition).expect("a form");
        assert_eq!(form.title.as_deref(), Some("Hello"));
        assert_eq!(form.fields.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["name", "age", "ok"]);
        assert_eq!(form.fields[0].label, "Your name");
        assert!(form.fields[0].required);
        let input = form
            .input_from(&[("name".into(), "Ada".into()), ("age".into(), "36".into()), ("ok".into(), "true".into())])
            .unwrap();
        assert_eq!(input, json!({ "name": "Ada", "age": 36, "ok": true }));
        assert!(form.input_from(&[("age".into(), "x".into())]).unwrap_err().contains("required"));
        assert!(form.input_from(&[("name".into(), "A".into()), ("age".into(), "x".into())]).unwrap_err().contains("whole number"));
        assert!(RunForm::read(BASE).is_none());
    }
}
