//! The parts of the workflow history that need more than one connection or the tables themselves.

use ferrisflow_core::{
    Core, OpenOptions,
    models::{
        workflow::{self, WorkflowCreate, WorkflowUpdate},
        workflow_revision,
    },
    primitives::save_workflow,
    services::workflow_history::KEPT_REVISIONS,
};
use sea_orm::{ActiveModelTrait, ConnectionTrait, EntityTrait, IntoActiveModel, PaginatorTrait, Set};
use serde_json::{Value, json};

async fn open(url: &str) -> Core {
    Core::open(OpenOptions { database_url: url.to_owned(), seed_admin: false }).await.unwrap()
}

fn definition(message: &str, plugin: Option<&str>) -> Value {
    let mut definition = json!({
        "document": { "dsl": "1.0.0", "namespace": "tests", "name": "greet", "version": "1.0.0" },
        "do": [{ "start": { "set": { "message": message } } }],
    });
    if let Some(plugin) = plugin {
        definition["document"]["metadata"] = json!({ "ferrisflow": { "plugin": plugin } });
    }
    definition
}

fn create(message: &str) -> WorkflowCreate {
    WorkflowCreate {
        active: false,
        definition_json: definition(message, None).to_string(),
        description: None,
        name: "Greet".into(),
        version: 1,
    }
}

fn update(message: &str) -> WorkflowUpdate {
    let WorkflowCreate { active, definition_json, description, name, version } = create(message);
    WorkflowUpdate { active, definition_json, description, name, version }
}

#[tokio::test]
async fn workflows_saved_before_the_history_start_theirs_on_upgrade() {
    use ferrisflow_core::migration::{Migrator, MigratorTrait};
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.path().join("old.db").display());
    let core = open(&url).await;
    let id = core.workflows().create(create("hi")).await.unwrap().id;
    Migrator::down(&core.db, Some(1)).await.unwrap();
    drop(core);

    let core = open(&url).await;
    let revisions = core.workflows().revisions(id).await.unwrap();
    assert_eq!(revisions.len(), 1);
    assert_eq!(revisions[0].change, "existing");
    assert!(core.workflows().revision(id, 1).await.unwrap().definition_json.unwrap().contains("hi"));
}

#[tokio::test]
async fn only_the_newest_revisions_are_kept_and_numbers_go_on() {
    let core = open("sqlite::memory:").await;
    let id = core.workflows().create(create("0")).await.unwrap().id;
    for turn in 1..=KEPT_REVISIONS + 4 {
        core.workflows().update(id, update(&turn.to_string())).await.unwrap();
    }
    let revisions = core.workflows().revisions(id).await.unwrap();
    assert_eq!(revisions.len(), KEPT_REVISIONS as usize);
    assert_eq!(revisions[0].revision, KEPT_REVISIONS + 5);
    assert_eq!(revisions.last().unwrap().revision, 6);
}

#[tokio::test(flavor = "multi_thread")]
async fn saves_at_the_same_time_each_get_a_revision() {
    let dir = tempfile::tempdir().unwrap();
    let core = open(&format!("sqlite://{}?mode=rwc", dir.path().join("busy.db").display())).await;
    let id = core.workflows().create(create("start")).await.unwrap().id;
    let saves: Vec<_> = (0..8)
        .map(|turn| {
            let core = core.clone();
            tokio::spawn(async move { core.workflows().update(id, update(&format!("save {turn}"))).await })
        })
        .collect();
    for save in saves {
        save.await.unwrap().unwrap();
    }
    assert_eq!(core.workflows().revisions(id).await.unwrap().len(), 9);
}

#[tokio::test]
async fn a_change_made_past_the_service_is_not_lost_by_the_next_save() {
    let core = open("sqlite::memory:").await;
    let id = core.workflows().create(create("mine")).await.unwrap().id;
    let mut row = workflow::Entity::find_by_id(id).one(&core.db).await.unwrap().unwrap().into_active_model();
    row.definition_json = Set(definition("theirs", None).to_string());
    row.update(&core.db).await.unwrap();

    core.workflows().update(id, update("mine again")).await.unwrap();
    let second = core.workflows().revision(id, 2).await.unwrap();
    assert!(second.definition_json.unwrap().contains("theirs"));
    assert_eq!(core.workflows().revisions(id).await.unwrap().len(), 3);
}

#[tokio::test]
async fn what_plugins_save_is_in_the_history_and_a_restart_adds_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.path().join("plugins.db").display());
    let core = open(&url).await;
    let count = workflow_revision::Entity::find().count(&core.db).await.unwrap();
    assert!(count > 0, "the built-in plugin's workflows are recorded");
    drop(core);
    let core = open(&url).await;
    assert_eq!(workflow_revision::Entity::find().count(&core.db).await.unwrap(), count);

    let saved = save_workflow(&core.db, definition("one", Some("acme"))).await.unwrap();
    assert_eq!(save_workflow(&core.db, definition("two", Some("acme"))).await.unwrap(), saved);
    let id = saved["id"].as_i64().unwrap() as i32;
    let changes: Vec<_> =
        core.workflows().revisions(id).await.unwrap().into_iter().map(|entry| entry.change).collect();
    assert_eq!(changes, ["updated", "created"]);

    // Once the plugin has put its workflow back, a second copy would confuse it.
    core.workflows().delete(id).await.unwrap();
    save_workflow(&core.db, definition("two", Some("acme"))).await.unwrap();
    let error = core.workflows().recover(id).await.unwrap_err();
    assert!(error.to_string().contains("already put it back"), "{error}");
}

#[tokio::test]
async fn a_revision_that_is_no_longer_valid_changes_nothing() {
    let core = open("sqlite::memory:").await;
    let id = core.workflows().create(create("one")).await.unwrap().id;
    core.workflows().update(id, update("two")).await.unwrap();
    core.db
        .execute_unprepared(&format!(
            "UPDATE workflow_revisions SET definition_json = '{{}}' WHERE workflow_id = {id} AND revision = 1"
        ))
        .await
        .unwrap();
    core.workflows().restore_revision(id, 1).await.unwrap_err();
    assert!(core.workflows().get(id).await.unwrap().definition_json.contains("two"));
    assert_eq!(core.workflows().revisions(id).await.unwrap().len(), 2);
}
