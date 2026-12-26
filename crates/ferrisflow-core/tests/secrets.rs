//! Credentials and variables are stored sealed, and workflows read them as `$secrets` without
//! the values reaching the stored run.

use ferrisflow_core::{
    Core, CoreError, OpenOptions,
    models::{ai_provider, credential, variable},
    services::{
        ai::ProviderInput,
        secrets::{CredentialInput, VariableInput},
        workflows::ExecuteRequest,
    },
};
use sea_orm::{ActiveModelTrait, EntityTrait, IntoActiveModel, Set};
use serde_json::json;
use std::{collections::BTreeMap, path::PathBuf};

fn path(label: &str) -> PathBuf {
    // A counter, not a timestamp: parallel tests must never share a database file.
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "ferrisflow-core-secrets-{label}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("store.db")
}

async fn open_at(path: &PathBuf) -> Core {
    Core::open(OpenOptions::sqlite_file(path)).await.expect("open core")
}

async fn open() -> Core {
    open_at(&path("t")).await
}

fn fields(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs.iter().map(|(name, value)| ((*name).to_owned(), (*value).to_owned())).collect()
}

fn credential_input(name: &str, kind: &str, pairs: &[(&str, &str)]) -> CredentialInput {
    CredentialInput { name: name.into(), kind: kind.into(), description: None, fields: fields(pairs), scope: None, scope_target: None, labels: Default::default() }
}

fn scoped(name: &str, scope: &str, target: &str) -> CredentialInput {
    CredentialInput {
        scope: Some(scope.into()),
        scope_target: Some(target.into()),
        ..credential_input(name, "bearer", &[("token", &format!("{name}-secret"))])
    }
}

fn named(namespace: &str, name: &str, secret_names: &[&str]) -> ExecuteRequest {
    let mut request = echo(secret_names, "${ $secrets.%s }");
    let mut definition: serde_json::Value = serde_json::from_str(&request.definition_json).unwrap();
    definition["document"]["namespace"] = json!(namespace);
    definition["document"]["name"] = json!(name);
    definition["do"] = json!([{ "reveal": { "set": { "value": "${ 1 }" } } }]);
    request.definition_json = definition.to_string();
    request
}

fn variable_input(name: &str, value: &str, secret: bool) -> VariableInput {
    VariableInput { name: name.into(), value: Some(value.into()), secret, description: None, labels: Default::default() }
}

fn echo(secret_names: &[&str], expression: &str) -> ExecuteRequest {
    let definition = json!({
        "document": { "dsl": "1.0.3", "namespace": "test", "name": "echo", "version": "1.0.0" },
        "use": { "secrets": secret_names },
        "do": [{ "reveal": { "set": { "value": expression } } }]
    });
    ExecuteRequest {
        definition_json: definition.to_string(),
        input: None,
        workflow_id: None,
        workflow_name: None,
    }
}

#[tokio::test]
async fn a_secret_credential_field_is_sealed_in_the_database_and_hidden_from_clients() {
    let core = open().await;
    let created = core
        .secrets()
        .create_credential(credential_input("github", "bearer", &[("token", "ghp_supersecret")]))
        .await
        .unwrap();
    assert_eq!(created.secrets_set, ["token"]);
    assert!(created.fields.is_empty(), "the token must not come back: {:?}", created.fields);
    assert!(!json!(core.secrets().credentials().await.unwrap()).to_string().contains("ghp_supersecret"));

    let stored = credential::Entity::find().one(&core.db).await.unwrap().unwrap();
    assert!(stored.secret.starts_with("ffenc:v1:"), "{}", stored.secret);
    assert!(!stored.secret.contains("ghp_supersecret"));
    assert!(!stored.public_json.contains("ghp_supersecret"));
}

#[tokio::test]
async fn editing_a_credential_keeps_a_secret_left_empty_and_replaces_one_typed() {
    let core = open().await;
    let secrets = core.secrets();
    let basic = secrets
        .create_credential(credential_input("registry", "basic", &[("username", "me"), ("password", "first")]))
        .await
        .unwrap();
    let kept = secrets
        .update_credential(basic.id, credential_input("registry", "basic", &[("username", "me2")]))
        .await
        .unwrap();
    assert_eq!(kept.fields["username"], "me2");
    assert_eq!(kept.secrets_set, ["password"]);
    let value = secrets.resolve(&["registry".into()]).await.unwrap().values;
    assert_eq!(value["registry"], "first");

    secrets
        .update_credential(basic.id, credential_input("registry", "basic", &[("password", "second")]))
        .await
        .unwrap();
    assert_eq!(secrets.resolve(&["registry".into()]).await.unwrap().values["registry"], "second");

    let error = secrets
        .update_credential(basic.id, credential_input("registry", "bearer", &[("token", "x")]))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("keeps its kind"), "{error}");
}

#[tokio::test]
async fn credential_input_is_checked_and_names_are_shared_with_variables() {
    let core = open().await;
    let secrets = core.secrets();
    let error = secrets.create_credential(credential_input("bad name", "bearer", &[("token", "t")])).await.unwrap_err();
    assert!(matches!(error, CoreError::Invalid(_)), "{error}");
    let error = secrets.create_credential(credential_input("mail", "smtp", &[("host", "h"), ("port", "0")])).await.unwrap_err();
    assert!(error.to_string().contains("Port"), "{error}");
    let error = secrets.create_credential(credential_input("odd", "carrier_pigeon", &[])).await.unwrap_err();
    assert!(error.to_string().contains("not a kind"), "{error}");

    secrets.create_variable(variable_input("region", "eu", false)).await.unwrap();
    let error = secrets.create_credential(credential_input("region", "bearer", &[("token", "t")])).await.unwrap_err();
    assert!(matches!(error, CoreError::Conflict(_)), "{error}");
    secrets.create_credential(credential_input("api", "bearer", &[("token", "t")])).await.unwrap();
    let error = secrets.create_variable(variable_input("api", "x", false)).await.unwrap_err();
    assert!(matches!(error, CoreError::Conflict(_)), "{error}");
}

#[tokio::test]
async fn a_secret_variable_is_sealed_and_never_returned_while_a_plain_one_is_shown() {
    let core = open().await;
    let secrets = core.secrets();
    let secret = secrets.create_variable(variable_input("api_pass", "hunter2", true)).await.unwrap();
    let plain = secrets.create_variable(variable_input("region", "eu-west", false)).await.unwrap();
    assert_eq!(secret.value, None);
    assert_eq!(plain.value.as_deref(), Some("eu-west"));

    let rows = variable::Entity::find().all(&core.db).await.unwrap();
    let stored = |name: &str| rows.iter().find(|row| row.name == name).unwrap().value.clone();
    assert!(stored("api_pass").starts_with("ffenc:v1:") && !stored("api_pass").contains("hunter2"));
    assert_eq!(stored("region"), "eu-west");

    // Saving without a value keeps the secret; showing it needs a value typed in.
    let kept = secrets
        .update_variable(secret.id, VariableInput { value: None, ..variable_input("api_pass", "", true) })
        .await
        .unwrap();
    assert!(kept.secret);
    assert_eq!(secrets.resolve(&["api_pass".into()]).await.unwrap().values["api_pass"], "hunter2");
    let error = secrets
        .update_variable(secret.id, VariableInput { value: None, ..variable_input("api_pass", "", false) })
        .await
        .unwrap_err();
    assert!(error.to_string().contains("Enter the value"), "{error}");
    let shown = secrets.update_variable(secret.id, variable_input("api_pass", "now visible", false)).await.unwrap();
    assert_eq!(shown.value.as_deref(), Some("now visible"));

    let error = secrets.create_variable(variable_input("empty_secret", "", true)).await.unwrap_err();
    assert!(error.to_string().contains("Enter the secret value"), "{error}");
}

#[tokio::test]
async fn typed_credentials_resolve_to_their_main_field_and_to_every_other_field() {
    let core = open().await;
    let secrets = core.secrets();
    secrets
        .create_credential(credential_input(
            "pg",
            "database",
            &[("engine", "postgres"), ("host", "db"), ("database", "app"), ("username", "me"), ("password", "p@ss")],
        ))
        .await
        .unwrap();
    secrets.create_credential(credential_input("web", "basic", &[("username", "u"), ("password", "pw")])).await.unwrap();
    secrets.create_credential(credential_input("key", "api_key", &[("key", "abc")])).await.unwrap();

    let names = ["pg", "pg_host", "web_authorization", "key", "key_name"].map(String::from).to_vec();
    let resolved = secrets.resolve(&names).await.unwrap();
    let found = &resolved.values;
    assert_eq!(found["pg"], "postgres://me:p%40ss@db:5432/app");
    assert_eq!(found["pg_host"], "db");
    assert_eq!(found["web_authorization"], "Basic dTpwdw==");
    assert_eq!(found["key"], "abc");
    assert_eq!(found["key_name"], "X-API-Key");
    // A password-bearing URL and a header are hidden from run records; a host name is not.
    assert!(resolved.sensitive.contains(&found["pg"]) && resolved.sensitive.contains(&found["web_authorization"]));
    assert!(resolved.sensitive.contains(&found["key"]));
    assert!(!resolved.sensitive.contains(&found["pg_host"]));
    assert!(!resolved.sensitive.contains(&found["key_name"]));
}

#[tokio::test]
async fn a_secret_nothing_defines_is_named_instead_of_becoming_null() {
    let core = open().await;
    let error = core.secrets().resolve(&["ghost".into(), "phantom".into()]).await.unwrap_err();
    let text = error.to_string();
    assert!(text.contains("`ghost`") && text.contains("`phantom`") && text.contains("Credentials or Variables"), "{text}");
}

#[tokio::test]
async fn a_workflow_reads_secrets_but_the_stored_run_has_them_blanked_out() {
    let core = open().await;
    core.secrets().create_variable(variable_input("api_token", "tok-9f8e7d6c", true)).await.unwrap();
    core.secrets().create_variable(variable_input("region", "eu-west", false)).await.unwrap();

    let result = core
        .workflows()
        .run(echo(&["api_token", "region"], "${ \"Bearer \" + $secrets.api_token + \" in \" + $secrets.region }"))
        .await
        .unwrap();
    assert_eq!(result["success"], true, "{result}");
    let reply = result.to_string();
    assert!(!reply.contains("tok-9f8e7d6c"), "the reply leaked the secret: {reply}");
    assert!(reply.contains("Bearer *** in eu-west"), "a plain variable stays readable: {reply}");

    let runs = core.workflows().executions().await.unwrap();
    let stored = serde_json::to_string(&runs[0].output_json).unwrap() + &serde_json::to_string(&runs[0].logs).unwrap();
    assert!(!stored.contains("tok-9f8e7d6c"), "the stored run leaked the secret: {stored}");
    assert!(stored.contains("***"), "{stored}");
}

#[tokio::test]
async fn a_workflow_that_fails_on_a_missing_secret_says_which() {
    let core = open().await;
    let result = core.workflows().run(echo(&["not_there"], "${ $secrets.not_there }")).await.unwrap();
    assert_eq!(result["success"], false);
    assert!(result["error"].as_str().unwrap().contains("`not_there`"), "{result}");
}

#[tokio::test]
async fn a_workflow_cannot_read_a_secret_it_did_not_declare() {
    let core = open().await;
    core.secrets().create_variable(variable_input("api_token", "tok-1", true)).await.unwrap();
    let result = core.workflows().run(echo(&[], "${ $secrets.api_token }")).await.unwrap();
    assert_eq!(result["success"], false, "{result}");
    assert!(!result.to_string().contains("tok-1"));
}

#[tokio::test]
async fn ai_provider_keys_are_stored_sealed_and_older_plain_ones_are_sealed_on_open() {
    let at = path("ai");
    let core = open_at(&at).await;
    let provider = core
        .ai()
        .create(ProviderInput {
            name: "Main".into(),
            provider: "openai".into(),
            base_url: "https://api.openai.com/v1".into(),
            model: "gpt".into(),
            api_key: Some("sk-new-key".into()),
            active: false,
        })
        .await
        .unwrap();
    assert!(provider.api_key_set);
    let stored = ai_provider::Entity::find().one(&core.db).await.unwrap().unwrap();
    assert!(stored.api_key.starts_with("ffenc:v1:") && !stored.api_key.contains("sk-new-key"), "{}", stored.api_key);

    // A key an earlier version wrote as plain text.
    let now = chrono::Utc::now().naive_utc();
    ai_provider::ActiveModel {
        id: sea_orm::NotSet,
        name: Set("Old".into()),
        provider: Set("openai".into()),
        base_url: Set("https://api.openai.com/v1".into()),
        model: Set("gpt".into()),
        api_key: Set("sk-old-plain".into()),
        active: Set(false),
        created_at: Set(now),
        updated_at: Set(now),
    }
    .insert(&core.db)
    .await
    .unwrap();
    drop(core);

    let core = open_at(&at).await;
    let keys = ai_provider::Entity::find().all(&core.db).await.unwrap();
    assert_eq!(keys.len(), 2);
    for row in keys {
        assert!(row.api_key.starts_with("ffenc:v1:"), "{} is still plain: {}", row.name, row.api_key);
        assert!(!row.api_key.contains("sk-"));
    }
}

#[tokio::test]
async fn a_store_opened_with_another_master_key_refuses_to_open_its_secrets() {
    let at = path("key");
    let core = open_at(&at).await;
    core.secrets().create_variable(variable_input("token", "abc", true)).await.unwrap();
    drop(core);
    std::fs::write(at.with_extension("key"), "ZmFrZWZha2VmYWtlZmFrZWZha2VmYWtlZmFrZWZha2U=").unwrap();
    let core = open_at(&at).await;
    let error = core.secrets().resolve(&["token".into()]).await.unwrap_err();
    assert!(error.to_string().contains("different master key"), "{error}");
}

/// A token endpoint that answers every request with the next body in `bodies`.
fn token_server(bodies: Vec<serde_json::Value>) -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/token", listener.local_addr().unwrap());
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = seen.clone();
    std::thread::spawn(move || {
        for body in bodies {
            let Ok((mut stream, _)) = listener.accept() else { return };
            let mut buffer = vec![0u8; 8192];
            let read = stream.read(&mut buffer).unwrap_or(0);
            let request = String::from_utf8_lossy(&buffer[..read]).to_string();
            log.lock().unwrap().push(request.split("\r\n\r\n").nth(1).unwrap_or_default().to_owned());
            let body = body.to_string();
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    (url, seen)
}

#[tokio::test]
async fn an_oauth2_token_is_renewed_when_it_runs_out_and_kept_for_the_next_run() {
    let (url, seen) = token_server(vec![
        json!({ "access_token": "access-1", "expires_in": 3600, "refresh_token": "refresh-2" }),
        json!({ "access_token": "access-2", "expires_in": 3600 }),
    ]);
    let core = open().await;
    let secrets = core.secrets();
    let created = secrets
        .create_credential(credential_input(
            "crm",
            "oauth2",
            &[
                ("grant", "refresh_token"),
                ("token_url", &url),
                ("client_id", "cid"),
                ("client_secret", "csecret"),
                ("refresh_token", "refresh-1"),
            ],
        ))
        .await
        .unwrap();
    assert!(!created.secrets_set.contains(&"access_token".to_owned()));

    // No token yet: the first read asks the provider, using the refresh token.
    let first = secrets.resolve(&["crm".into(), "crm_authorization".into()]).await.unwrap().values;
    assert_eq!(first["crm"], "access-1");
    assert_eq!(first["crm_authorization"], "Bearer access-1");
    // A valid token is reused without calling the provider again.
    let again = secrets.resolve(&["crm".into()]).await.unwrap().values;
    assert_eq!(again["crm"], "access-1");
    assert_eq!(seen.lock().unwrap().len(), 1);
    let sent = seen.lock().unwrap()[0].clone();
    assert!(sent.contains("grant_type=refresh_token") && sent.contains("refresh_token=refresh-1"), "{sent}");
    assert!(sent.contains("client_id=cid") && sent.contains("client_secret=csecret"), "{sent}");

    // The provider rotated the refresh token, so the next renewal uses the new one.
    let refreshed = secrets.refresh_credential(created.id).await.unwrap();
    assert!(refreshed.secrets_set.contains(&"access_token".to_owned()));
    assert_eq!(secrets.resolve(&["crm".into()]).await.unwrap().values["crm"], "access-2");
    assert!(seen.lock().unwrap()[1].contains("refresh_token=refresh-2"), "{:?}", seen.lock().unwrap());
    assert!(!json!(refreshed).to_string().contains("access-2"));
}

#[tokio::test]
async fn an_oauth2_token_that_cannot_be_renewed_says_why_without_echoing_secrets() {
    let core = open().await;
    let secrets = core.secrets();
    secrets
        .create_credential(credential_input(
            "dead",
            "oauth2",
            &[("token_url", "http://127.0.0.1:1/token"), ("client_id", "cid"), ("client_secret", "csecret")],
        ))
        .await
        .unwrap();
    let error = secrets.resolve(&["dead".into()]).await.unwrap_err();
    assert!(matches!(error, CoreError::Upstream(_)), "{error}");
    assert!(!error.to_string().contains("csecret"));
}

#[tokio::test]
async fn a_sealed_value_copied_to_another_row_does_not_open() {
    let core = open().await;
    let secrets = core.secrets();
    let a = secrets.create_credential(credential_input("one", "bearer", &[("token", "token-of-one")])).await.unwrap();
    let b = secrets.create_credential(credential_input("two", "bearer", &[("token", "token-of-two")])).await.unwrap();
    let rows = credential::Entity::find().all(&core.db).await.unwrap();
    let sealed_of = |id: i32| rows.iter().find(|row| row.id == id).unwrap().secret.clone();

    // Someone with write access to the database copies one row's sealed secret onto the other.
    let mut victim = rows.iter().find(|row| row.id == b.id).unwrap().clone().into_active_model();
    victim.secret = Set(sealed_of(a.id));
    victim.update(&core.db).await.unwrap();

    let error = secrets.resolve(&["two".into()]).await.unwrap_err();
    assert!(error.to_string().contains("Could not open the secret `two`"), "{error}");
    assert_eq!(secrets.resolve(&["one".into()]).await.unwrap().values["one"], "token-of-one");

    // The same holds for a secret variable.
    let x = secrets.create_variable(variable_input("x", "value-x", true)).await.unwrap();
    let y = secrets.create_variable(variable_input("y", "value-y", true)).await.unwrap();
    let rows = variable::Entity::find().all(&core.db).await.unwrap();
    let mut victim = rows.iter().find(|row| row.id == y.id).unwrap().clone().into_active_model();
    victim.value = Set(rows.iter().find(|row| row.id == x.id).unwrap().value.clone());
    victim.update(&core.db).await.unwrap();
    assert!(secrets.resolve(&["y".into()]).await.is_err());
}

#[tokio::test]
async fn values_sealed_to_the_column_only_are_sealed_again_to_their_row_when_the_store_opens() {
    let at = path("bind");
    let core = open_at(&at).await;
    let created = core.secrets().create_credential(credential_input("old", "bearer", &[("token", "tok-old")])).await.unwrap();
    // What the first version of the format wrote: bound to the column, not the row.
    let vault = core.vault().unwrap();
    let legacy = vault.seal_str(r#"{"token":"tok-old"}"#, "credentials.secret");
    let row = credential::Entity::find_by_id(created.id).one(&core.db).await.unwrap().unwrap();
    let mut active = row.into_active_model();
    active.secret = Set(legacy.clone());
    active.update(&core.db).await.unwrap();
    // It still reads, before anything is sealed again.
    assert_eq!(core.secrets().resolve(&["old".into()]).await.unwrap().values["old"], "tok-old");
    drop(core);

    let core = open_at(&at).await;
    let row = credential::Entity::find_by_id(created.id).one(&core.db).await.unwrap().unwrap();
    assert_ne!(row.secret, legacy, "it should have been sealed again");
    let vault = core.vault().unwrap();
    assert!(vault.open_str(&row.secret, &format!("credentials.secret:{}", created.id)).is_ok());
    assert_eq!(core.secrets().resolve(&["old".into()]).await.unwrap().values["old"], "tok-old");
}

#[tokio::test]
async fn rotating_the_master_key_keeps_every_secret_readable_and_seals_them_under_the_new_key() {
    let at = path("rotate");
    let core = open_at(&at).await;
    core.secrets().create_variable(variable_input("token", "tok-1", true)).await.unwrap();
    core.secrets().create_credential(credential_input("api", "bearer", &[("token", "bearer-1")])).await.unwrap();
    let old_id = core.vault().unwrap().key_id().to_owned();
    drop(core);

    // Rotate: the key in use becomes `.old`, and a new key takes its place.
    let key_file = at.with_extension("key");
    let old_key = std::fs::read_to_string(&key_file).unwrap();
    std::fs::write(at.with_extension("key.old"), old_key).unwrap();
    std::fs::write(&key_file, "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE=").unwrap();

    let core = open_at(&at).await;
    let new_id = core.vault().unwrap().key_id().to_owned();
    assert_ne!(old_id, new_id);
    let found = core.secrets().resolve(&["token".into(), "api".into()]).await.unwrap().values;
    assert_eq!((found["token"].as_str(), found["api"].as_str()), ("tok-1", "bearer-1"));
    for row in variable::Entity::find().all(&core.db).await.unwrap() {
        assert!(core.vault().unwrap().is_current(&row.value), "{} was not sealed under the new key", row.name);
    }
    for row in credential::Entity::find().all(&core.db).await.unwrap() {
        assert!(core.vault().unwrap().is_current(&row.secret));
    }
    drop(core);

    // With the old key gone, the sealed-again values still open.
    std::fs::remove_file(at.with_extension("key.old")).unwrap();
    let core = open_at(&at).await;
    assert_eq!(core.secrets().resolve(&["token".into()]).await.unwrap().values["token"], "tok-1");
}

async fn raw_runs(core: &Core) -> Vec<ferrisflow_core::models::execution::Model> {
    ferrisflow_core::models::execution::Entity::find().all(&core.db).await.unwrap()
}

#[tokio::test]
async fn stored_runs_are_sealed_at_rest_and_read_back_as_they_were() {
    let core = open().await;
    let request = ExecuteRequest {
        definition_json: json!({
            "document": { "dsl": "1.0.3", "namespace": "test", "name": "keep", "version": "1.0.0" },
            "do": [{ "say": { "set": { "customer": "Ada Lovelace, ada@example.com" } } }]
        })
        .to_string(),
        input: Some(json!({ "card": "4111-1111-1111-1111" })),
        workflow_id: None,
        workflow_name: None,
    };
    assert_eq!(core.workflows().run(request).await.unwrap()["success"], true);

    let raw = raw_runs(&core).await;
    // The definition is the workflow itself, which is stored as written; what a run was given and
    // produced is what is sealed.
    let stored = format!("{} {:?} {:?} {}", raw[0].input_json, raw[0].output_json, raw[0].error, raw[0].logs_json);
    for hidden in ["4111-1111-1111-1111", "Ada Lovelace"] {
        assert!(!stored.contains(hidden), "{hidden} is in the database as plain text: {stored}");
    }
    assert!(raw[0].input_json.starts_with("ffenc:v1:") && raw[0].logs_json.starts_with("ffenc:v1:"));
    assert!(raw[0].output_json.as_deref().is_some_and(|text| text.starts_with("ffenc:v1:")));

    let run = &core.workflows().executions().await.unwrap()[0];
    assert!(run.input_json.contains("4111-1111-1111-1111"), "{}", run.input_json);
    assert!(run.output_json.as_deref().unwrap().contains("Ada Lovelace"));
}

#[tokio::test]
async fn runs_stored_as_plain_text_are_sealed_once_and_still_read() {
    use ferrisflow_core::models::execution;
    let core = open().await;
    execution::ActiveModel {
        id: sea_orm::NotSet,
        workflow_id: Set(None),
        workflow_name: Set("old".into()),
        status: Set("failed".into()),
        started_at: Set(chrono::Utc::now().naive_utc()),
        finished_at: Set(None),
        duration_ms: Set(None),
        input_json: Set(r#"{"secret":"plain-input"}"#.into()),
        output_json: Set(None),
        error: Set(Some("plain-error".into())),
        definition_json: Set("{}".into()),
        logs_json: Set("[]".into()),
        acknowledged_at: Set(None),
    }
    .insert(&core.db)
    .await
    .unwrap();
    // Before it is sealed it reads as it always did.
    assert!(core.workflows().executions().await.unwrap()[0].input_json.contains("plain-input"));

    assert_eq!(core.secrets().seal_run_history().await.unwrap(), 1);
    assert_eq!(core.secrets().seal_run_history().await.unwrap(), 0, "a sealed run is left alone");
    let rows = raw_runs(&core).await;
    let raw = format!("{} {:?}", rows[0].input_json, rows[0].error);
    assert!(!raw.contains("plain-input") && !raw.contains("plain-error"), "{raw}");
    let run = &core.workflows().executions().await.unwrap()[0];
    assert!(run.input_json.contains("plain-input"));
    assert_eq!(run.error.as_deref(), Some("plain-error"));
}

#[tokio::test]
async fn a_run_sealed_for_one_row_does_not_open_in_another() {
    let core = open().await;
    for name in ["a", "b"] {
        let mut request = echo(&[], "${ 1 }");
        request.workflow_name = Some(name.into());
        core.workflows().run(request).await.unwrap();
    }
    let rows = raw_runs(&core).await;
    let (first, second) = (&rows[0], &rows[1]);
    let mut victim = second.clone().into_active_model();
    victim.input_json = Set(first.input_json.clone());
    victim.update(&core.db).await.unwrap();
    let runs = core.workflows().executions().await.unwrap();
    let copied = runs.iter().find(|run| run.id == second.id).unwrap();
    assert!(copied.input_json.contains("could not be opened"), "{}", copied.input_json);
}

#[tokio::test]
async fn the_key_in_use_is_reported_and_can_be_replaced_from_the_app() {
    let at = path("rotate-app");
    let core = open_at(&at).await;
    core.secrets().create_variable(variable_input("token", "tok-1", true)).await.unwrap();
    core.secrets().create_credential(credential_input("api", "bearer", &[("token", "bearer-1")])).await.unwrap();
    core.ai()
        .create(ProviderInput {
            name: "Main".into(),
            provider: "openai".into(),
            base_url: "https://api.openai.com/v1".into(),
            model: "gpt".into(),
            api_key: Some("sk-rotate".into()),
            active: false,
        })
        .await
        .unwrap();
    core.workflows().run(echo(&[], "${ \"kept\" }")).await.unwrap();

    let before = core.secrets().encryption_status();
    assert!(before.can_rotate && before.problem.is_none() && before.previous_keys == 0, "{before:?}");

    let rotation = core.secrets().rotate_master_key().await.unwrap();
    assert_ne!(Some(rotation.key_id.clone()), before.key_id);
    assert!(rotation.resealed >= 4, "the variable, credential, AI key and run: {rotation:?}");
    let after = core.secrets().encryption_status();
    assert_eq!((after.key_id.as_deref(), after.previous_keys), (Some(rotation.key_id.as_str()), 1));
    assert!(at.with_extension("key.old").exists(), "the old key is kept for backups");

    // Everything still reads, and everything is sealed under the new key.
    assert_eq!(core.secrets().resolve(&["token".into(), "api".into()]).await.unwrap().values["token"], "tok-1");
    let vault = core.vault().unwrap();
    assert!(raw_runs(&core).await.iter().all(|run| vault.is_current(&run.input_json) && vault.is_current(&run.logs_json)));
    assert!(core.workflows().executions().await.unwrap()[0].output_json.as_deref().unwrap().contains("kept"));
    assert!(ai_provider::Entity::find().all(&core.db).await.unwrap().iter().all(|row| vault.is_current(&row.api_key)));

    // A second rotation replaces the old key again, and a restart reads the new files.
    core.secrets().rotate_master_key().await.unwrap();
    drop(core);
    let core = open_at(&at).await;
    assert_eq!(core.secrets().resolve(&["token".into()]).await.unwrap().values["token"], "tok-1");
}

#[tokio::test]
async fn a_key_that_is_not_a_file_cannot_be_rotated_from_the_app() {
    let core = Core::open(OpenOptions { database_url: "sqlite::memory:".into(), seed_admin: false }).await.unwrap();
    let status = core.secrets().encryption_status();
    assert!(!status.can_rotate && status.key_id.is_some(), "{status:?}");
    let error = core.secrets().rotate_master_key().await.unwrap_err();
    assert!(matches!(error, CoreError::Invalid(_)), "{error}");
}

#[tokio::test]
async fn a_credential_limited_to_a_group_or_workflow_is_read_only_there() {
    let core = open().await;
    core.secrets().create_credential(scoped("crm", "group", "sales")).await.unwrap();
    core.secrets().create_credential(scoped("one", "workflow", "sales/sync")).await.unwrap();
    core.secrets().create_credential(credential_input("everywhere", "bearer", &[("token", "w")])).await.unwrap();

    let reads = |namespace: &str, name: &str, names: &[&str]| {
        let context = ferrisflow_core::services::credential_scope::Context::of(&json!({
            "document": { "namespace": namespace, "name": name }
        }));
        let declared = ferrisflow_core::services::secrets::Declared {
            context,
            names: names.iter().map(|name| (*name).to_owned()).collect(),
        };
        let secrets = core.secrets();
        async move { secrets.resolve_for(&[declared]).await }
    };
    // The group reaches `crm`, a workflow in it reaches its own, and everyone reaches the workspace one.
    assert_eq!(reads("sales", "report", &["crm"]).await.unwrap().values["crm"], "crm-secret");
    assert_eq!(reads("sales", "sync", &["one", "everywhere"]).await.unwrap().values["one"], "one-secret");
    assert!(reads("ops", "any", &["everywhere"]).await.is_ok());

    // Outside its scope the credential is refused, and the error says where it is allowed.
    let error = reads("ops", "report", &["crm"]).await.unwrap_err().to_string();
    assert!(error.contains("the group sales") && error.contains("`crm`"), "{error}");
    let error = reads("sales", "report", &["one"]).await.unwrap_err().to_string();
    assert!(error.contains("the workflow sales/sync"), "{error}");
    // The refusal never carries the secret.
    assert!(!error.contains("one-secret"));

    // Through a real run, with the secret declared.
    let mut ok = named("sales", "sync", &["one"]);
    ok.workflow_name = Some("ok".into());
    assert_eq!(core.workflows().run(ok).await.unwrap()["success"], true);
    let outside = core.workflows().run(named("ops", "sync", &["one"])).await.unwrap();
    assert_eq!(outside["success"], false);
    assert!(outside["error"].as_str().unwrap().contains("the workflow sales/sync"), "{outside}");
}

#[tokio::test]
async fn a_called_workflow_may_read_what_its_own_scope_allows() {
    let core = open().await;
    core.secrets().create_credential(scoped("inner", "workflow", "lib/send")).await.unwrap();
    let context = |namespace: &str, name: &str| {
        ferrisflow_core::services::credential_scope::Context::of(&json!({
            "document": { "namespace": namespace, "name": name }
        }))
    };
    let declared = |namespace: &str, name: &str, names: &[&str]| ferrisflow_core::services::secrets::Declared {
        context: context(namespace, name),
        names: names.iter().map(|name| (*name).to_owned()).collect(),
    };
    // The caller declares nothing, the callee declares `inner` and is the workflow it is limited to.
    let both = [declared("app", "main", &[]), declared("lib", "send", &["inner"])];
    assert_eq!(core.secrets().resolve_for(&both).await.unwrap().values["inner"], "inner-secret");
    // A caller that declares it too, without being the workflow it is limited to, does not get it
    // through the callee.
    let both = [declared("app", "main", &["inner"]), declared("lib", "send", &["inner"])];
    assert_eq!(core.secrets().resolve_for(&both).await.unwrap().values["inner"], "inner-secret");
    let only_caller = [declared("app", "main", &["inner"])];
    assert!(core.secrets().resolve_for(&only_caller).await.is_err());
}

#[tokio::test]
async fn a_credential_scope_is_saved_changed_and_checked() {
    use ferrisflow_core::models::plugin;
    let core = open().await;
    let made = core.secrets().create_credential(scoped("crm", "group", "sales")).await.unwrap();
    assert_eq!((made.scope.as_str(), made.scope_target.as_deref()), ("group", Some("sales")));
    let plain = core.secrets().create_credential(credential_input("plain", "bearer", &[("token", "t")])).await.unwrap();
    assert_eq!((plain.scope.as_str(), plain.scope_target), ("workspace", None));

    // A scope can be changed later without retyping the secret.
    let mut edit = scoped("crm", "workflow", "sales/sync");
    edit.fields.clear();
    let edited = core.secrets().update_credential(made.id, edit).await.unwrap();
    assert_eq!(edited.scope, "workflow");
    assert_eq!(edited.secrets_set, ["token"]);
    let mut back = credential_input("crm", "bearer", &[]);
    back.scope = Some("workspace".into());
    back.scope_target = Some("left over".into());
    let back = core.secrets().update_credential(made.id, back).await.unwrap();
    assert_eq!((back.scope.as_str(), back.scope_target), ("workspace", None));

    // Bad choices are refused with something a person can act on.
    for (kind, target) in [("group", ""), ("workflow", "no-slash"), ("team", "x")] {
        let error = core.secrets().create_credential(scoped("bad", kind, target)).await.unwrap_err();
        assert!(matches!(error, CoreError::Invalid(_)), "{kind} {target}: {error}");
    }
    let error = core.secrets().create_credential(scoped("bad", "plugin", "nobody.here")).await.unwrap_err();
    assert!(error.to_string().contains("not installed"), "{error}");

    // A plugin that is installed can be chosen.
    let now = chrono::Utc::now().naive_utc();
    plugin::ActiveModel {
        uid: Set("acme.crm".into()),
        name: Set("CRM".into()),
        version: Set("1.0.0".into()),
        description: Set(None),
        manifest_json: Set("{}".into()),
        files_json: Set("{}".into()),
        source_url: Set(None),
        enabled: Set(true),
        visibility: Set(None),
        created_at: Set(now),
        updated_at: Set(now),
    }
    .insert(&core.db)
    .await
    .unwrap();
    let in_plugin = core.secrets().create_credential(scoped("pluginonly", "plugin", "acme.crm")).await.unwrap();
    assert_eq!(in_plugin.scope, "plugin");
    let by_plugin = ferrisflow_core::services::secrets::Declared {
        context: ferrisflow_core::services::credential_scope::Context::of(&json!({
            "document": { "namespace": "x", "name": "y", "metadata": { "ferrisflow": { "plugin": "acme.crm" } } }
        })),
        names: vec!["pluginonly".into()],
    };
    assert!(core.secrets().resolve_for(&[by_plugin]).await.is_ok());
    assert!(core.secrets().resolve(&["pluginonly".into()]).await.is_err(), "outside any plugin");
}
