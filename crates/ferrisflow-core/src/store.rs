use crate::error::CoreError;
use sea_orm::{DatabaseConnection, EntityTrait, IntoActiveModel, Set};

/// Handle to the local data store and everything that runs against it.
///
/// Every front end — the REST server, the desktop app and the mobile app —
/// talks to the same `Core`, so behaviour is identical online and offline.
#[derive(Clone)]
pub struct Core {
    pub db: DatabaseConnection,
    /// Shared by every clone, so a key rotated through one handle applies to all of them.
    keys: std::sync::Arc<std::sync::RwLock<KeyState>>,
}

/// The master key in use, or why there is none.
pub(crate) struct KeyState {
    pub vault: Option<std::sync::Arc<crate::vault::Vault>>,
    /// Why there is no vault, shown when something needs one.
    pub problem: Option<String>,
    pub source: Option<crate::vault::KeySource>,
}

/// The packages of `plugins/`, gathered by the build script.
const BUNDLED_PLUGINS: &[&str] = include!(concat!(env!("OUT_DIR"), "/bundled_plugins.rs"));

/// How [`Core::open`] prepares the store.
#[derive(Clone, Debug)]
pub struct OpenOptions {
    /// SeaORM connection URL, for example `sqlite://ferrisflow.db?mode=rwc`.
    pub database_url: String,
    /// Create the built-in `admin` user and password. Only the REST server with
    /// internal authentication needs this; local apps have a single user.
    pub seed_admin: bool,
}

impl OpenOptions {
    /// A SQLite file store, created on first use.
    pub fn sqlite_file(path: impl AsRef<std::path::Path>) -> Self {
        Self {
            database_url: format!("sqlite://{}?mode=rwc", path.as_ref().display()),
            seed_admin: false,
        }
    }
}

impl Core {
    /// The master key, or why there is none. Everything that stores or reads a secret goes
    /// through this, so a missing key stops those calls and nothing else.
    pub fn vault(&self) -> Result<std::sync::Arc<crate::vault::Vault>, CoreError> {
        let state = self.keys.read().expect("key state lock");
        state.vault.clone().ok_or_else(|| {
            CoreError::Unavailable(
                state
                    .problem
                    .clone()
                    .unwrap_or_else(|| "No master key is set, so secrets cannot be stored.".to_owned()),
            )
        })
    }

    /// Where the master key came from, or `None` when there is no key.
    pub fn key_source(&self) -> Option<crate::vault::KeySource> {
        self.keys.read().expect("key state lock").source.clone()
    }

    /// Why there is no master key, when there is none.
    pub fn key_problem(&self) -> Option<String> {
        self.keys.read().expect("key state lock").problem.clone()
    }

    pub(crate) fn replace_vault(&self, vault: crate::vault::Vault) {
        self.keys.write().expect("key state lock").vault = Some(std::sync::Arc::new(vault));
    }

    /// Connect, migrate and seed the bundled plugins.
    pub async fn open(options: OpenOptions) -> Result<Self, CoreError> {
        let db = sea_orm::Database::connect(&options.database_url).await?;
        {
            use crate::migration::MigratorTrait;
            crate::migration::Migrator::up(&db, None).await?;
        }
        warn_about_superuser(&db).await;
        if options.seed_admin {
            if let Some(password) = ensure_admin_password(&db).await {
                tracing::warn!(
                    admin_password = %password,
                    "Generated the initial admin password. Save it securely; it is stored in app config."
                );
            }
            ensure_admin_user(&db).await;
        }
        // Built-in packages use the same resource lifecycle as imported packages.
        for package in BUNDLED_PLUGINS {
            let manifest: serde_json::Value = serde_json::from_str(package)
                .map_err(|error| CoreError::Internal(format!("invalid bundled plugin: {error}")))?;
            let uid = manifest["id"].as_str().ok_or_else(|| {
                CoreError::Internal("bundled plugin is missing its id".to_owned())
            })?;
            let existing = crate::models::plugin::Entity::find_by_id(uid).one(&db).await?;
            let mut active = existing.map(IntoActiveModel::into_active_model).unwrap_or_default();
            active.uid = Set(uid.to_owned());
            active.name = Set(manifest["name"].as_str().unwrap_or(uid).to_owned());
            active.version = Set(manifest["version"].as_str().unwrap_or("0.0.0").to_owned());
            active.description = Set(manifest["description"].as_str().map(str::to_owned));
            active.manifest_json = Set(manifest.to_string());
            active.files_json = Set("{}".to_owned());
            active.enabled = Set(true);
            crate::plugin_resources::persist(&db, active).await.map_err(CoreError::Internal)?;
        }
        crate::plugin_resources::reconcile(&db).await.map_err(CoreError::Internal)?;
        let keys = match crate::vault::Vault::for_store(&options.database_url) {
            Ok((vault, source)) => {
                KeyState { vault: Some(std::sync::Arc::new(vault)), problem: None, source: Some(source) }
            }
            Err(error) => {
                tracing::warn!(%error, "secrets cannot be stored until a master key is set");
                KeyState { vault: None, problem: Some(error.to_string()), source: None }
            }
        };
        crate::workflow_role::prepare(&db, &options.database_url, keys.vault.as_deref()).await;
        let core = Self { db, keys: std::sync::Arc::new(std::sync::RwLock::new(keys)) };
        if core.vault().is_ok() {
            match core.secrets().reseal_all().await {
                Ok(0) => {}
                Ok(count) => tracing::info!(count, "sealed secrets again in the current form"),
                Err(error) => tracing::warn!(%error, "could not encrypt stored secrets"),
            }
        }
        if let Err(error) = crate::db_triggers::reconcile(&core).await {
            tracing::warn!(%error, "could not install configured database triggers");
        }
        Ok(core)
    }

    /// Start workflow schedules and database-event listeners. Needs a Tokio runtime.
    pub fn start_background(&self) {
        // Run history is sealed in the background: there can be a lot of it.
        let core = self.clone();
        tokio::spawn(async move {
            match core.secrets().seal_run_history().await {
                Ok(0) => {}
                Ok(count) => tracing::info!(count, "sealed stored runs in the current form"),
                Err(error) => tracing::warn!(%error, "could not seal stored runs"),
            }
        });
        crate::db_triggers::spawn_listener(self.clone());
        crate::workflow_schedules::spawn(self.clone());
    }
}

async fn ensure_admin_password(db: &DatabaseConnection) -> Option<String> {
    use crate::models::app_setting;
    use sea_orm::{ActiveModelTrait, EntityTrait, IntoActiveModel, Set};

    const ADMIN_PASSWORD_KEY: &str = "auth.admin_password";
    let configured = std::env::var("ADMIN_PASSWORD").ok().filter(|value| !value.trim().is_empty());
    let existing = app_setting::Entity::find_by_id(ADMIN_PASSWORD_KEY)
        .one(db)
        .await
        .expect("load admin password config");
    if configured.is_none()
        && let Some(record) = existing.as_ref()
        && !record.value.is_empty()
    {
        if record.value.starts_with("sha256:") || record.value.starts_with("$argon2") {
            return None;
        }
        // Upgrade a password written by an earlier build that stored it directly.
        let encoded = hash_admin_password(&record.value);
        let mut active = record.clone().into_active_model();
        active.value = Set(encoded);
        active.update(db).await.expect("upgrade admin password config");
        return None;
    }

    let password = configured.clone().unwrap_or_else(generate_admin_password);
    let value = hash_admin_password(&password);
    match existing {
        Some(record) => {
            let mut active = record.into_active_model();
            active.value = Set(value);
            active.update(db).await.expect("save admin password config");
        }
        None => {
            (app_setting::ActiveModel {
                key: Set(ADMIN_PASSWORD_KEY.to_owned()),
                value: Set(value),
            })
            .insert(db)
            .await
            .expect("save admin password config");
        }
    }
    configured.is_none().then_some(password)
}

fn generate_admin_password() -> String {
    let bytes: [u8; 32] = rand::random();
    let mut password = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write;
        let _ = write!(password, "{byte:02x}");
    }
    password
}

pub fn hash_admin_password(password: &str) -> String {
    use argon2::password_hash::{PasswordHasher, SaltString};

    let salt_bytes: [u8; 16] = rand::random();
    let salt = SaltString::encode_b64(&salt_bytes).expect("encode random admin password salt");
    argon2::Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .expect("hash admin password")
        .to_string()
}

async fn ensure_admin_user(db: &DatabaseConnection) {
    use crate::models::user;
    use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, Set};

    if user::Entity::find()
        .filter(user::Column::Username.eq("admin"))
        .one(db)
        .await
        .ok()
        .flatten()
        .is_some()
    {
        return;
    }
    let now = chrono::Utc::now().naive_utc();
    let admin = user::ActiveModel {
        username: Set("admin".to_owned()),
        email: Set(None),
        display_name: Set("Administrator".to_owned()),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    };
    if let Err(error) = admin.insert(db).await {
        tracing::warn!(%error, "could not create the default admin user record");
    }
}

/// Workflows run statements on this connection, so it should be able to do no more than
/// Ferrisflow itself needs.
async fn warn_about_superuser(db: &DatabaseConnection) {
    use sea_orm::{ConnectionTrait, DatabaseBackend, Statement};
    if db.get_database_backend() != DatabaseBackend::Postgres {
        return;
    }
    let statement = Statement::from_string(
        DatabaseBackend::Postgres,
        "SELECT current_setting('is_superuser') AS value",
    );
    let superuser = db.query_one_raw(statement).await.ok().flatten().and_then(|row| {
        row.try_get::<String>("", "value").ok()
    });
    if superuser.as_deref() == Some("on") {
        tracing::warn!(
            "DATABASE_URL names a PostgreSQL superuser. Use a role that only owns Ferrisflow's database."
        );
    }
}
