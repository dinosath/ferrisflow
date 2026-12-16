//! The offline path: the same `Backend` the web app uses, backed by the embedded core.
#![cfg(feature = "local")]

use ferrisflow_client::{AiProviderDraft, Backend, ErrorKind, ListQuery, LocalBackend, WorkflowDraft};
use ferrisflow_core::{Core, OpenOptions};

async fn backend() -> (LocalBackend, std::path::PathBuf) {
    // A counter, not a timestamp: parallel tests must never share a database file.
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let path = std::env::temp_dir().join(format!(
        "ferrisflow-local-backend-{}-{}.db",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let _ = std::fs::remove_file(&path);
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

/// A one-shot OpenAI-style server: answers any request with a fixed assistant message.
async fn mock_provider(content: &str) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    let body = serde_json::json!({ "choices": [{ "message": { "content": content } }] }).to_string();
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buffer = vec![0u8; 16 * 1024];
        let _ = socket.read(&mut buffer).await;
        let response = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
        socket.write_all(response.as_bytes()).await.unwrap();
    });
    url
}

#[tokio::test(flavor = "multi_thread")]
async fn assistant_proposes_a_definition_offline() {
    let (backend, path) = backend().await;
    let answer = r#"{"reply":"Renamed it.","definition_json":"{\"document\":{\"dsl\":\"1.0.0\",\"namespace\":\"default\",\"name\":\"renamed\",\"version\":\"0.1.0\"},\"do\":[{\"start\":{\"set\":{\"x\":1}}}]}"}"#;
    let base_url = mock_provider(answer).await;
    backend
        .create_ai_provider(&AiProviderDraft {
            name: "Local mock".into(),
            provider: "ollama".into(),
            base_url,
            model: "test".into(),
            api_key: None,
            active: true,
        })
        .await
        .expect("provider");

    let reply = backend.workflow_chat("rename it", "{}", &[]).await.expect("chat");
    assert_eq!(reply.reply, "Renamed it.");
    assert!(reply.definition_json.expect("a proposed definition").contains("renamed"));
    let _ = std::fs::remove_file(path);
}

#[tokio::test(flavor = "multi_thread")]
async fn assistant_without_a_provider_says_what_to_do() {
    let (backend, path) = backend().await;
    let error = backend.workflow_chat("hello", "{}", &[]).await.unwrap_err();
    assert!(!error.message().is_empty());
    let _ = std::fs::remove_file(path);
}

#[tokio::test(flavor = "multi_thread")]
async fn database_tables_and_records_are_browsable_offline() {
    let (backend, path) = backend().await;
    backend.create_workflow(&WorkflowDraft::blank("Browse me")).await.unwrap();

    let tables = backend.database_tables().await.unwrap();
    assert_eq!(tables.backend, "sqlite");
    assert!(tables.tables.iter().any(|table| table == "workflows"));

    let records = backend.table_records("workflows").await.unwrap();
    assert!(records.columns.iter().any(|column| column == "name"));
    assert!(records.rows.iter().any(|row| row["name"] == "Browse me"));

    let missing = backend.table_records("no_such_table").await.unwrap_err();
    assert_eq!(missing.kind(), ErrorKind::NotFound);
    let _ = std::fs::remove_file(path);
}

#[tokio::test(flavor = "multi_thread")]
async fn built_in_plugins_stay_enabled_and_installed() {
    let (backend, path) = backend().await;
    let plugins = backend.plugins().await.unwrap();
    let builtin = plugins.iter().find(|plugin| plugin.is_builtin()).expect("a bundled plugin");
    assert!(builtin.enabled);

    let refused = backend.set_plugin_enabled(&builtin.uid, false).await.unwrap_err();
    assert!(refused.message().contains("Built-in"), "{}", refused.message());
    assert!(backend.delete_plugin(&builtin.uid).await.is_err());
    assert_eq!(backend.delete_plugin("missing").await.unwrap_err().kind(), ErrorKind::NotFound);

    // Menu entries only come from enabled plugins.
    let items = backend.plugin_menu_items().await.unwrap();
    assert!(items.iter().all(|item| plugins.iter().any(|plugin| plugin.uid == item.plugin_uid && plugin.enabled)));
    let _ = std::fs::remove_file(path);
}
