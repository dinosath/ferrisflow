//! Moving workflows in and out as OWS documents (JSON or YAML).

use serde_json::Value;

/// A workflow read from an OWS file, ready to be stored.
#[derive(Clone, Debug, PartialEq)]
pub struct ImportedWorkflow {
    pub name: String,
    pub description: Option<String>,
    pub version: i32,
    pub definition_json: String,
}

/// Read an OWS document from JSON or YAML text. Errors say what is wrong with the file.
pub fn parse_workflow(raw: &str) -> Result<ImportedWorkflow, String> {
    let value: Value = serde_json::from_str(raw)
        .or_else(|_| serde_yaml::from_str(raw))
        .map_err(|error| format!("This isn’t valid OWS JSON or YAML: {error}"))?;
    if !value["document"].is_object() || !value["do"].is_array() {
        return Err("This file isn’t an OWS workflow. It needs a document and a do list.".into());
    }
    let name = value["document"]["name"]
        .as_str()
        .filter(|name| !name.trim().is_empty())
        .ok_or("The OWS document needs a name.")?
        .to_owned();
    // The stored version is the major number of the document's semantic version.
    let version = value["document"]["version"]
        .as_str()
        .and_then(|version| version.split('.').next())
        .and_then(|major| major.parse().ok())
        .filter(|version| *version > 0)
        .unwrap_or(1);
    Ok(ImportedWorkflow {
        name,
        description: value["document"]["summary"].as_str().map(str::to_owned),
        version,
        definition_json: serde_json::to_string_pretty(&value).map_err(|error| error.to_string())?,
    })
}

/// The definition as YAML, for export.
pub fn to_yaml(definition_json: &str) -> String {
    serde_json::from_str::<Value>(definition_json)
        .ok()
        .and_then(|value| serde_yaml::to_string(&value).ok())
        .unwrap_or_else(|| "{}\n".to_owned())
}

/// A file name that is safe on every platform, from a workflow name.
pub fn file_name(workflow_name: &str, extension: &str) -> String {
    let stem: String = workflow_name
        .trim()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') { c } else { '-' })
        .collect();
    let stem = stem.trim_matches('-');
    format!("{}.{extension}", if stem.is_empty() { "workflow" } else { stem })
}

#[cfg(test)]
mod tests {
    use super::*;

    const YAML: &str = "document:\n  name: hello\n  version: 2.1.0\n  summary: Says hello\ndo:\n  - start:\n      set:\n        x: 1\n";

    #[test]
    fn imports_yaml_and_json() {
        let imported = parse_workflow(YAML).unwrap();
        assert_eq!((imported.name.as_str(), imported.version), ("hello", 2));
        assert_eq!(imported.description.as_deref(), Some("Says hello"));
        let again = parse_workflow(&imported.definition_json).unwrap();
        assert_eq!(again.name, "hello");
    }

    #[test]
    fn explains_why_a_file_is_not_a_workflow() {
        assert!(parse_workflow("{\"hello\":1}").unwrap_err().contains("OWS workflow"));
        assert!(parse_workflow("document: {}\ndo: []").unwrap_err().contains("needs a name"));
        assert!(parse_workflow("::: not yaml or json :::\n  - [").unwrap_err().contains("valid"));
    }

    #[test]
    fn exports_yaml_that_imports_back() {
        let imported = parse_workflow(YAML).unwrap();
        assert_eq!(parse_workflow(&to_yaml(&imported.definition_json)).unwrap().name, "hello");
    }

    #[test]
    fn file_names_are_safe() {
        assert_eq!(file_name("My flow / v2", "json"), "My-flow---v2.json");
        assert_eq!(file_name("  ", "yaml"), "workflow.yaml");
    }
}
