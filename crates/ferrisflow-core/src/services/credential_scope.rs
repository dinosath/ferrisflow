//! Where a credential may be used: anywhere in the workspace, or only by one plugin, one group
//! of workflows (an OWS namespace) or one workflow.

use crate::{CoreError, CoreResult};
use serde_json::Value;

pub const WORKSPACE: &str = "workspace";
pub const PLUGIN: &str = "plugin";
pub const GROUP: &str = "group";
pub const WORKFLOW: &str = "workflow";

/// What a running workflow is: the plugin it belongs to, its namespace, and its namespace and
/// name together. The default is a workflow that is nothing in particular, which only the
/// workspace scope reaches.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Context {
    pub plugin: Option<String>,
    pub group: Option<String>,
    pub workflow: Option<String>,
}

impl Context {
    /// Read it from a workflow definition.
    pub fn of(definition: &Value) -> Self {
        let text = |pointer: &str| {
            definition.pointer(pointer).and_then(Value::as_str).filter(|text| !text.is_empty()).map(str::to_owned)
        };
        let group = text("/document/namespace");
        let workflow = group.as_ref().zip(text("/document/name")).map(|(group, name)| format!("{group}/{name}"));
        Self { plugin: text("/document/metadata/ferrisflow/plugin"), group, workflow }
    }
}

/// Where a credential can be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Scope {
    Workspace,
    Plugin(String),
    Group(String),
    Workflow(String),
}

impl Scope {
    /// Check what a person chose. Anything but the workspace needs a target.
    pub fn parse(kind: Option<&str>, target: Option<&str>) -> CoreResult<Self> {
        let target = target.map(str::trim).filter(|target| !target.is_empty());
        let need = |what: &str| {
            target
                .map(str::to_owned)
                .ok_or_else(|| CoreError::Invalid(format!("Choose the {what} this credential is limited to.")))
        };
        match kind.map(str::trim).filter(|kind| !kind.is_empty()).unwrap_or(WORKSPACE) {
            WORKSPACE => Ok(Self::Workspace),
            PLUGIN => need("plugin").map(Self::Plugin),
            GROUP => need("group").map(Self::Group),
            WORKFLOW => {
                let workflow = need("workflow")?;
                match workflow.split_once('/') {
                    Some((group, name)) if !group.is_empty() && !name.is_empty() && !name.contains('/') => {
                        Ok(Self::Workflow(workflow))
                    }
                    _ => Err(CoreError::Invalid("A workflow is named as namespace/name.".into())),
                }
            }
            other => Err(CoreError::Invalid(format!(
                "`{other}` is not a scope. Use workspace, plugin, group or workflow."
            ))),
        }
    }

    /// What is stored: the kind, and the target when there is one.
    pub fn parts(&self) -> (&'static str, Option<&str>) {
        match self {
            Self::Workspace => (WORKSPACE, None),
            Self::Plugin(target) => (PLUGIN, Some(target)),
            Self::Group(target) => (GROUP, Some(target)),
            Self::Workflow(target) => (WORKFLOW, Some(target)),
        }
    }

    /// Whether a workflow in `context` may read a credential with this scope.
    pub fn allows(&self, context: &Context) -> bool {
        match self {
            Self::Workspace => true,
            Self::Plugin(target) => context.plugin.as_ref() == Some(target),
            Self::Group(target) => context.group.as_ref() == Some(target),
            Self::Workflow(target) => context.workflow.as_ref() == Some(target),
        }
    }

    /// How an error names it.
    pub fn describe(&self) -> String {
        match self {
            Self::Workspace => "the workspace".into(),
            Self::Plugin(target) => format!("the plugin {target}"),
            Self::Group(target) => format!("the group {target}"),
            Self::Workflow(target) => format!("the workflow {target}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn context(plugin: Option<&str>, namespace: &str, name: &str) -> Context {
        Context::of(&json!({
            "document": { "namespace": namespace, "name": name,
                "metadata": plugin.map(|plugin| json!({ "ferrisflow": { "plugin": plugin } })) }
        }))
    }

    #[test]
    fn a_context_is_read_from_the_definition() {
        let found = context(Some("acme.crm"), "sales", "sync");
        assert_eq!(found.plugin.as_deref(), Some("acme.crm"));
        assert_eq!(found.group.as_deref(), Some("sales"));
        assert_eq!(found.workflow.as_deref(), Some("sales/sync"));
        assert_eq!(Context::of(&json!({})), Context::default());
    }

    #[test]
    fn each_scope_reaches_only_what_it_names() {
        let sync = context(Some("acme.crm"), "sales", "sync");
        let other = context(None, "sales", "report");
        let elsewhere = context(Some("acme.mail"), "ops", "sync");
        for (scope, reaches) in [
            (Scope::Workspace, [true, true, true]),
            (Scope::Plugin("acme.crm".into()), [true, false, false]),
            (Scope::Group("sales".into()), [true, true, false]),
            (Scope::Workflow("sales/sync".into()), [true, false, false]),
        ] {
            let got = [&sync, &other, &elsewhere].map(|context| scope.allows(context));
            assert_eq!(got, reaches, "{scope:?}");
        }
        assert!(Scope::Workspace.allows(&Context::default()));
        assert!(!Scope::Group("sales".into()).allows(&Context::default()));
    }

    #[test]
    fn a_scope_needs_its_target_and_a_known_kind() {
        assert_eq!(Scope::parse(None, None).unwrap(), Scope::Workspace);
        assert_eq!(Scope::parse(Some("workspace"), Some("ignored")).unwrap(), Scope::Workspace);
        assert_eq!(Scope::parse(Some("group"), Some(" sales ")).unwrap(), Scope::Group("sales".into()));
        for (kind, target) in [("plugin", ""), ("group", "  "), ("workflow", ""), ("workflow", "nodash"), ("workflow", "a/"), ("workflow", "a/b/c")] {
            assert!(Scope::parse(Some(kind), Some(target)).is_err(), "{kind} {target}");
        }
        assert!(Scope::parse(Some("team"), Some("x")).is_err());
        let scope = Scope::parse(Some("workflow"), Some("sales/sync")).unwrap();
        assert_eq!(scope.parts(), ("workflow", Some("sales/sync")));
    }
}
