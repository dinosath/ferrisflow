//! What a plugin provides, counted the way the plugin screen lists it.
//!
//! A plugin's manifest declares its content types under `resources`, and the workflows it
//! installs carry the plugin id in their definition, so they are found by searching the
//! installed workflows rather than the manifest.

use crate::types::Workflow;
use serde_json::{Value, json};

/// The content types a plugin brings: `content-type` resources in its manifest, and the
/// `database.contentTypes` list some manifests use instead.
pub fn database_schemas(manifest: &Value) -> Vec<Value> {
    let from_resources = manifest
        .get("resources")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|resource| resource.get("type").and_then(Value::as_str) == Some("content-type"))
        .map(|resource| resource.get("definition").cloned().unwrap_or_else(|| resource.clone()));
    let from_database = manifest
        .get("database")
        .and_then(|database| database.get("contentTypes").or_else(|| database.get("content_types")))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .cloned();
    from_resources.chain(from_database).collect()
}

/// The installed workflows that belong to a plugin, as the plugin screen names them.
pub fn workflows_of(plugin: &str, workflows: &[Workflow]) -> Vec<Value> {
    workflows
        .iter()
        .filter(|workflow| plugin_of(&workflow.definition_json).as_deref() == Some(plugin))
        .map(|workflow| json!({ "name": workflow.name }))
        .collect()
}

/// The plugin id a workflow definition records in `document.metadata.ferrisflow.plugin`.
fn plugin_of(definition_json: &str) -> Option<String> {
    let definition: Value = serde_json::from_str(definition_json).ok()?;
    definition.pointer("/document/metadata/ferrisflow/plugin")?.as_str().map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workflow(name: &str, plugin: Option<&str>) -> Workflow {
        let metadata = match plugin {
            Some(plugin) => json!({ "ferrisflow": { "plugin": plugin } }),
            None => json!({}),
        };
        let definition = json!({ "document": { "name": name, "metadata": metadata }, "do": [] });
        Workflow {
            id: 1,
            name: name.into(),
            description: None,
            active: true,
            version: 1,
            definition_json: definition.to_string(),
            created_at: String::new(),
            last_updated: String::new(),
        }
    }

    #[test]
    fn a_content_type_resource_counts_as_a_database_schema() {
        let manifest = json!({
            "resources": [
                { "type": "content-type", "definition": { "uid": "novels" } },
                { "type": "workflow", "definition": { "name": "other" } }
            ]
        });
        let schemas = database_schemas(&manifest);
        assert_eq!(schemas.len(), 1);
        assert_eq!(schemas[0]["uid"], "novels");
    }

    #[test]
    fn the_database_section_still_counts_when_a_manifest_uses_it() {
        let manifest = json!({ "database": { "contentTypes": [{ "uid": "a" }, { "uid": "b" }] } });
        assert_eq!(database_schemas(&manifest).len(), 2);
    }

    #[test]
    fn a_manifest_without_schemas_has_none() {
        assert!(database_schemas(&json!({ "id": "x" })).is_empty());
    }

    #[test]
    fn only_the_plugins_own_workflows_are_counted() {
        let workflows = [
            workflow("novels-list", Some("example.novels")),
            workflow("novels-create", Some("example.novels")),
            workflow("daily", Some("ferrisflow.content-types")),
            workflow("manual", None),
        ];
        let listed = workflows_of("example.novels", &workflows);
        assert_eq!(listed, vec![json!({ "name": "novels-list" }), json!({ "name": "novels-create" })]);
    }

    #[test]
    fn a_workflow_with_broken_json_is_skipped() {
        let mut broken = workflow("x", Some("example.novels"));
        broken.definition_json = "not json".into();
        assert!(workflows_of("example.novels", &[broken]).is_empty());
    }
}
