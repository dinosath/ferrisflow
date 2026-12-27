//! FerrisKey in containers and the `ferrisflow` realm, shared by the end-to-end tests.

// Each test binary uses its own part.
#![allow(dead_code)]

use serde_json::{Value, json};
use std::time::Duration;
use testcontainers::{
    ContainerAsync, GenericImage, ImageExt,
    core::{ContainerPort, WaitFor, wait::ExitWaitStrategy},
    runners::AsyncRunner,
};

pub const FERRISKEY: &str = "ghcr.io/ferriskey/ferriskey-api";
pub const VERSION: &str = "0.12.1";
pub const POSTGRES: &str = "docker.io/library/postgres";
pub const PASSWORD: &str = "Ferrisflow-e2e-password-1";
pub const READ: &str = "ferrisflow:read";
pub const WRITE: &str = "ferrisflow:write";
pub const ADMIN: &str = "ferrisflow:admin";

/// A running FerrisKey. Dropping it removes its containers and network.
pub struct FerrisKey {
    pub url: String,
    _api: ContainerAsync<GenericImage>,
    _database: ContainerAsync<GenericImage>,
}

pub async fn start_ferriskey() -> FerrisKey {
    let unique = format!("ferrisflow-e2e-{}", std::process::id());
    let database_host = format!("{unique}-db");
    let database = GenericImage::new(POSTGRES, "18.2")
        // The first start of the image restarts the server once, so wait for the second.
        .with_wait_for(WaitFor::message_on_stdout("PostgreSQL init process complete"))
        .with_wait_for(WaitFor::message_on_stderr("database system is ready to accept connections"))
        .with_env_var("POSTGRES_DB", "ferriskey")
        .with_env_var("POSTGRES_USER", "ferriskey")
        .with_env_var("POSTGRES_PASSWORD", "ferriskey")
        .with_network(&unique)
        .with_container_name(&database_host)
        .start()
        .await
        .expect("start PostgreSQL");
    let database_url = format!("postgres://ferriskey:ferriskey@{database_host}/ferriskey");
    let _migrated = GenericImage::new(FERRISKEY, VERSION)
        .with_entrypoint("sqlx")
        .with_wait_for(WaitFor::exit(ExitWaitStrategy::new().with_exit_code(0)))
        .with_env_var("DATABASE_URL", database_url)
        .with_cmd(["migrate", "run", "--source", "/usr/local/src/ferriskey/migrations"])
        .with_network(&unique)
        .with_startup_timeout(Duration::from_secs(120))
        .start()
        .await
        .expect("migrate FerrisKey");
    let api = GenericImage::new(FERRISKEY, VERSION)
        .with_exposed_port(ContainerPort::Tcp(3333))
        .with_wait_for(WaitFor::message_on_stderr("listening on"))
        .with_env_var("DATABASE_HOST", &database_host)
        .with_env_var("DATABASE_NAME", "ferriskey")
        .with_env_var("DATABASE_USER", "ferriskey")
        .with_env_var("DATABASE_PASSWORD", "ferriskey")
        .with_env_var("ADMIN_USERNAME", "admin")
        .with_env_var("ADMIN_PASSWORD", "admin")
        .with_env_var("ADMIN_EMAIL", "admin@localhost")
        .with_env_var("ALLOWED_ORIGINS", "http://localhost:5555")
        .with_env_var("WEBAPP_URL", "http://localhost:5555")
        .with_network(&unique)
        .with_startup_timeout(Duration::from_secs(120))
        .start()
        .await
        .expect("start FerrisKey");
    let port = api.get_host_port_ipv4(3333).await.expect("FerrisKey port");
    FerrisKey { url: format!("http://127.0.0.1:{port}"), _api: api, _database: database }
}

/// The `ferrisflow` realm, set up as the README describes, through FerrisKey's admin API.
pub struct Realm {
    pub http: reqwest::Client,
    pub url: String,
    pub admin_token: String,
    pub client: String,
    pub secret: String,
}

/// FerrisKey wraps some replies in `data` and not others.
pub fn data(mut body: Value) -> Value {
    if body.get("data").is_some() { body["data"].take() } else { body }
}

impl Realm {
    pub async fn create(base: &str) -> Self {
        let http = reqwest::Client::new();
        let form = [("grant_type", "password"), ("client_id", "admin-cli"), ("username", "admin"), ("password", "admin")];
        let login: Value = http
            .post(format!("{base}/realms/master/protocol/openid-connect/token"))
            .form(&form)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let mut realm = Self {
            url: format!("{base}/realms/ferrisflow"),
            admin_token: login["access_token"].as_str().expect("admin token").to_owned(),
            http,
            client: String::new(),
            secret: String::new(),
        };
        let created = realm.http.post(format!("{base}/realms")).bearer_auth(&realm.admin_token);
        assert!(created.json(&json!({ "name": "ferrisflow" })).send().await.unwrap().status().is_success());
        let client = realm
            .admin(
                reqwest::Method::POST,
                "clients",
                json!({
                    "name": "ferrisflow", "client_id": "ferrisflow", "client_type": "confidential",
                    "protocol": "openid-connect", "public_client": false, "enabled": true,
                    "service_account_enabled": true, "direct_access_grants_enabled": true,
                }),
            )
            .await;
        realm.client = client["id"].as_str().unwrap().to_owned();
        let secret = realm.admin(reqwest::Method::GET, &format!("clients/{}/client-secret", realm.client), Value::Null).await;
        realm.secret = secret["client_secret"].as_str().unwrap().to_owned();
        for name in [READ, WRITE, ADMIN] {
            let scope = json!({ "name": name, "protocol": "openid-connect", "is_default": false });
            let scope = realm.admin(reqwest::Method::POST, "client-scopes", scope).await;
            let path = format!("clients/{}/default-client-scopes/{}", realm.client, scope["id"].as_str().unwrap());
            realm.admin(reqwest::Method::PUT, &path, Value::Null).await;
        }
        realm
    }

    pub async fn admin(&self, method: reqwest::Method, path: &str, body: Value) -> Value {
        let mut request = self.http.request(method, format!("{}/{path}", self.url)).bearer_auth(&self.admin_token);
        if !body.is_null() {
            request = request.json(&body);
        }
        let response = request.send().await.unwrap();
        let status = response.status();
        let text = response.text().await.unwrap();
        assert!(status.is_success(), "{path}: {status} {text}");
        data(serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    pub async fn role(&self, name: &str) -> String {
        let role = self.admin(reqwest::Method::POST, "roles", json!({ "name": name, "permissions": [] })).await;
        role["id"].as_str().unwrap().to_owned()
    }

    pub async fn user(&self, name: &str, roles: &[&str]) -> String {
        let profile = json!({
            "username": name, "email": format!("{name}@example.com"), "email_verified": true,
            "firstname": name, "lastname": "Test",
        });
        let id = self.admin(reqwest::Method::POST, "users", profile).await["id"].as_str().unwrap().to_owned();
        let password = json!({ "credential_type": "password", "temporary": false, "value": PASSWORD });
        self.admin(reqwest::Method::PUT, &format!("users/{id}/reset-password"), password).await;
        for role in roles {
            self.admin(reqwest::Method::POST, &format!("users/{id}/roles/{role}"), Value::Null).await;
        }
        id
    }

    pub async fn request_token(&self, form: &[(&str, &str)]) -> (u16, Value) {
        let mut form = form.to_vec();
        form.extend([("client_id", "ferrisflow"), ("client_secret", self.secret.as_str())]);
        let response = self
            .http
            .post(format!("{}/protocol/openid-connect/token", self.url))
            .form(&form)
            .send()
            .await
            .unwrap();
        (response.status().as_u16(), response.json().await.unwrap_or(Value::Null))
    }

    /// An access token for a user, asking for `scope`.
    pub async fn token(&self, user: &str, scope: &str) -> String {
        let (status, body) = self
            .request_token(&[("grant_type", "password"), ("username", user), ("password", PASSWORD), ("scope", scope)])
            .await;
        assert_eq!(status, 200, "{user}: {body}");
        body["access_token"].as_str().unwrap().to_owned()
    }

    pub async fn introspect(&self, token: &str) -> Value {
        self.http
            .post(format!("{}/protocol/openid-connect/token/introspect", self.url))
            .basic_auth("ferrisflow", Some(&self.secret))
            .form(&[("token", token)])
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap()
    }
}

impl Realm {
    /// The realm roles named after the three scopes, as `[read, write, admin]`.
    pub async fn scope_roles(&self) -> [String; 3] {
        [self.role(READ).await, self.role(WRITE).await, self.role(ADMIN).await]
    }
}

/// Point a server built after this call at the realm.
///
/// # Safety
///
/// Call it while nothing else reads or writes the environment.
pub unsafe fn configure_server(realm: &Realm) {
    // SAFETY: the caller's promise.
    unsafe {
        std::env::set_var("OAUTH_INTROSPECTION_URL", format!("{}/protocol/openid-connect/token/introspect", realm.url));
        std::env::set_var("OAUTH_CLIENT_ID", "ferrisflow");
        std::env::set_var("OAUTH_CLIENT_SECRET", &realm.secret);
        std::env::set_var("OAUTH_REQUIRE_ROLES", "true");
        for variable in ["AUTH_REQUIRED", "OIDC_ENABLED", "OAUTH_READ_SCOPE", "OAUTH_WRITE_SCOPE", "OAUTH_ADMIN_SCOPE"] {
            std::env::remove_var(variable);
        }
    }
}
