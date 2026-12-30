//! The offline path: the same `Backend` the web app uses, backed by the embedded core.
#![cfg(feature = "local")]

use ferrisflow_client::{AiProviderDraft, Backend, ErrorKind, ListQuery, LocalBackend, NextRuns, PageAddress, UserDraft, WorkflowDraft};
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

    // Searching by id finds the same workflow, as the web list always has.
    let by_id = backend
        .list_workflows(&ListQuery { search: Some(created.id.to_string()), ..ListQuery::default() })
        .await
        .unwrap();
    assert!(by_id.items.iter().any(|workflow| workflow.id == created.id));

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

#[tokio::test(flavor = "multi_thread")]
async fn content_views_list_and_save_offline() {
    let (backend, path) = backend().await;
    // A fresh database has no content views, and listing them must still work offline.
    assert!(backend.content_views().await.unwrap().is_empty());

    let page = serde_json::json!({
        "id": "home", "source": "core.page", "type": "grid", "name": "Home",
        "options": { "showContent": false }
    });
    backend.create_content_view("core.page", &page).await.unwrap();
    let views = backend.content_views().await.unwrap();
    assert_eq!(views.len(), 1);
    assert_eq!(views[0].name, "Home");

    let renamed = serde_json::json!({ "id": "home", "source": "core.page", "type": "grid", "name": "Start",
        "options": { "showContent": false } });
    backend.update_content_view("core.page", "home", &renamed).await.unwrap();
    assert_eq!(backend.content_views().await.unwrap()[0].name, "Start");

    backend.delete_content_view("core.page", "home").await.unwrap();
    assert!(backend.content_views().await.unwrap().is_empty());
    let _ = std::fs::remove_file(path);
}

#[tokio::test(flavor = "multi_thread")]
async fn plugins_install_update_and_refuse_duplicates_offline() {
    let (backend, path) = backend().await;
    let package = serde_json::json!({ "plugin": { "id": "acme.notes", "name": "Notes", "version": "1.0.0" } });

    let installed = backend.install_plugin(&package).await.unwrap();
    assert_eq!(installed.uid, "acme.notes");
    assert!(installed.enabled);

    let duplicate = backend.install_plugin(&package).await.unwrap_err();
    assert_eq!(duplicate.kind(), ErrorKind::Failed, "{}", duplicate.message());

    let newer = serde_json::json!({ "plugin": { "id": "acme.notes", "name": "Notes", "version": "1.1.0" } });
    let updated = backend.update_plugin("acme.notes", &newer).await.unwrap();
    assert_eq!(updated.version, "1.1.0");

    let renamed = serde_json::json!({ "plugin": { "id": "acme.other", "name": "Notes" } });
    let refused = backend.update_plugin("acme.notes", &renamed).await.unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::Invalid, "{}", refused.message());
    let _ = std::fs::remove_file(path);
}

#[tokio::test(flavor = "multi_thread")]
async fn plugin_tables_read_rest_workflows_and_views_save_their_config_offline() {
    let (backend, path) = backend().await;

    // The bundled content-types plugin serves its registry through a workflow-exposed REST route.
    // The workflow uses the database node, which fails if the runtime outlives its database handle.
    let rows = backend.api_get("/api/content-type-registry").await.unwrap();
    assert_eq!(rows["success"], true, "{rows}");
    assert!(rows["output"].is_array(), "{rows}");
    let unknown = backend.api_get("/api/nothing-is-exposed-here").await.unwrap_err();
    assert_eq!(unknown.kind(), ErrorKind::NotFound, "{}", unknown.message());

    let patch = serde_json::json!({ "listView": { "settings": { "entriesPerPage": 50 } } });
    let saved = backend.update_plugin_view_config("ferrisflow.content-types", "content-types-table", &patch).await.unwrap();
    assert_eq!(saved["config"]["listView"]["settings"]["entriesPerPage"], 50);
    // The rest of the view's config stays as it was.
    assert!(saved["config"]["columns"].is_array());
    let stored = backend.plugin("ferrisflow.content-types").await.unwrap();
    assert_eq!(stored.manifest["views"][0]["config"]["listView"]["settings"]["entriesPerPage"], 50);

    let missing = backend.update_plugin_view_config("ferrisflow.content-types", "no-such-view", &patch).await.unwrap_err();
    assert_eq!(missing.kind(), ErrorKind::NotFound, "{}", missing.message());
    let empty = backend
        .update_plugin_view_config("ferrisflow.content-types", "content-types-table", &serde_json::json!({}))
        .await
        .unwrap_err();
    assert_eq!(empty.kind(), ErrorKind::Invalid, "{}", empty.message());
    let _ = std::fs::remove_file(path);
}

#[tokio::test(flavor = "multi_thread")]
async fn content_types_created_through_their_workflow_show_in_the_registry() {
    let (backend, path) = backend().await;
    let all = backend.list_workflows(&ListQuery { page_size: 100, ..ListQuery::default() }).await.unwrap();
    let create = all.items.iter().find(|workflow| workflow.name.ends_with("content-types-create")).unwrap();

    // A type needs at least one field, and the workflow says so instead of storing it.
    let empty = serde_json::json!({ "uid": "article", "display_name": "Article", "schema": { "fields": [] } });
    let refused = backend.run_workflow(create.id, Some(empty)).await.unwrap();
    assert!(!refused.success, "{refused:?}");
    assert_eq!(backend.api_get("/api/content-type-registry").await.unwrap()["output"], serde_json::json!([]));

    let article = serde_json::json!({
        "uid": "article", "display_name": "Article",
        "schema": { "fields": [{ "name": "title", "label": "Title", "type": "text" }] },
    });
    let created = backend.run_workflow(create.id, Some(article)).await.unwrap();
    assert!(created.success, "{created:?}");
    let registry = backend.api_get("/api/content-type-registry").await.unwrap();
    assert_eq!(registry["output"][0]["uid"], "article");
    let _ = std::fs::remove_file(path);
}

fn user(username: &str, password: Option<&str>) -> UserDraft {
    UserDraft {
        username: username.into(),
        email: Some("ada@example.com".into()),
        display_name: "Ada".into(),
        password: password.map(str::to_owned),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn accounts_are_managed_offline_and_bad_input_comes_back_as_a_message() {
    let (backend, path) = backend().await;
    let created = backend.create_user(&user("ada", Some("a long enough password"))).await.unwrap();
    assert_eq!(created.username, "ada");
    assert!(backend.users().await.unwrap().iter().any(|account| account.id == created.id));

    let renamed = backend.update_user(created.id, &user("ada.l", None)).await.unwrap();
    assert_eq!(renamed.username, "ada.l");

    // The same username twice, and a password that is too short, both explain themselves.
    let taken = backend.create_user(&user("ada.l", None)).await.unwrap_err();
    assert!(taken.message().contains("already exists"), "{}", taken.message());
    let short = backend.create_user(&user("grace", Some("short"))).await.unwrap_err();
    assert!(short.message().contains("password"), "{}", short.message());

    backend.delete_user(created.id).await.unwrap();
    assert!(backend.users().await.unwrap().iter().all(|account| account.id != created.id));
    assert_eq!(backend.delete_user(created.id).await.unwrap_err().kind(), ErrorKind::NotFound);
    let _ = std::fs::remove_file(path);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_workflow_url_must_be_public_https_and_says_why_not() {
    let (backend, path) = backend().await;
    for (url, expected) in [
        ("http://example.com/flow.yaml", "HTTPS"),
        ("https://localhost/flow.yaml", "local hosts"),
        ("https://127.0.0.1/flow.yaml", "private or reserved"),
        ("https://user:secret@example.com/flow.yaml", "credentials"),
        ("not a url", "invalid"),
    ] {
        let error = backend.fetch_workflow_url(url).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Invalid, "{url}");
        assert!(error.message().contains(expected), "{url}: {}", error.message());
        assert!(error.message().contains("Workflow URL"), "{url}: {}", error.message());
    }
    let _ = std::fs::remove_file(path);
}


#[tokio::test(flavor = "multi_thread")]
async fn a_page_workflow_runs_offline_and_only_when_exposed_to_views() {
    let (backend, path) = backend().await;
    let definition = |name: &str, exposed: bool| {
        let metadata = if exposed { serde_json::json!({ "exposedTo": ["view"] }) } else { serde_json::json!({}) };
        serde_json::json!({
            "document": { "dsl": "1.0.0", "namespace": "acme", "name": name, "version": "1.0.0", "metadata": metadata },
            "do": [{ "start": { "set": { "message": "hi" } } }]
        })
        .to_string()
    };
    for (name, exposed) in [("greet", true), ("private", false)] {
        let draft = WorkflowDraft {
            name: name.to_owned(),
            description: None,
            active: true,
            version: 1,
            definition_json: definition(name, exposed),
        };
        backend.create_workflow(&draft).await.unwrap();
    }
    let action = |name: &str| {
        serde_json::json!({
            "workflow": { "namespace": "acme", "name": name, "version": "^1.0" },
            "input": { "from": "${ $event }" },
            "output": { "as": "${ . }" }
        })
    };

    // A view may only reference workflows exposed to views, so saving one that is not is refused.
    let hidden = serde_json::json!({
        "id": "home", "source": "core.page", "type": "grid", "name": "Home",
        "options": { "showContent": false },
        "workflows": { "component-list-1": action("private") },
        "components": [{ "id": "list-1", "component": "ferrisflow/list" }]
    });
    let refused = backend.create_content_view("core.page", &hidden).await.unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::Invalid, "{}", refused.message());

    let page = serde_json::json!({
        "id": "home", "source": "core.page", "type": "grid", "name": "Home",
        "options": { "showContent": false },
        "workflows": { "pageAction": action("greet") }
    });
    backend.create_content_view("core.page", &page).await.unwrap();

    let request = serde_json::json!({ "event": { "name": "Ada" } });
    let reply = backend
        .execute_content_view_workflow("core.page", "home", "pageAction", &request)
        .await
        .unwrap();
    assert_eq!(reply["success"], true, "{reply}");
    assert_eq!(reply["result"]["message"], "hi", "{reply}");

    let missing = backend
        .execute_content_view_workflow("core.page", "home", "onSubmit", &request)
        .await
        .unwrap_err();
    assert_eq!(missing.kind(), ErrorKind::NotFound, "{}", missing.message());
    let _ = std::fs::remove_file(path);
}

#[tokio::test(flavor = "multi_thread")]
async fn device_preferences_are_kept_and_other_settings_are_refused_offline() {
    let (backend, path) = backend().await;
    assert_eq!(backend.preference("ui.sidebar.width").await.unwrap(), None);
    backend.set_preference("ui.sidebar.width", "300").await.unwrap();
    backend.set_preference("ui.sidebar.width", "320").await.unwrap();
    assert_eq!(backend.preference("ui.sidebar.width").await.unwrap().as_deref(), Some("320"));
    let refused = backend.set_preference("auth.admin_password", "x").await.unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::Invalid, "{}", refused.message());
    let _ = std::fs::remove_file(path);
}

#[tokio::test(flavor = "multi_thread")]
async fn runs_can_be_acknowledged_and_unknown_ones_are_not_found() {
    let (backend, path) = backend().await;
    assert_eq!(backend.unacknowledged_failures().await.unwrap(), 0);
    let refused = backend.acknowledge_execution(9_999).await.unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::NotFound, "{}", refused.message());
    let _ = std::fs::remove_file(path);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_schedule_reports_its_next_runs() {
    let (backend, path) = backend().await;
    let mut draft = WorkflowDraft::blank("Hourly sync");
    let mut document: serde_json::Value = serde_json::from_str(&draft.definition_json).unwrap();
    document["schedule"] = serde_json::json!({ "every": { "minutes": 5 } });
    draft.definition_json = document.to_string();
    let scheduled = backend.create_workflow(&draft).await.unwrap();
    let next = backend.next_runs(scheduled.id, 3).await.unwrap();
    assert_eq!(next.trigger.as_deref(), Some("every"));
    assert_eq!(next.at.len(), 3, "{next:?}");

    let manual = backend.create_workflow(&WorkflowDraft::blank("Manual only")).await.unwrap();
    assert_eq!(backend.next_runs(manual.id, 3).await.unwrap(), NextRuns::default());
    let _ = std::fs::remove_file(path);
}

#[tokio::test(flavor = "multi_thread")]
async fn credentials_and_variables_round_trip_offline_without_returning_secrets() {
    use ferrisflow_client::{CredentialDraft, VariableDraft};
    let (backend, _) = backend().await;

    let kinds = backend.credential_kinds().await.unwrap();
    assert_eq!(
        kinds.iter().map(|kind| kind.id.as_str()).collect::<Vec<_>>(),
        ["api_key", "bearer", "basic", "oauth2", "smtp", "database", "redis", "kafka", "mongodb"]
    );
    assert!(kinds.iter().any(|kind| kind.fields.iter().any(|field| field.secret)));

    let draft = CredentialDraft {
        name: "mail".into(),
        kind: "smtp".into(),
        description: Some("Outgoing mail".into()),
        fields: [("host", "smtp.example.com"), ("password", "hunter2"), ("port", "465")]
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value.to_owned()))
            .collect(),
        scope: None,
        scope_target: None,
        labels: Default::default(),
    };
    let created = backend.create_credential(&draft).await.unwrap();
    assert_eq!(created.fields["host"], "smtp.example.com");
    assert_eq!(created.secrets_set, ["password"]);
    assert!(!format!("{:?}", backend.credentials().await.unwrap()).contains("hunter2"));

    // A bad port is a message, not a stored record.
    let bad = CredentialDraft { name: "mail2".into(), fields: [("host".into(), "h".into()), ("port".into(), "0".into())].into(), ..draft.clone() };
    let error = backend.create_credential(&bad).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Invalid, "{}", error.message());
    assert_eq!(backend.credentials().await.unwrap().len(), 1);

    let secret = backend
        .create_variable(&VariableDraft { name: "token".into(), value: Some("abc".into()), secret: true, description: None, labels: Default::default() })
        .await
        .unwrap();
    assert_eq!(secret.value, None);
    let plain = backend
        .create_variable(&VariableDraft { name: "region".into(), value: Some("eu".into()), secret: false, description: None, labels: Default::default() })
        .await
        .unwrap();
    assert_eq!(plain.value.as_deref(), Some("eu"));

    // A credential can be limited to a group of workflows, and the limit comes back.
    let limited = CredentialDraft {
        scope: Some("group".into()),
        scope_target: Some("sales".into()),
        fields: Default::default(),
        ..draft.clone()
    };
    let saved = backend.update_credential(created.id, &limited).await.unwrap();
    assert_eq!((saved.scope.as_str(), saved.scope_target.as_deref()), ("group", Some("sales")));
    assert_eq!(saved.secrets_set, ["password"], "limiting it keeps its secrets");
    let wrong = CredentialDraft { scope: Some("plugin".into()), scope_target: None, ..limited.clone() };
    assert!(backend.update_credential(created.id, &wrong).await.is_err(), "a plugin scope needs a plugin");
    let widened = CredentialDraft { scope: None, scope_target: None, fields: Default::default(), ..draft.clone() };
    assert_eq!(backend.update_credential(created.id, &widened).await.unwrap().scope, "workspace");

    // The key in use is reported, and replacing it keeps everything readable.
    let before = backend.encryption_status().await.unwrap();
    assert!(before.can_rotate && before.problem.is_none(), "{before:?}");
    let rotation = backend.rotate_encryption_key().await.unwrap();
    assert_ne!(Some(rotation.key_id.clone()), before.key_id);
    assert!(rotation.resealed >= 2, "{rotation:?}");
    assert_eq!(backend.encryption_status().await.unwrap().key_id.as_deref(), Some(rotation.key_id.as_str()));
    assert_eq!(backend.credentials().await.unwrap()[0].secrets_set, ["password"]);

    // Only OAuth 2 credentials have a token to renew.
    let error = backend.refresh_credential(created.id).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Invalid, "{}", error.message());

    backend.delete_credential(created.id).await.unwrap();
    backend.delete_variable(secret.id).await.unwrap();
    assert!(backend.credentials().await.unwrap().is_empty());
    assert_eq!(backend.variables().await.unwrap().len(), 1);
    assert_eq!(backend.delete_variable(secret.id).await.unwrap_err().kind(), ErrorKind::NotFound);
}

#[tokio::test(flavor = "multi_thread")]
async fn what_is_public_is_listed_until_it_is_made_private() {
    let (backend, path) = backend().await;
    assert!(backend.public_content().await.unwrap().is_empty(), "nothing is public by default");

    let package = serde_json::json!({
        "plugin": { "id": "acme.board", "name": "Board", "version": "1.0.0" },
        "pages": [{ "id": "board", "name": "Board", "view": "board" }],
        "views": [{ "id": "board", "name": "Board", "type": "datatable" }],
        "menuItems": [{ "label": "Board", "path": "/plugins/acme.board/pages/board" }],
    });
    assert!(!backend.install_plugin(&package).await.unwrap().is_public());
    assert!(backend.public_content().await.unwrap().is_empty());

    assert!(backend.set_plugin_public("acme.board", true).await.unwrap().is_public());
    assert_eq!(backend.public_content().await.unwrap().menu_items[0].label, "Board");
    assert!(!backend.set_plugin_public("acme.board", false).await.unwrap().is_public());
    assert!(backend.public_content().await.unwrap().is_empty());
    assert!(backend.set_plugin_public("ferrisflow.content-types", true).await.is_err());
    let _ = std::fs::remove_file(path);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_workflow_keeps_its_history_and_goes_back_to_an_earlier_revision() {
    let (backend, path) = backend().await;
    let first = WorkflowDraft::blank("Daily report");
    let id = backend.create_workflow(&first).await.unwrap().id;
    let mut second = WorkflowDraft::blank("Morning digest");
    second.active = true;
    backend.update_workflow(id, &second).await.unwrap();
    // Saving the same thing again is not a change.
    backend.update_workflow(id, &second).await.unwrap();

    let revisions = backend.workflow_revisions(id).await.unwrap();
    assert_eq!(revisions.iter().map(|entry| entry.revision).collect::<Vec<_>>(), [2, 1]);
    assert_eq!(revisions[0].changed, ["name", "active", "definition"]);
    assert!(revisions[1].changed.is_empty());
    assert!(revisions[0].definition_json.is_none(), "lists leave the definitions out");
    let original = backend.workflow_revision(id, 1).await.unwrap();
    assert!(original.definition_json.unwrap().contains("daily-report"));

    let restored = backend.restore_workflow_revision(id, 1).await.unwrap();
    assert_eq!(restored.name, "Daily report");
    assert!(restored.definition_json.contains("daily-report"));
    assert!(restored.active, "a restore does not switch a workflow on or off");
    let newest = backend.workflow_revisions(id).await.unwrap().remove(0);
    assert_eq!((newest.revision, newest.change.as_str(), newest.restored_from), (3, "restored", Some(1)));

    // The restore can be undone the same way.
    assert_eq!(backend.restore_workflow_revision(id, 2).await.unwrap().name, "Morning digest");

    let missing = backend.restore_workflow_revision(id, 99).await.unwrap_err();
    assert_eq!(missing.kind(), ErrorKind::NotFound);
    assert_eq!(backend.workflow_revisions(999_999).await.unwrap_err().kind(), ErrorKind::NotFound);
    let _ = std::fs::remove_file(path);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_workflow_comes_back_with_its_id_and_runs_but_switched_off() {
    let (backend, path) = backend().await;
    let mut draft = WorkflowDraft::blank("Daily report");
    draft.active = true;
    let created = backend.create_workflow(&draft).await.unwrap();
    let id = created.id;
    backend.run_workflow(id, None).await.unwrap();
    assert!(backend.recover_workflow(id).await.is_err(), "it is not deleted");
    assert!(backend.purge_workflow(id).await.is_err(), "only a deleted workflow can be erased");

    backend.delete_workflow(id).await.unwrap();
    assert!(backend.restore_workflow_revision(id, 1).await.is_err());
    // A workflow made in the meantime must not take the id.
    let other = backend.create_workflow(&WorkflowDraft::blank("Other")).await.unwrap();
    assert_ne!(other.id, id);
    let deleted = backend.deleted_workflows().await.unwrap();
    assert_eq!(deleted.iter().map(|workflow| workflow.id).collect::<Vec<_>>(), [id]);

    let recovered = backend.recover_workflow(id).await.unwrap();
    assert_eq!((recovered.id, recovered.name.as_str(), recovered.active), (id, "Daily report", false));
    assert_eq!(recovered.definition_json, created.definition_json);
    assert_eq!(recovered.created_at, created.created_at);
    assert_eq!(backend.executions().await.unwrap()[0].workflow_id, Some(id));
    assert!(backend.deleted_workflows().await.unwrap().is_empty());

    backend.delete_workflow(id).await.unwrap();
    backend.purge_workflow(id).await.unwrap();
    assert!(backend.deleted_workflows().await.unwrap().is_empty());
    assert_eq!(backend.recover_workflow(id).await.unwrap_err().kind(), ErrorKind::NotFound);
    let _ = std::fs::remove_file(path);
}

fn article_type() -> serde_json::Value {
    serde_json::json!({
        "uid": "article", "display_name": "Article",
        "schema": { "fields": [
            { "name": "title", "label": "Title", "type": "text", "required": true },
            { "name": "pages", "label": "Pages", "type": "integer" },
            { "name": "live", "label": "Live", "type": "boolean" },
        ] },
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn content_types_and_entries_move_between_installations() {
    use ferrisflow_client::content_transfer;
    let (from, from_path) = backend().await;
    assert!(content_transfer::export(&from, true).await.unwrap_err().contains("no content types"));
    from.api_call("POST", "/api/content-type-registry", Some(&article_type())).await.unwrap();
    // More rows than browsing a table shows.
    let rows: Vec<_> = (1..=1200)
        .map(|id| serde_json::json!({ "id": id, "title": format!("Article {id}"), "pages": id, "live": id % 2 == 0 }))
        .collect();
    assert_eq!(from.import_table_records("article", &rows, false).await.unwrap().added, 1200);
    let text = content_transfer::export(&from, true).await.unwrap();

    let (to, to_path) = backend().await;
    let file = content_transfer::parse(&text).unwrap();
    let done = content_transfer::import(&to, &file, false).await.unwrap();
    assert_eq!((done.types_added, done.types_kept, done.entries.added), (1, 0, 1200), "{done:?}");
    assert_eq!(content_transfer::export(&to, true).await.unwrap(), text);
    // The type works like one made by hand: its own route adds an entry, with the next ID.
    let route = "/api/collections/article";
    let added = to.api_call("POST", route, Some(&serde_json::json!({ "title": "By hand" }))).await.unwrap();
    assert_eq!(added["success"], true, "{added}");
    assert_eq!(to.all_table_records("article").await.unwrap().rows.last().unwrap()["id"], 1201);

    let again = content_transfer::import(&to, &file, false).await.unwrap();
    assert_eq!((again.types_kept, again.entries.skipped, again.entries.added), (1, 1200, 0));
    assert_eq!(again.summary(), "Kept 1 content type already here. Skipped 1200 rows already here.");

    // Without the entries, only the types are in the file.
    let types = content_transfer::export(&from, false).await.unwrap();
    assert!(types.contains("article") && !types.contains("Article 7"));
    let _ = std::fs::remove_file(from_path);
    let _ = std::fs::remove_file(to_path);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_import_stops_at_a_type_with_other_fields_and_at_a_bad_entry() {
    use ferrisflow_client::content_transfer;
    let (backend, path) = backend().await;
    backend.api_call("POST", "/api/content-type-registry", Some(&article_type())).await.unwrap();
    let mut other = article_type();
    other["schema"]["fields"][1]["type"] = "text".into();
    let second = serde_json::json!({ "uid": "note", "display_name": "Note",
        "schema": { "fields": [{ "name": "text", "label": "Text", "type": "text" }] } });
    let file = serde_json::json!({ "contentTypes": [second, other] }).to_string();
    let error = content_transfer::import(&backend, &content_transfer::parse(&file).unwrap(), false).await.unwrap_err();
    assert!(error.contains("different fields"), "{error}");
    let registry = backend.api_get("/api/content-type-registry").await.unwrap();
    assert_eq!(registry["output"].as_array().unwrap().len(), 1, "nothing may be created: {registry}");

    let file = serde_json::json!({
        "contentTypes": [second], "entries": { "note": [{ "text": "ok" }, { "colour": "red" }] },
    });
    let file = content_transfer::parse(&file.to_string()).unwrap();
    let error = content_transfer::import(&backend, &file, false).await.unwrap_err();
    assert!(error.contains("no column “colour”") && error.contains("Added 1 content type."), "{error}");
    assert!(backend.all_table_records("note").await.unwrap().rows.is_empty());
    let _ = std::fs::remove_file(path);
}

#[tokio::test(flavor = "multi_thread")]
async fn records_are_deleted_one_by_one_but_not_the_apps_own() {
    let (backend, path) = backend().await;
    backend.api_call("POST", "/api/content-type-registry", Some(&article_type())).await.unwrap();
    let rows = [serde_json::json!({ "title": "One" }), serde_json::json!({ "title": "Two" })];
    backend.import_table_records("article", &rows, false).await.unwrap();
    assert_eq!(backend.table_records("article").await.unwrap().key.as_deref(), Some("id"));
    backend.delete_table_record("article", "1").await.unwrap();
    let left = backend.table_records("article").await.unwrap().rows;
    assert_eq!((left.len(), &left[0]["title"]), (1, &serde_json::json!("Two")));
    assert_eq!(backend.delete_table_record("article", "1").await.unwrap_err().kind(), ErrorKind::NotFound);

    let workflow = backend.create_workflow(&WorkflowDraft::blank("Keep me")).await.unwrap();
    for table in ["workflows", "executions", "plugins", "content_types", "content_views", "users", "app_settings", "credentials"] {
        assert_eq!(backend.table_records(table).await.unwrap().key, None, "{table}");
        assert!(backend.delete_table_record(table, &workflow.id.to_string()).await.is_err(), "{table}");
    }
    assert!(backend.workflow(workflow.id).await.is_ok());
    let _ = std::fs::remove_file(path);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_csv_export_of_a_table_imports_back() {
    use ferrisflow_client::table_file::{self, Format};
    let (backend, path) = backend().await;
    backend.api_call("POST", "/api/content-type-registry", Some(&article_type())).await.unwrap();
    let rows = table_file::parse("title,pages,live\n\"One, two\",12,true\nThree,,false\n").unwrap();
    backend.import_table_records("article", &rows, false).await.unwrap();
    let before = backend.all_table_records("article").await.unwrap();
    assert_eq!(before.rows[0], serde_json::json!({ "id": 1, "title": "One, two", "pages": 12, "live": true }));

    let rows = table_file::parse(&table_file::write(&before, Format::Csv)).unwrap();
    assert_eq!(backend.import_table_records("article", &rows, true).await.unwrap().replaced, 2);
    assert_eq!(backend.all_table_records("article").await.unwrap(), before);

    let refused = backend.import_table_records("users", &rows, true).await.unwrap_err();
    assert!(refused.message().contains("manages"), "{}", refused.message());
    let missing = backend.import_table_records("no_such_table", &rows, true).await.unwrap_err();
    assert_eq!(missing.kind(), ErrorKind::NotFound);
    let _ = std::fs::remove_file(path);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_typed_page_finds_workflows_and_loads_its_data_offline() {
    use ferrisflow_client::WorkflowSummary;
    let (backend, path) = backend().await;
    let mut draft = WorkflowDraft::blank("People");
    draft.active = true;
    draft.definition_json = serde_json::json!({
        "document": { "dsl": "1.0.0", "namespace": "tests", "name": "people", "version": "1.0.0",
            "metadata": { "exposedTo": ["view"] } },
        "do": [{ "answer": { "set": { "region": "${ .region }" } } }],
    })
    .to_string();
    backend.create_workflow(&draft).await.unwrap();

    let all = backend.workflow_summaries().await.unwrap();
    let people = all.iter().find(|workflow| workflow.name == "people").expect("the new workflow");
    assert!(people.loads, "it may load data for a page");
    assert_eq!(WorkflowSummary::newest(&all, &people.reference()).map(|found| found.id), Some(people.id));

    let page = serde_json::json!({
        "schemaVersion": 2, "id": "home", "name": "Home", "source": "core.page", "type": "grid",
        "options": { "showContent": false }, "params": [{ "name": "region" }],
        "data": [{ "id": "people", "type": "workflow", "workflow": { "namespace": "tests", "name": "people" },
            "input": { "region": "{{ params.region }}" } }],
        "root": { "id": "root", "component": "v_flex" },
    });
    backend.create_content_view("core.page", &page).await.unwrap();
    let views = backend.content_views().await.unwrap();
    let id = views.iter().find(|view| view.id == "home").and_then(|view| view.record_id).expect("the new page");
    let context = serde_json::json!({ "params": { "region": "north" } });
    let data = backend.page_data(&PageAddress::Stored(id), "people", &context).await.unwrap();
    assert_eq!(data["region"], "north", "{data}");
    let missing = backend.page_data(&PageAddress::Stored(id), "nothing", &context).await.unwrap_err();
    assert_eq!(missing.kind(), ErrorKind::NotFound, "{}", missing.message());
    let _ = std::fs::remove_file(path);
}

/// The example plugin is what `plugins/README.md` points to, so it has to install and work.
#[tokio::test(flavor = "multi_thread")]
async fn the_reading_log_example_counts_and_finishes_books_offline() {
    let (backend, _) = backend().await;
    let package = include_str!("../../../examples/plugins/reading-log.json");
    let plugin = backend.install_plugin(&serde_json::from_str(package).unwrap()).await.unwrap();
    assert!(plugin.enabled);
    let page = |name: &str| PageAddress::Plugin { uid: plugin.uid.clone(), page: name.into() };
    let context = serde_json::json!({ "params": {}, "state": {} });
    let summary = backend.page_data(&page("dashboard"), "summary", &context).await.unwrap();
    assert_eq!((&summary["total"], &summary["pages"]), (&0.into(), &0.into()));

    assert_eq!(summary["statuses"], serde_json::json!([]), "nothing to chart yet");

    let workflows = backend.workflow_summaries().await.unwrap();
    let id = |name: &str| workflows.iter().find(|w| w.namespace == "example_reading_log" && w.name == name).unwrap().id;
    let added = backend.run_workflow(id("samples"), None).await.unwrap();
    assert!(added.success, "{:?}", added.error);
    let summary = backend.page_data(&page("dashboard"), "summary", &context).await.unwrap();
    assert_eq!((&summary["total"], &summary["finished"]), (&9.into(), &7.into()), "{summary}");
    assert_eq!(summary["ratings"][4], serde_json::json!({ "rating": "5", "books": 5 }));

    let books = backend.page_data(&page("dashboard"), "books", &context).await.unwrap();
    let reading = books.as_array().unwrap().iter().find(|book| book["status"] == "Reading").unwrap();
    // A page's parameter is text, and so is a value from a form.
    let input = serde_json::json!({ "id": reading["id"].to_string(), "rating": 4 });
    let finished = backend.run_workflow(id("finish"), Some(input)).await.unwrap();
    assert!(finished.success, "{:?}", finished.error);
    let context = serde_json::json!({ "params": { "id": reading["id"].to_string() }, "state": {} });
    let book = backend.page_data(&page("book"), "book", &context).await.unwrap();
    assert_eq!((&book["status"], &book["rating"]), (&"Finished".into(), &4.into()));
    assert_eq!(book["finished_on"].as_str().unwrap().len(), 10);
    assert_eq!(book["title"], "Ulysses", "the other fields are left alone");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_reading_log_example_keeps_its_books_in_a_table_of_its_own() {
    let (backend, path) = backend().await;
    let package: serde_json::Value =
        serde_json::from_str(include_str!("../../../examples/plugins/reading-log.json")).unwrap();
    assert!(package.get("dependencies").is_none() && package.get("resources").is_none());
    let plugin = backend.install_plugin(&package).await.unwrap();
    let page = PageAddress::Plugin { uid: plugin.uid, page: "dashboard".into() };
    let context = serde_json::json!({ "params": {}, "state": {} });
    let workflows = backend.workflow_summaries().await.unwrap();
    let run = async |name: &str, input: serde_json::Value| {
        let id = workflows.iter().find(|w| w.namespace == "example_reading_log" && w.name == name).unwrap().id;
        backend.run_workflow(id, Some(input)).await.unwrap()
    };
    let books = async || backend.page_data(&page, "books", &context).await.unwrap();

    // What the form leaves out stays unknown.
    let added = run("add", serde_json::json!({ "title": "Solaris", "author": "Stanisław Lem", "status": "Reading" })).await;
    assert!(added.success, "{:?}", added.error);
    let stored = books().await;
    let id = stored[0]["id"].to_string();
    assert!(stored[0]["pages"].is_null() && stored[0]["finished_on"].is_null(), "{stored}");

    let filled = run("update", serde_json::json!({ "id": id, "pages": 204, "rating": 5, "finished_on": "2026-12-01" })).await;
    assert!(filled.success, "{:?}", filled.error);
    let cleared = run("update", serde_json::json!({ "id": id, "pages": null, "finished_on": null })).await;
    assert!(cleared.success, "{:?}", cleared.error);
    let stored = books().await;
    assert!(stored[0]["pages"].is_null() && stored[0]["finished_on"].is_null(), "null clears a value: {stored}");
    assert_eq!((&stored[0]["rating"], &stored[0]["title"]), (&5.into(), &"Solaris".into()), "the rest is left alone");
    assert!(!run("update", serde_json::json!({ "id": id, "rating": 9 })).await.success, "ratings end at 5");

    // Plugins are set up again at every start, which keeps the table and its books.
    drop(backend);
    let core = Core::open(OpenOptions::sqlite_file(&path)).await.expect("open core again");
    let backend = LocalBackend::new(core, tokio::runtime::Handle::current());
    let kept = backend.page_data(&page, "books", &context).await.unwrap();
    assert_eq!(kept, stored);
    let deleted = backend.workflow_summaries().await.unwrap().into_iter()
        .find(|w| w.namespace == "example_reading_log" && w.name == "delete").unwrap();
    assert!(backend.run_workflow(deleted.id, Some(serde_json::json!({ "id": id }))).await.unwrap().success);
    assert_eq!(backend.page_data(&page, "books", &context).await.unwrap(), serde_json::json!([]));
}

#[tokio::test(flavor = "multi_thread")]
async fn workflows_are_listed_by_the_plugin_that_brought_them() {
    let (backend, path) = backend().await;
    let mine = backend.create_workflow(&WorkflowDraft::blank("Mine")).await.unwrap();
    let from = async |source: Option<&str>| {
        let query = ListQuery { page_size: 100, source: source.map(str::to_owned), ..ListQuery::default() };
        backend.list_workflows(&query).await.unwrap()
    };
    let own = from(Some("")).await;
    assert_eq!((own.total, own.items.iter().map(|workflow| workflow.id).collect::<Vec<_>>()), (1, vec![mine.id]));
    let plugin = from(Some("ferrisflow.content-types")).await;
    assert!(plugin.total > 0 && plugin.items.iter().all(|workflow| workflow.id != mine.id));
    assert_eq!(from(None).await.total, own.total + plugin.total);
    assert_eq!(from(Some("not.installed")).await.total, 0);
    let _ = std::fs::remove_file(path);
}
