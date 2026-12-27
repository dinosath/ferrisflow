//! What the credentials and variables screens say, without a window: how a credential reads in a
//! list, what a form sends, and how a workflow uses a name.

use crate::{Labels, Credential, CredentialDraft, CredentialKind, EncryptionStatus, Plugin, Variable, VariableDraft, Workflow};
use std::collections::BTreeMap;

/// The label of a kind, or its id when the server did not list it.
pub fn kind_label<'a>(kinds: &'a [CredentialKind], id: &'a str) -> &'a str {
    kinds.iter().find(|kind| kind.id == id).map_or(id, |kind| kind.label.as_str())
}

/// One line for a list: the readable fields in the order the kind lists them, then which secrets
/// are saved. A secret's value is never part of it.
pub fn summary(credential: &Credential, kind: Option<&CredentialKind>) -> String {
    let Some(kind) = kind else {
        return String::new();
    };
    let mut parts = kind
        .fields
        .iter()
        .filter(|field| !field.secret && !field.internal)
        .filter_map(|field| credential.fields.get(&field.name))
        .filter(|value| !value.is_empty())
        .cloned()
        .collect::<Vec<_>>();
    let saved = kind
        .fields
        .iter()
        .filter(|field| field.secret && credential.secrets_set.contains(&field.name))
        .map(|field| field.label.to_lowercase())
        .collect::<Vec<_>>();
    if !saved.is_empty() {
        parts.push(format!("{} saved", saved.join(", ")));
    }
    parts.join(" · ")
}

/// The places a credential can be limited to, as `(value, label)`.
pub const SCOPES: [(&str, &str); 4] =
    [("workspace", "Whole workspace"), ("plugin", "One plugin"), ("group", "One workflow group"), ("workflow", "One workflow")];

/// Where a credential may be used, in words.
pub fn scope_label(scope: &str, target: Option<&str>) -> String {
    let what = match scope {
        "plugin" => "Plugin",
        "group" => "Group",
        "workflow" => "Workflow",
        _ => return "Whole workspace".to_owned(),
    };
    match target {
        Some(target) if !target.is_empty() => format!("{what} · {target}"),
        _ => what.to_owned(),
    }
}

/// What a scope can be pointed at: `(value, label)` pairs for each kind of scope.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScopeTargets {
    pub plugins: Vec<(String, String)>,
    pub groups: Vec<(String, String)>,
    pub workflows: Vec<(String, String)>,
}

impl ScopeTargets {
    /// Build the lists from the installed plugins and the saved workflows. A group is the
    /// namespace of a workflow, and a workflow is `namespace/name`.
    pub fn of(plugins: &[Plugin], workflows: &[Workflow]) -> Self {
        let mut found = Self {
            plugins: plugins.iter().map(|plugin| (plugin.uid.clone(), plugin.name.clone())).collect(),
            ..Self::default()
        };
        for workflow in workflows {
            let Ok(definition) = serde_json::from_str::<serde_json::Value>(&workflow.definition_json) else {
                continue;
            };
            let text = |pointer: &str| definition.pointer(pointer).and_then(|v| v.as_str()).filter(|t| !t.is_empty());
            let Some(namespace) = text("/document/namespace") else {
                continue;
            };
            if !found.groups.iter().any(|(value, _)| value == namespace) {
                found.groups.push((namespace.to_owned(), namespace.to_owned()));
            }
            if let Some(name) = text("/document/name") {
                let value = format!("{namespace}/{name}");
                if !found.workflows.iter().any(|(existing, _)| *existing == value) {
                    found.workflows.push((value.clone(), value));
                }
            }
        }
        found.plugins.sort();
        found.groups.sort();
        found.workflows.sort();
        found
    }

    /// The choices for a scope kind. `keep` is a target already saved, offered even when it is no
    /// longer known, so editing a credential never silently moves it.
    pub fn choices(&self, scope: &str, keep: Option<&str>) -> Vec<(String, String)> {
        let mut choices = match scope {
            "plugin" => self.plugins.clone(),
            "group" => self.groups.clone(),
            "workflow" => self.workflows.clone(),
            _ => Vec::new(),
        };
        if let Some(keep) = keep.filter(|keep| !keep.is_empty() && scope != "workspace")
            && !choices.iter().any(|(value, _)| value == keep)
        {
            choices.insert(0, (keep.to_owned(), format!("{keep} (not found)")));
        }
        choices
    }
}

/// A credential draft from what was typed. A blank description is no description. Blank fields
/// are left out, so an empty secret keeps the saved one and an empty option takes its default.
pub fn credential_draft(
    name: &str, kind: &str, description: &str, typed: &BTreeMap<String, String>, scope: &str, target: &str,
) -> CredentialDraft {
    let target = target.trim();
    CredentialDraft {
        scope: Some(scope.to_owned()).filter(|scope| scope != "workspace" && !scope.is_empty()),
        scope_target: Some(target.to_owned()).filter(|target| !target.is_empty() && scope != "workspace"),
        name: name.trim().to_owned(),
        kind: kind.to_owned(),
        description: Some(description.trim().to_owned()).filter(|text| !text.is_empty()),
        fields: typed
            .iter()
            .filter(|(_, value)| !value.trim().is_empty())
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect(),
        labels: Labels::default(),
    }
}

/// A variable draft from what was typed. An empty value is sent as none, which keeps a saved
/// secret as it is.
pub fn variable_draft(name: &str, value: &str, secret: bool, description: &str) -> VariableDraft {
    VariableDraft {
        name: name.trim().to_owned(),
        value: Some(value.to_owned()).filter(|text| !text.is_empty()),
        secret,
        description: Some(description.trim().to_owned()).filter(|text| !text.is_empty()),
        labels: Labels::default(),
    }
}

/// Labels as typed: each list separated by commas.
pub fn labels(tags: &str, mime_types: &str, schemas: &str, default_for: &str) -> Labels {
    let list = |text: &str| {
        text.split(',').map(str::trim).filter(|item| !item.is_empty()).map(str::to_owned).collect::<Vec<_>>()
    };
    Labels {
        tags: list(tags),
        mime_types: list(mime_types),
        schemas: list(schemas),
        default_for: list(default_for),
    }
}

/// The line that shows a row's labels. `None` when it has none.
pub fn labels_line(labels: &Labels) -> Option<String> {
    let parts = [
        ("Default for", &labels.default_for),
        ("Tags", &labels.tags),
        ("MIME", &labels.mime_types),
        ("Schema", &labels.schemas),
    ]
    .into_iter()
    .filter(|(_, list)| !list.is_empty())
    .map(|(title, list)| format!("{title}: {}", list.join(", ")))
    .collect::<Vec<_>>();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// The value column of a variable: the value, or a mask for a secret.
pub fn variable_value(variable: &Variable) -> String {
    if variable.secret {
        "Hidden".to_owned()
    } else {
        variable.value.clone().unwrap_or_default()
    }
}

/// The line that says which key protects the secrets, or why none does.
pub fn key_line(status: &EncryptionStatus) -> String {
    match (&status.key_id, &status.problem) {
        (Some(id), _) if status.previous_keys > 0 => {
            format!("Encrypted with key {id}. An older key is still kept, so older backups can be read.")
        }
        (Some(id), _) => format!("Encrypted with key {id}."),
        (None, Some(problem)) => format!("Secrets cannot be saved yet. {problem}"),
        (None, None) => "Secrets cannot be saved yet: there is no master key.".to_owned(),
    }
}

/// How a workflow reads a name, for the hint shown on the screens.
pub fn how_to_use(name: &str) -> String {
    format!("use: {{ secrets: [{name}] }}  then  ${{ $secrets.{name} }}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CredentialField, CredentialFieldType};

    fn field(name: &str, label: &str, secret: bool, internal: bool) -> CredentialField {
        CredentialField {
            name: name.into(),
            label: label.into(),
            kind: CredentialFieldType::Text,
            secret,
            required: false,
            default: None,
            options: vec![],
            help: None,
            internal,
        }
    }

    fn smtp() -> CredentialKind {
        CredentialKind {
            connection: false,
            id: "smtp".into(),
            label: "SMTP".into(),
            summary: String::new(),
            primary: "password".into(),
            fields: vec![
                field("host", "Host", false, false),
                field("username", "User name", false, false),
                field("password", "Password", true, false),
                field("expires_at", "Expires at", false, true),
            ],
        }
    }

    fn credential(fields: &[(&str, &str)], secrets: &[&str]) -> Credential {
        Credential {
            labels: Default::default(),
            id: 1,
            name: "mail".into(),
            kind: "smtp".into(),
            description: None,
            fields: fields.iter().map(|(k, v)| ((*k).into(), (*v).into())).collect(),
            secrets_set: secrets.iter().map(|s| (*s).into()).collect(),
            scope: "workspace".into(),
            scope_target: None,
        }
    }

    #[test]
    fn a_summary_lists_readable_fields_in_kind_order_and_names_saved_secrets() {
        let credential = credential(&[("username", "me"), ("host", "mail.example.com"), ("expires_at", "99")], &["password"]);
        let line = summary(&credential, Some(&smtp()));
        assert_eq!(line, "mail.example.com · me · password saved");
        assert!(!line.contains("99"), "internal fields stay out");
    }

    #[test]
    fn a_summary_says_nothing_secret_when_no_secret_is_saved() {
        assert_eq!(summary(&credential(&[("host", "h")], &[]), Some(&smtp())), "h");
        assert_eq!(summary(&credential(&[], &[]), None), "");
    }

    #[test]
    fn a_kind_shows_by_label_or_falls_back_to_its_id() {
        assert_eq!(kind_label(&[smtp()], "smtp"), "SMTP");
        assert_eq!(kind_label(&[smtp()], "legacy"), "legacy");
    }

    #[test]
    fn a_credential_draft_drops_blank_fields_so_secrets_are_kept() {
        let typed = [("host", " h "), ("password", ""), ("username", "  ")]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect();
        let draft = credential_draft(" mail ", "smtp", "  ", &typed, "workspace", "ignored");
        assert_eq!(draft.name, "mail");
        assert_eq!(draft.description, None);
        assert_eq!(draft.fields.len(), 1);
        // A typed value is sent as typed: a space inside a password counts.
        assert_eq!(draft.fields["host"], " h ");
    }

    #[test]
    fn a_variable_draft_sends_no_value_when_none_was_typed() {
        assert_eq!(variable_draft("a", "", true, "").value, None);
        assert_eq!(variable_draft(" a ", "v", false, " note ").name, "a");
        assert_eq!(variable_draft("a", "v", false, " note ").description.as_deref(), Some("note"));
    }

    #[test]
    fn a_secret_variable_never_shows_its_value_in_a_list() {
        let variable = |secret, value: Option<&str>| Variable {
            labels: Default::default(),
            id: 1,
            name: "a".into(),
            value: value.map(str::to_owned),
            secret,
            description: None,
        };
        assert_eq!(variable_value(&variable(true, Some("leaked?"))), "Hidden");
        assert_eq!(variable_value(&variable(false, Some("eu"))), "eu");
    }

    #[test]
    fn a_draft_keeps_a_scope_only_when_it_is_limited() {
        let typed = BTreeMap::new();
        let wide = credential_draft("a", "bearer", "", &typed, "workspace", "left over");
        assert_eq!((wide.scope, wide.scope_target), (None, None));
        let narrow = credential_draft("a", "bearer", "", &typed, "group", " sales ");
        assert_eq!((narrow.scope.as_deref(), narrow.scope_target.as_deref()), (Some("group"), Some("sales")));
        assert_eq!(scope_label("workspace", None), "Whole workspace");
        assert_eq!(scope_label("workflow", Some("sales/sync")), "Workflow · sales/sync");
        assert_eq!(scope_label("plugin", None), "Plugin");
    }

    #[test]
    fn scope_targets_come_from_plugins_and_workflow_namespaces() {
        let workflow = |id, namespace: &str, name: &str| Workflow {
            id,
            name: name.into(),
            description: None,
            active: true,
            version: 1,
            definition_json: serde_json::json!({ "document": { "namespace": namespace, "name": name } }).to_string(),
            created_at: String::new(),
            last_updated: String::new(),
        };
        let plugin = Plugin {
            uid: "acme.crm".into(),
            name: "CRM".into(),
            version: "1".into(),
            description: None,
            manifest: serde_json::Value::Null,
            files: serde_json::Value::Null,
            source_url: None,
            enabled: true,
            visibility: "private".into(),
        };
        let mut broken = workflow(3, "x", "y");
        broken.definition_json = "not json".into();
        let found = ScopeTargets::of(&[plugin], &[workflow(1, "sales", "sync"), workflow(2, "sales", "report"), broken]);
        assert_eq!(found.plugins, [("acme.crm".to_owned(), "CRM".to_owned())]);
        assert_eq!(found.groups, [("sales".to_owned(), "sales".to_owned())]);
        let names = found.workflows.iter().map(|(value, _)| value.as_str()).collect::<Vec<_>>();
        assert_eq!(names, ["sales/report", "sales/sync"]);
        assert!(found.choices("workspace", Some("x")).is_empty());
        // A saved target that is gone is still offered, so editing does not move it.
        let kept = found.choices("group", Some("retired"));
        assert_eq!(kept[0], ("retired".to_owned(), "retired (not found)".to_owned()));
        assert_eq!(found.choices("group", Some("sales")).len(), 1);
    }

    #[test]
    fn the_key_line_names_the_key_or_says_why_there_is_none() {
        let status = |key: Option<&str>, previous, problem: Option<&str>| EncryptionStatus {
            key_id: key.map(str::to_owned),
            previous_keys: previous,
            can_rotate: true,
            problem: problem.map(str::to_owned),
            note: None,
        };
        assert_eq!(key_line(&status(Some("ab12"), 0, None)), "Encrypted with key ab12.");
        assert!(key_line(&status(Some("ab12"), 1, None)).contains("older key is still kept"));
        assert_eq!(
            key_line(&status(None, 0, Some("Set FERRISFLOW_MASTER_KEY."))),
            "Secrets cannot be saved yet. Set FERRISFLOW_MASTER_KEY."
        );
        assert!(key_line(&status(None, 0, None)).contains("no master key"));
    }

    #[test]
    fn the_usage_hint_names_the_declaration_and_the_expression() {
        assert_eq!(how_to_use("github"), "use: { secrets: [github] }  then  ${ $secrets.github }");
    }
}
