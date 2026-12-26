//! Connections in Settings, and the workflows that use them by default or by choice.

use ferrisflow_core::services::labels::Labels;
use ferrisflow_core::services::secrets::CredentialInput;
use ferrisflow_core::{Core, OpenOptions};
use serde_json::{Value, json};
use std::path::PathBuf;

struct Store {
    core: Core,
    folder: PathBuf,
}

impl Drop for Store {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

async fn store(name: &str) -> Store {
    let folder = std::env::temp_dir().join(format!("ferrisflow-connections-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let core = Core::open(OpenOptions::sqlite_file(folder.join("app.db"))).await.unwrap();
    Store { core, folder }
}

impl Store {
    fn sqlite(&self, name: &str, default_for: &[&str], tags: &[&str]) -> CredentialInput {
        let file = self.folder.join(format!("{name}.sqlite"));
        CredentialInput {
            name: name.into(),
            kind: "database".into(),
            fields: [("engine", "sqlite".to_owned()), ("database", file.display().to_string())]
                .into_iter()
                .map(|(k, v)| (k.to_owned(), v))
                .collect(),
            labels: Labels {
                tags: tags.iter().map(|t| (*t).to_owned()).collect(),
                default_for: default_for.iter().map(|t| (*t).to_owned()).collect(),
                ..Labels::default()
            },
            ..CredentialInput::default()
        }
    }

    /// The names of the database files a node with these settings wrote to.
    async fn run(&self, call: &str, connection: Value) -> Value {
        let mut with = json!({ "operation": "executeQuery", "query": "SELECT file FROM pragma_database_list" });
        if !connection.is_null() {
            with["connection"] = connection;
        }
        let definition = json!({
            "document": { "dsl": "1.0.3", "namespace": "tests", "name": "c", "version": "1.0.0" },
            "do": [{ "node": { "call": call, "with": with } }],
        });
        let request = serde_json::from_value(json!({ "definition_json": definition.to_string(), "input": {} })).unwrap();
        let run = self.core.workflows().run(request).await.unwrap();
        if run["success"] != true {
            return run["error"].clone();
        }
        let file = run["output"][0]["file"].as_str().unwrap_or_default();
        json!(PathBuf::from(file).file_stem().and_then(|stem| stem.to_str()))
    }
}

#[tokio::test]
async fn a_node_uses_the_default_connection_or_the_one_it_names() {
    let store = store("choose").await;
    let secrets = store.core.secrets();
    secrets.create_credential(store.sqlite("first", &["sqlite"], &["reports"])).await.unwrap();
    secrets.create_credential(store.sqlite("second", &["database"], &["audit"])).await.unwrap();

    assert_eq!(store.run("core.sqlite", Value::Null).await, "first");
    assert_eq!(store.run("core.sqlite", json!("default")).await, "first");
    assert_eq!(store.run("core.sqlite", json!("second")).await, "second");
    assert_eq!(store.run("core.sqlite", json!({ "tag": "audit" })).await, "second");
    // `core.database` asks for the default database, whatever its engine.
    assert_eq!(store.run("core.database", json!("default")).await, "second");
    let missing = store.run("core.sqlite", json!({ "tag": "nothing" })).await;
    assert!(missing.as_str().unwrap().contains("nothing"), "{missing}");
}

#[tokio::test]
async fn a_default_has_one_holder() {
    let store = store("one").await;
    let secrets = store.core.secrets();
    let first = secrets.create_credential(store.sqlite("first", &["sqlite", "database"], &[])).await.unwrap();
    secrets.create_credential(store.sqlite("second", &["sqlite"], &[])).await.unwrap();

    let all = secrets.credentials().await.unwrap();
    let held = |name: &str| all.iter().find(|c| c.name == name).unwrap().labels.default_for.clone();
    assert_eq!(held("first"), ["database"]);
    assert_eq!(held("second"), ["sqlite"]);
    assert_eq!(first.labels.default_for, ["sqlite", "database"]);
    // A SQLite connection cannot be the default for Postgres.
    assert!(secrets.create_credential(store.sqlite("third", &["postgres"], &[])).await.is_err());
}

#[tokio::test]
async fn a_workflow_can_read_the_holder_of_a_default_slot() {
    let store = store("slot").await;
    let secrets = store.core.secrets();
    secrets.create_credential(store.sqlite("first", &["image_png"], &[])).await.unwrap_err();
    let mut labelled = store.sqlite("pictures", &["image/png"], &[]);
    labelled.labels.mime_types = vec!["image/png".into()];
    secrets.create_credential(labelled).await.unwrap();

    let read = secrets.resolve(&["default_image_png_database".to_owned()]).await.unwrap();
    assert!(read.values["default_image_png_database"].ends_with("pictures.sqlite"));
    assert!(secrets.resolve(&["default_redis".to_owned()]).await.is_err());
}
