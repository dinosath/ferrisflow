//! The offline path: the same `Backend` the web app uses, backed by the embedded core.
#![cfg(feature = "local")]

use ferrisflow_client::{AiProviderDraft, Backend, ErrorKind, ListQuery, LocalBackend, WorkflowDraft};
use ferrisflow_core::{Core, OpenOptions};

async fn backend() -> (LocalBackend, std::path::PathBuf) {
    let path = std::env::temp_dir().join(format!(
        "ferrisflow-local-backend-{}-{}.db",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    ));
    let core = Core::open(OpenOptions::sqlite_file(&path)).await.expect("open core");
    (LocalBackend::new(core, tokio::runtime::Handle::current()), path)
}

#[tokio::test(flavor = "multi_thread")]
async fn workflows_round_trip_and_run_offline() {
    let (backend, path) = backend().await;
    // The bundled content-types plugin registers its own workflows on first open.
    let bundled = backend.list_workflows(&ListQuery::default()).await.unwrap().total;

    let created = backend.create_workflow(&WorkflowDraft::blank("Daily report")).await.unwrap();
    assert_eq!(created.name, "Daily report");

    let page = backend.list_workflows(&ListQuery::default()).await.unwrap();
    assert_eq!(page.total, bundled + 1);
    let found = backend
        .list_workflows(&ListQuery { search: Some("Daily report".into()), ..ListQuery::default() })
        .await
        .unwrap();
    assert_eq!(found.items.iter().map(|workflow| workflow.id).collect::<Vec<_>>(), vec![created.id]);

    let mut draft = WorkflowDraft::blank("Daily report");
    draft.description = Some("Sends the morning summary".into());
    let updated = backend.update_workflow(created.id, &draft).await.unwrap();
    assert_eq!(updated.description.as_deref(), Some("Sends the morning summary"));

    let validation = backend.validate_workflow(&updated.definition_json).await.unwrap();
    assert!(validation.valid, "{:?}", validation.first_message());

    let outcome = backend.run_workflow(created.id, None).await.unwrap();
    assert!(outcome.success, "{:?}", outcome.error);

    let executions = backend.executions().await.unwrap();
    assert_eq!(executions.len(), 1);
    assert_eq!(executions[0].workflow_id, Some(created.id));
    assert_eq!(executions[0].status, "succeeded");

    backend.delete_workflow(created.id).await.unwrap();
    let missing = backend.workflow(created.id).await.unwrap_err();
    assert_eq!(missing.kind(), ErrorKind::NotFound);
    let _ = std::fs::remove_file(path);
}

#[tokio::test(flavor = "multi_thread")]
async fn invalid_input_is_reported_not_stored() {
    let (backend, path) = backend().await;
    let bundled = backend.list_workflows(&ListQuery::default()).await.unwrap().total;
    let mut draft = WorkflowDraft::blank("Broken");
    draft.definition_json = "not json".into();
    let error = backend.create_workflow(&draft).await.unwrap_err();
    assert!(matches!(error.kind(), ErrorKind::Invalid), "{error}");
    assert_eq!(backend.list_workflows(&ListQuery::default()).await.unwrap().total, bundled);
    let _ = std::fs::remove_file(path);
}

#[tokio::test(flavor = "multi_thread")]
async fn ai_providers_keep_one_active_and_hide_keys() {
    let (backend, path) = backend().await;
    let draft = |name: &str, active| AiProviderDraft {
        name: name.into(),
        provider: "openai".into(),
        base_url: "https://api.openai.com/v1".into(),
        model: "gpt-4o-mini".into(),
        api_key: Some("sk-secret".into()),
        active,
    };
    let first = backend.create_ai_provider(&draft("First", true)).await.unwrap();
    let second = backend.create_ai_provider(&draft("Second", true)).await.unwrap();
    assert!(first.api_key_set && second.api_key_set);

    let providers = backend.ai_providers().await.unwrap();
    assert_eq!(providers.iter().filter(|provider| provider.active).count(), 1);
    assert!(providers.iter().any(|provider| provider.id == second.id && provider.active));

    backend.delete_ai_provider(first.id).await.unwrap();
    assert_eq!(backend.ai_providers().await.unwrap().len(), 1);
    let _ = std::fs::remove_file(path);
}
