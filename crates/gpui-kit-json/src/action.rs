//! What interactive nodes do. Anything with a side effect runs a workflow; the rest only changes what
//! the page shows. There is no way to put code in a page.

use crate::{Mapping, ScopeSet, Scopes, Template, Text};
use crate::style::tokens;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Names a workflow the host can run. The host decides whether it exists and who may run it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkflowRef {
    #[serde(skip_serializing_if = "str::is_empty")]
    pub namespace: Text,
    pub name: Text,
    /// A version range such as `^1.2`. Any version when empty.
    #[serde(skip_serializing_if = "str::is_empty")]
    pub version: Text,
}

impl WorkflowRef {
    pub fn named(name: impl Into<Text>) -> Self {
        Self { name: name.into(), ..Self::default() }
    }
}

tokens! {
    /// How a notice or a status looks.
    Tone { Neutral => "neutral", Info => "info", Success => "success", Warning => "warning", Danger => "danger" }
}

impl Default for Tone {
    fn default() -> Self {
        Self::Neutral
    }
}

/// What a control does when it is used.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase", deny_unknown_fields)]
#[non_exhaustive]
pub enum ActionRef {
    /// Runs a workflow. The control is disabled until it finishes.
    Workflow {
        workflow: WorkflowRef,
        #[serde(default, skip_serializing_if = "Mapping::is_empty")]
        input: Mapping,
        /// A question to answer first, for something that cannot be undone.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        confirm: Option<Template>,
        /// What happens on the page once the workflow succeeded.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        then: Vec<Effect>,
    },
    /// Opens a dialog or sheet of the page. The row of the control stays available in it.
    Open { overlay: Text },
    /// Closes the dialog or sheet the control is in.
    Close,
    /// Goes to another screen, or to an https address.
    Navigate { to: Template },
    /// Keeps a value for `{{ state.… }}`.
    SetState { key: Text, value: Mapping },
    /// Loads data sources again. All of them when none is named.
    Refresh {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        sources: Vec<Text>,
    },
}

/// What happens on the page after a workflow succeeded. `{{ result.… }}` reads its output.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase", deny_unknown_fields)]
#[non_exhaustive]
pub enum Effect {
    Refresh {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        sources: Vec<Text>,
    },
    Notify {
        message: Template,
        #[serde(default)]
        tone: Tone,
    },
    /// Shows what the workflow returned in a dialog.
    ShowOutput {
        #[serde(default, skip_serializing_if = "Template::is_empty")]
        title: Template,
    },
    Close,
    Navigate { to: Template },
    SetState { key: Text, value: Mapping },
    /// Puts the form back to its starting values.
    ResetForm,
}

impl ActionRef {
    /// The workflow and the input to run it with, when this runs one.
    pub fn workflow_call(&self, scopes: &Scopes) -> Option<(&WorkflowRef, Value)> {
        let Self::Workflow { workflow, input, .. } = self else { return None };
        let input = if input.is_empty() { Value::Object(Default::default()) } else { input.resolve(scopes) };
        Some((workflow, input))
    }

    pub fn runs_workflow(&self) -> bool {
        matches!(self, Self::Workflow { .. })
    }

    /// The data sources this names, here or in its effects.
    pub fn named_sources(&self) -> Vec<&Text> {
        match self {
            Self::Refresh { sources } => sources.iter().collect(),
            Self::Workflow { then, .. } => then
                .iter()
                .filter_map(|effect| match effect {
                    Effect::Refresh { sources } => Some(sources),
                    _ => None,
                })
                .flatten()
                .collect(),
            _ => Vec::new(),
        }
    }

    /// The scopes its input reads.
    pub fn input_scopes(&self) -> ScopeSet {
        match self {
            Self::Workflow { input, .. } => input.scopes(),
            Self::Navigate { to } => to.scopes(),
            Self::SetState { value, .. } => value.scopes(),
            _ => ScopeSet::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn action(value: Value) -> ActionRef {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn a_workflow_is_called_with_its_mapped_input() {
        let save = action(json!({
            "type": "workflow",
            "workflow": { "namespace": "shop", "name": "save-order", "version": "^1.0" },
            "input": { "id": "{{ item.id }}", "note": "{{ form.note }}", "by": "{{ params.user }}", "kind": "web",
                       "filter": "{{ state.filter }}" },
        }));
        let item = json!({ "id": 12 });
        let (form, params, state) = (json!({ "note": "Hi" }), json!({ "user": "u1" }), json!({ "filter": ["a"] }));
        let scopes = Scopes {
            item: Some(&item),
            form: form.as_object(),
            params: params.as_object(),
            state: state.as_object(),
            ..Default::default()
        };
        let (workflow, input) = save.workflow_call(&scopes).unwrap();
        assert_eq!(&*workflow.name, "save-order");
        assert_eq!(input, json!({ "id": 12, "note": "Hi", "by": "u1", "kind": "web", "filter": ["a"] }));
    }

    /// Workflows refuse null for a number that may be left out.
    #[test]
    fn an_empty_field_of_the_form_is_left_out() {
        let save = action(json!({
            "type": "workflow", "workflow": { "name": "save" },
            "input": { "pages": "{{ form.pages }}", "note": "{{ form.note }}", "of": "{{ item.gone }}", "text": "p{{ form.pages }}",
                       "nested": { "pages": "{{ form.pages }}" } },
        }));
        let form = json!({ "pages": null, "note": "" });
        let scopes = Scopes { form: form.as_object(), ..Default::default() };
        let input = save.workflow_call(&scopes).unwrap().1;
        assert_eq!(input, json!({ "note": "", "of": null, "text": "p", "nested": {} }));
    }

    /// Without this a stored value could be changed but never taken away.
    #[test]
    fn emptying_a_stored_field_of_the_form_sends_null() {
        let save = action(json!({
            "type": "workflow", "workflow": { "name": "save" },
            "input": { "pages": "{{ form.pages }}", "rating": "{{ form.rating }}", "nested": { "pages": "{{ form.pages }}" } },
        }));
        let form = json!({ "pages": null, "rating": null });
        let stored = std::collections::HashSet::from(["pages".to_owned()]);
        let scopes = Scopes { form: form.as_object(), stored: Some(&stored), ..Default::default() };
        assert_eq!(save.workflow_call(&scopes).unwrap().1, json!({ "pages": null, "nested": { "pages": null } }));
    }

    #[test]
    fn an_action_without_input_sends_an_empty_object() {
        let run = action(json!({ "type": "workflow", "workflow": { "name": "sync" } }));
        assert_eq!(run.workflow_call(&Scopes::default()).unwrap().1, json!({}));
        assert!(action(json!({ "type": "close" })).workflow_call(&Scopes::default()).is_none());
    }

    #[test]
    fn code_is_not_an_action() {
        for bad in [
            json!({ "type": "script", "code": "alert(1)" }),
            json!({ "type": "workflow", "workflow": { "name": "a" }, "script": "x" }),
            json!({ "type": "workflow" }),
        ] {
            assert!(serde_json::from_value::<ActionRef>(bad).is_err());
        }
    }

    #[test]
    fn actions_round_trip() {
        for source in [
            json!({ "type": "workflow", "workflow": { "name": "a" }, "confirm": "Delete {{ item.name }}?",
                    "then": [{ "type": "refresh", "sources": ["rows"] }, { "type": "notify", "message": "Done", "tone": "success" },
                             { "type": "close" }, { "type": "resetForm" }, { "type": "showOutput" }] }),
            json!({ "type": "open", "overlay": "edit" }),
            json!({ "type": "setState", "key": "tab", "value": "{{ value }}" }),
            json!({ "type": "navigate", "to": "/plugins/a/pages/b/{{ item.id }}" }),
            json!({ "type": "refresh" }),
        ] {
            assert_eq!(serde_json::to_value(action(source.clone())).unwrap(), source);
        }
    }
}
