//! What a plugin provides, counted the way the plugin screen lists it.
//!
//! A plugin's manifest declares its content types under `resources`, and the workflows it
//! installs carry the plugin id in their definition, so they are found by searching the
//! installed workflows rather than the manifest.

use crate::types::{MenuItem, Workflow};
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

/// The menu entries of every enabled plugin in the order the navigation lists them: by plugin name, then by
/// the order the plugin declared them. An entry repeated within a plugin is listed once.
pub fn menu_in_order(items: &[MenuItem]) -> Vec<MenuItem> {
    let mut sorted: Vec<MenuItem> = items.to_vec();
    sorted.sort_by(|a, b| {
        (a.plugin_name.to_lowercase(), &a.plugin_uid, a.position).cmp(&(b.plugin_name.to_lowercase(), &b.plugin_uid, b.position))
    });
    let mut seen = std::collections::HashSet::new();
    sorted.retain(|item| seen.insert((item.plugin_uid.clone(), item.label.clone(), item.path.clone())));
    sorted
}

/// The installed workflows that belong to a plugin, as the plugin screen names them.
pub fn workflows_of(plugin: &str, workflows: &[Workflow]) -> Vec<Value> {
    workflows
        .iter()
        .filter(|workflow| plugin_of(&workflow.definition_json).as_deref() == Some(plugin))
        .map(|workflow| json!({ "name": workflow.name }))
        .collect()
}

/// What a package would add, read from the package before anything is installed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PackagePreview {
    pub name: String,
    pub version: String,
    pub workflows: usize,
    pub tables: usize,
    pub pages: usize,
    pub views: usize,
    pub menu_items: usize,
    pub widgets: usize,
    pub themes: usize,
    /// Whether anyone can view its pages once it is installed.
    pub public: bool,
}

impl PackagePreview {
    /// "53 workflows · 2 tables · 1 page", or `None` when the package adds nothing countable.
    pub fn summary(&self) -> Option<String> {
        let parts: Vec<String> = [
            (self.workflows, "workflow"),
            (self.tables, "table"),
            (self.pages, "page"),
            (self.views, "view"),
            (self.menu_items, "menu item"),
            (self.widgets, "widget"),
            (self.themes, "theme"),
        ]
        .into_iter()
        .filter(|(number, _)| *number > 0)
        .map(|(number, noun)| format!("{number} {noun}{}", if number == 1 { "" } else { "s" }))
        .collect();
        (!parts.is_empty()).then(|| parts.join(" · "))
    }
}

/// Reads the preview of a package, which is either `{ "manifest": … }` or a bare manifest.
/// `None` when it isn't a plugin: not an object, or without a name or id.
pub fn package_preview(package: &Value) -> Option<PackagePreview> {
    let manifest = package.get("manifest").filter(|value| value.is_object()).unwrap_or(package);
    manifest.as_object()?;
    let meta = manifest.get("plugin").filter(|value| value.is_object()).unwrap_or(manifest);
    let text = |keys: &[&str]| keys.iter().find_map(|key| meta.get(*key).and_then(Value::as_str)).map(str::to_owned);
    let name = text(&["name", "title", "id", "uid"])?;
    let list = |key: &str| manifest.get(key).and_then(Value::as_array).map_or(0, Vec::len);
    let resources = |kind: &str| {
        manifest
            .get("resources")
            .and_then(Value::as_array)
            .map_or(0, |all| all.iter().filter(|r| r.get("type").and_then(Value::as_str) == Some(kind)).count())
    };
    Some(PackagePreview {
        name,
        version: text(&["version"]).unwrap_or_default(),
        workflows: list("workflows") + resources("workflow"),
        tables: database_schemas(manifest).len(),
        pages: list("pages"),
        views: list("views"),
        menu_items: list("menuItems") + list("menu_items"),
        widgets: list("widgets"),
        themes: list("themes"),
        public: [manifest, meta].iter().find_map(|part| part.get("visibility")?.as_str()) == Some("public"),
    })
}

/// The plugin id a workflow definition records in `document.metadata.ferrisflow.plugin`.
fn plugin_of(definition_json: &str) -> Option<String> {
    let definition: Value = serde_json::from_str(definition_json).ok()?;
    definition.pointer("/document/metadata/ferrisflow/plugin")?.as_str().map(str::to_owned)
}

/// Packs a plugin folder into one package: its `plugin.json` is the manifest, and every other
/// file in the folder is bundled under its relative path. Hidden entries such as `.git` are left out.
#[cfg(not(target_family = "wasm"))]
pub fn read_plugin_folder(root: &std::path::Path) -> Result<String, String> {
    let manifest = std::fs::read_to_string(root.join("plugin.json"))
        .map_err(|_| "The folder has no plugin.json at its top level.".to_owned())?;
    let mut package = match serde_json::from_str::<Value>(&manifest) {
        Ok(Value::Object(map)) => map,
        _ => return Err("plugin.json must be a JSON object.".to_owned()),
    };
    let mut files = serde_json::Map::new();
    collect_plugin_files(root, root, &mut files)?;
    package.insert("files".to_owned(), Value::Object(files));
    serde_json::to_string(&package).map_err(|error| error.to_string())
}

#[cfg(not(target_family = "wasm"))]
fn collect_plugin_files(
    root: &std::path::Path, dir: &std::path::Path, files: &mut serde_json::Map<String, Value>,
) -> Result<(), String> {
    let entries = std::fs::read_dir(dir).map_err(|error| error.to_string())?;
    for entry in entries {
        let entry = entry.map_err(|error| error.to_string())?;
        if entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        let file_type = entry.file_type().map_err(|error| error.to_string())?;
        let path = entry.path();
        if file_type.is_dir() {
            collect_plugin_files(root, &path, files)?;
        } else if file_type.is_file() {
            if files.len() >= 100 {
                return Err("A plugin bundle may contain at most 100 files.".to_owned());
            }
            let relative = path.strip_prefix(root).map_err(|error| error.to_string())?;
            let key = relative.components().map(|part| part.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
            let text = std::fs::read_to_string(&path).map_err(|_| format!("{key} isn’t a text file."))?;
            files.insert(key, Value::String(text));
        }
    }
    Ok(())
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
                { "type": "content-type", "definition": { "uid": "books" } },
                { "type": "workflow", "definition": { "name": "other" } }
            ]
        });
        let schemas = database_schemas(&manifest);
        assert_eq!(schemas.len(), 1);
        assert_eq!(schemas[0]["uid"], "books");
    }

    #[test]
    fn the_database_section_still_counts_when_a_manifest_uses_it() {
        let manifest = json!({ "database": { "contentTypes": [{ "uid": "a" }, { "uid": "b" }] } });
        assert_eq!(database_schemas(&manifest).len(), 2);
    }

    #[test]
    fn a_package_previews_what_it_adds() {
        let package = json!({
            "manifest": {
                "plugin": { "id": "example.books", "name": "Books", "version": "1.2.0" },
                "workflows": [{}, {}],
                "resources": [
                    { "type": "content-type", "definition": { "uid": "books" } },
                    { "type": "workflow", "definition": {} }
                ],
                "pages": [{}],
                "widgets": [{}],
                "themes": [{}, {}],
                "menuItems": [{}]
            }
        });
        let preview = package_preview(&package).expect("a plugin");
        assert_eq!((preview.name.as_str(), preview.version.as_str()), ("Books", "1.2.0"));
        assert_eq!((preview.workflows, preview.tables, preview.pages, preview.menu_items), (3, 1, 1, 1));
        assert_eq!(preview.themes, 2);
        assert_eq!(preview.summary().as_deref(), Some("3 workflows · 1 table · 1 page · 1 menu item · 1 widget · 2 themes"));
    }

    #[test]
    fn a_package_previews_whether_anyone_can_view_it() {
        let public = |package: Value| package_preview(&package).expect("a plugin").public;
        assert!(public(json!({ "manifest": { "name": "Books", "visibility": "public" } })));
        assert!(public(json!({ "plugin": { "name": "Books", "visibility": "public" } })));
        assert!(!public(json!({ "name": "Notes" })));
        assert!(!public(json!({ "visibility": "private", "plugin": { "name": "Notes", "visibility": "public" } })));
    }

    #[test]
    fn a_bare_manifest_previews_and_a_non_plugin_does_not() {
        assert_eq!(package_preview(&json!({ "name": "Tiny", "version": "1" })).unwrap().summary(), None);
        assert!(package_preview(&json!({ "views": [] })).is_none());
        assert!(package_preview(&json!([1, 2])).is_none());
    }

    #[test]
    fn a_manifest_without_schemas_has_none() {
        assert!(database_schemas(&json!({ "id": "x" })).is_empty());
    }

    #[test]
    fn only_the_plugins_own_workflows_are_counted() {
        let workflows = [
            workflow("books-list", Some("example.books")),
            workflow("books-create", Some("example.books")),
            workflow("daily", Some("ferrisflow.content-types")),
            workflow("manual", None),
        ];
        let listed = workflows_of("example.books", &workflows);
        assert_eq!(listed, vec![json!({ "name": "books-list" }), json!({ "name": "books-create" })]);
    }

    #[test]
    fn a_workflow_with_broken_json_is_skipped() {
        let mut broken = workflow("x", Some("example.books"));
        broken.definition_json = "not json".into();
        assert!(workflows_of("example.books", &[broken]).is_empty());
    }

    fn entry(plugin: &str, name: &str, label: &str, position: usize) -> MenuItem {
        MenuItem {
            plugin_uid: plugin.into(),
            plugin_name: name.into(),
            label: label.into(),
            path: "/plugins".into(),
            icon: None,
            position,
        }
    }

    #[test]
    fn menu_entries_follow_the_plugin_name_then_their_declared_order_and_drop_repeats() {
        let items = [
            entry("b.two", "beta", "Second", 1),
            entry("b.two", "beta", "First", 0),
            entry("a.one", "Alpha", "Only", 0),
            entry("a.one", "Alpha", "Only", 3),
        ];
        let labels: Vec<String> = menu_in_order(&items).into_iter().map(|item| item.label).collect();
        assert_eq!(labels, ["Only", "First", "Second"]);
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
mod folder_tests {
    use super::read_plugin_folder;
    use serde_json::Value;

    #[test]
    fn a_folder_becomes_one_package_with_its_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join("plugin.json"), r#"{"id":"demo","name":"Demo","views":[{"$file":"views/list.json"}]}"#)
            .unwrap();
        std::fs::create_dir_all(root.join("views")).unwrap();
        std::fs::write(root.join("views/list.json"), "[]").unwrap();
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::write(root.join(".git/config"), "secret").unwrap();

        let package: Value = serde_json::from_str(&read_plugin_folder(root).unwrap()).unwrap();

        assert_eq!(package["id"], "demo");
        assert_eq!(package["name"], "Demo");
        assert_eq!(package["files"]["views/list.json"], "[]");
        assert!(package["files"].get(".git/config").is_none());
    }

    #[test]
    fn a_folder_without_a_manifest_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("readme.md"), "hi").unwrap();
        let error = read_plugin_folder(dir.path()).unwrap_err();
        assert!(error.contains("plugin.json"), "{error}");
    }
}
