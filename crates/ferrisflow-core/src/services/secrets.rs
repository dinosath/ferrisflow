//! Credentials and workspace variables, stored sealed, and how a workflow reads them.
//!
//! A workflow asks for a secret with `use.secrets: [name]` and reads it as `$secrets.name`. A name
//! resolves to a variable of that name, or to a credential: the bare credential name gives its
//! main field (a token, a password, a database URL) and `<credential>_<field>` gives any other
//! field. Only the names a workflow declares are opened, and every value that was opened is
//! blanked out of the run's output, error and step log before they are stored or returned.

use crate::services::labels::Labels;
use super::credential_kinds::{self, FieldType, KindSpec};
use super::credential_scope::{Context, Scope};
use crate::{
    Core, CoreError, CoreResult,
    models::{credential, variable},
    vault,
};
use chrono::Utc;
use sea_orm::{
    QuerySelect, TransactionTrait, ActiveModelTrait, ColumnTrait, EntityTrait, IntoActiveModel, QueryFilter, QueryOrder, Set,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashMap};

/// The columns that hold sealed values. A seal is bound to its column and its row id, so a value
/// copied to another row or column does not open.
pub(crate) const CREDENTIAL_COLUMN: &str = "credentials.secret";
pub(crate) const VARIABLE_COLUMN: &str = "variables.value";

/// The columns of a stored run that are sealed. A run holds what the workflow was given and what
/// it returned, which can be as sensitive as a secret.
pub(crate) const RUN_INPUT: &str = "executions.input_json";
pub(crate) const RUN_OUTPUT: &str = "executions.output_json";
pub(crate) const RUN_ERROR: &str = "executions.error";
pub(crate) const RUN_LOGS: &str = "executions.logs_json";

/// What a seal is bound to.
pub(crate) fn bound(column: &str, id: i32) -> String {
    format!("{column}:{id}")
}

/// Open a value stored in `column` of row `id`. Values from the first version of the format were
/// bound to the column alone and still open; [`Secrets::reseal_all`] seals them again.
pub(crate) fn open_row(vault: &vault::Vault, sealed: &str, column: &str, id: i32, name: &str) -> CoreResult<String> {
    vault
        .open_str(sealed, &bound(column, id))
        .or_else(|_| vault.open_str(sealed, column))
        .map(|text| text.to_string())
        .map_err(|error| CoreError::Unavailable(format!("Could not open the secret `{name}`: {error}")))
}

/// Whether a stored value should be sealed again: it is plain, sealed under a previous key or an
/// older key id, or bound to the column but not the row.
fn needs_reseal(vault: &vault::Vault, stored: &str, column: &str, id: i32) -> bool {
    !stored.is_empty()
        && (!vault::is_sealed(stored)
            || !vault.is_current(stored)
            || vault.open_str(stored, &bound(column, id)).is_err())
}
/// What a blanked-out secret is replaced with.
pub const REDACTED: &str = "***";
/// Renew an OAuth 2 token this long before it runs out.
const EXPIRY_MARGIN_SECONDS: i64 = 60;

/// What a person enters for a credential. A secret field left empty keeps its stored value.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct CredentialInput {
    pub name: String,
    pub kind: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub fields: BTreeMap<String, String>,
    /// `workspace` (the default), `plugin`, `group` or `workflow`.
    #[serde(default)]
    pub scope: Option<String>,
    /// The plugin id, namespace, or `namespace/name` the scope names.
    #[serde(default)]
    pub scope_target: Option<String>,
    #[serde(default)]
    pub labels: Labels,
}

/// A credential as clients see it: the readable fields, and which secret fields are set.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct CredentialResponse {
    pub id: i32,
    pub name: String,
    pub kind: String,
    pub description: Option<String>,
    pub fields: BTreeMap<String, String>,
    pub secrets_set: Vec<String>,
    pub scope: String,
    pub scope_target: Option<String>,
    pub labels: Labels,
    pub created_at: String,
    pub updated_at: String,
}

/// What a person enters for a variable. A secret variable left empty keeps its stored value.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct VariableInput {
    pub name: String,
    #[serde(default)]
    pub value: Option<String>,
    #[serde(default)]
    pub secret: bool,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub labels: Labels,
}

/// A variable as clients see it. A secret's value is never included.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct VariableResponse {
    pub id: i32,
    pub name: String,
    pub value: Option<String>,
    pub secret: bool,
    pub description: Option<String>,
    pub labels: Labels,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Own {
    None,
    Credential(i32),
    Variable(i32),
}

/// Which master key is in use.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct EncryptionStatus {
    /// Names the key without revealing it; `None` when there is no key.
    pub key_id: Option<String>,
    /// Keys values may still be sealed under while a rotation finishes.
    pub previous_keys: usize,
    /// Whether the app can replace the key (it is a file, not set by the environment).
    pub can_rotate: bool,
    /// Why there is no key, when there is none.
    pub problem: Option<String>,
    /// How this key is kept, when that changes what can be done with it.
    pub note: Option<String>,
}

/// What a key rotation did.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Rotation {
    pub key_id: String,
    /// How many stored values were sealed again.
    pub resealed: u64,
}

/// The secret names a workflow declares, and what that workflow is.
#[derive(Clone, Debug, Default)]
pub struct Declared {
    pub context: Context,
    pub names: Vec<String>,
}

/// What a workflow's declared names resolved to.
#[derive(Clone, Debug, Default)]
pub struct Resolved {
    /// Name to value, as `$secrets` shows it.
    pub values: HashMap<String, String>,
    /// The values that must be blanked out of whatever a run records: secret fields and
    /// variables, and anything built from them. A host name or a plain variable is not one.
    pub sensitive: Vec<String>,
}

/// Credentials, variables and secret resolution.
pub struct Secrets<'a> {
    core: &'a Core,
}

impl<'a> Secrets<'a> {
    pub(crate) fn new(core: &'a Core) -> Self {
        Self { core }
    }

    /// The kinds of credential and their fields.
    pub fn kinds(&self) -> Vec<KindSpec> {
        credential_kinds::kinds()
    }

    // ---- credentials -------------------------------------------------------------------------

    pub async fn credentials(&self) -> CoreResult<Vec<CredentialResponse>> {
        let rows = credential::Entity::find()
            .order_by_asc(credential::Column::Name)
            .all(&self.core.db)
            .await?;
        rows.into_iter().map(|row| self.credential_response(row)).collect()
    }

    pub async fn create_credential(&self, input: CredentialInput) -> CoreResult<CredentialResponse> {
        let vault = self.core.vault()?;
        let name = clean_name(&input.name)?;
        self.ensure_free(&name, Own::None).await?;
        let spec = kind_of(&input.kind)?;
        let (public, secret) = split_fields(&spec, &input.fields, &Map::new(), &Map::new())?;
        let scope = self.checked_scope(&input).await?;
        let labels = input.labels.clone().checked(&kind_slots(&spec.id, &public))?;
        let now = Utc::now().naive_utc();
        // The seal is bound to the row id, which exists only once the row does, so both writes
        // happen together.
        let tx = self.core.db.begin().await?;
        take_slots(&tx, &labels.default_for, Own::None).await?;
        let row = credential::ActiveModel {
            id: sea_orm::NotSet,
            name: Set(name),
            kind: Set(spec.id),
            description: Set(clean_description(input.description)),
            public_json: Set(Value::Object(public).to_string()),
            secret: Set(String::new()),
            scope: Set(scope.parts().0.to_owned()),
            scope_target: Set(scope.parts().1.map(str::to_owned)),
            labels_json: Set(labels.to_json()),
            created_at: Set(now),
            updated_at: Set(now),
        }
        .insert(&tx)
        .await?;
        let sealed = vault.seal_str(&Value::Object(secret).to_string(), &bound(CREDENTIAL_COLUMN, row.id));
        let mut active = row.into_active_model();
        active.secret = Set(sealed);
        let row = active.update(&tx).await?;
        tx.commit().await?;
        self.credential_response(row)
    }

    pub async fn update_credential(&self, id: i32, input: CredentialInput) -> CoreResult<CredentialResponse> {
        let vault = self.core.vault()?;
        let row = self.load_credential(id).await?;
        let name = clean_name(&input.name)?;
        if input.kind != row.kind {
            return Err(CoreError::Invalid(
                "A credential keeps its kind. Create a new one to change it.".into(),
            ));
        }
        self.ensure_free(&name, Own::Credential(id)).await?;
        let spec = kind_of(&row.kind)?;
        let (old_public, old_secret) = self.stored_fields(&row)?;
        let (public, secret) = split_fields(&spec, &input.fields, &old_public, &old_secret)?;
        let scope = self.checked_scope(&input).await?;
        let labels = input.labels.clone().checked(&kind_slots(&spec.id, &public))?;
        let tx = self.core.db.begin().await?;
        take_slots(&tx, &labels.default_for, Own::Credential(id)).await?;
        let mut active = row.into_active_model();
        active.labels_json = Set(labels.to_json());
        active.name = Set(name);
        active.scope = Set(scope.parts().0.to_owned());
        active.scope_target = Set(scope.parts().1.map(str::to_owned));
        active.description = Set(clean_description(input.description));
        active.public_json = Set(Value::Object(public).to_string());
        active.secret = Set(vault.seal_str(&Value::Object(secret).to_string(), &bound(CREDENTIAL_COLUMN, id)));
        active.updated_at = Set(Utc::now().naive_utc());
        let row = active.update(&tx).await?;
        tx.commit().await?;
        self.credential_response(row)
    }

    /// The scope a person chose, if it makes sense: a plugin has to be installed.
    async fn checked_scope(&self, input: &CredentialInput) -> CoreResult<Scope> {
        let scope = Scope::parse(input.scope.as_deref(), input.scope_target.as_deref())?;
        if let Scope::Plugin(uid) = &scope
            && crate::models::plugin::Entity::find_by_id(uid.clone()).one(&self.core.db).await?.is_none()
        {
            return Err(CoreError::Invalid(format!("The plugin `{uid}` is not installed.")));
        }
        Ok(scope)
    }

    pub async fn delete_credential(&self, id: i32) -> CoreResult<()> {
        self.load_credential(id).await?.into_active_model().delete(&self.core.db).await?;
        Ok(())
    }

    // ---- variables ---------------------------------------------------------------------------

    pub async fn variables(&self) -> CoreResult<Vec<VariableResponse>> {
        let rows = variable::Entity::find().order_by_asc(variable::Column::Name).all(&self.core.db).await?;
        Ok(rows.into_iter().map(variable_response).collect())
    }

    pub async fn create_variable(&self, input: VariableInput) -> CoreResult<VariableResponse> {
        let name = clean_name(&input.name)?;
        self.ensure_free(&name, Own::None).await?;
        let value = input.value.unwrap_or_default();
        if input.secret && value.is_empty() {
            return Err(CoreError::Invalid("Enter the secret value.".into()));
        }
        if input.secret {
            self.core.vault()?;
        }
        let now = Utc::now().naive_utc();
        let labels = input.labels.checked(&[])?;
        let tx = self.core.db.begin().await?;
        take_slots(&tx, &labels.default_for, Own::None).await?;
        let mut row = variable::ActiveModel {
            id: sea_orm::NotSet,
            name: Set(name),
            value: Set(if input.secret { String::new() } else { value.clone() }),
            secret: Set(input.secret),
            description: Set(clean_description(input.description)),
            labels_json: Set(labels.to_json()),
            created_at: Set(now),
            updated_at: Set(now),
        }
        .insert(&tx)
        .await?;
        if input.secret {
            let sealed = self.store_value(&value, true, row.id)?;
            let mut active = row.into_active_model();
            active.value = Set(sealed);
            row = active.update(&tx).await?;
        }
        tx.commit().await?;
        Ok(variable_response(row))
    }

    pub async fn update_variable(&self, id: i32, input: VariableInput) -> CoreResult<VariableResponse> {
        let row = self.load_variable(id).await?;
        let name = clean_name(&input.name)?;
        self.ensure_free(&name, Own::Variable(id)).await?;
        let entered = input.value.filter(|value| !value.is_empty());
        let stored = match (entered, input.secret) {
            (Some(value), secret) => self.store_value(&value, secret, id)?,
            // Keeping a secret as it is: leave the sealed value alone.
            (None, true) if row.secret => row.value.clone(),
            (None, true) => self.store_value(&row.value, true, id)?,
            // Showing a secret would reveal it without being asked, so a value must be typed.
            (None, false) if row.secret => {
                return Err(CoreError::Invalid("Enter the value to make this variable visible.".into()));
            }
            (None, false) => row.value.clone(),
        };
        let labels = input.labels.checked(&[])?;
        let tx = self.core.db.begin().await?;
        take_slots(&tx, &labels.default_for, Own::Variable(id)).await?;
        let mut active = row.into_active_model();
        active.labels_json = Set(labels.to_json());
        active.name = Set(name);
        active.value = Set(stored);
        active.secret = Set(input.secret);
        active.description = Set(clean_description(input.description));
        active.updated_at = Set(Utc::now().naive_utc());
        let row = active.update(&tx).await?;
        tx.commit().await?;
        Ok(variable_response(row))
    }

    pub async fn delete_variable(&self, id: i32) -> CoreResult<()> {
        self.load_variable(id).await?.into_active_model().delete(&self.core.db).await?;
        Ok(())
    }

    // ---- reading them from a workflow --------------------------------------------------------

    /// The values for names read outside any workflow: only what the whole workspace may read.
    pub async fn resolve(&self, names: &[String]) -> CoreResult<Resolved> {
        self.resolve_for(&[Declared { context: Context::default(), names: names.to_vec() }]).await
    }

    /// The values for the secret names workflows declare. A name nothing defines is an error
    /// that says so, rather than a silent `null` in an expression. A credential limited to a
    /// plugin, group or workflow is read only by workflows in it. OAuth 2 tokens that are about
    /// to run out are renewed first.
    pub async fn resolve_for(&self, declarations: &[Declared]) -> CoreResult<Resolved> {
        // `default_<slot>` stands for whatever holds the slot now.
        let holders = default_holders(&self.core.db).await?;
        let mut aliases: Vec<(String, String)> = Vec::new();
        let mut renamed = declarations.to_vec();
        for name in renamed.iter_mut().flat_map(|declared| declared.names.iter_mut()) {
            let Some(rest) = name.strip_prefix(DEFAULT_PREFIX) else {
                continue;
            };
            let found = holders
                .iter()
                .filter(|(slot, _)| {
                    rest.strip_prefix(slot.as_str()).is_some_and(|tail| tail.is_empty() || tail.starts_with('_'))
                })
                .max_by_key(|(slot, _)| slot.len());
            let Some((slot, holder)) = found else {
                return Err(CoreError::Invalid(format!(
                    "The workflow uses `{name}`, but nothing is the default for it. Set one under Settings, in Connections or Variables."
                )));
            };
            let real = format!("{holder}{}", &rest[slot.len()..]);
            aliases.push((name.clone(), real.clone()));
            *name = real;
        }
        let mut resolved = self.resolve_named(&renamed).await?;
        for (alias, real) in aliases {
            if let Some(value) = resolved.values.get(&real).cloned() {
                resolved.values.insert(alias, value);
            }
        }
        Ok(resolved)
    }

    async fn resolve_named(&self, declarations: &[Declared]) -> CoreResult<Resolved> {
        let mut declared = declarations.iter().flat_map(|d| d.names.clone()).collect::<Vec<_>>();
        declared.sort();
        declared.dedup();
        let mut found = HashMap::new();
        let mut sensitive: Vec<String> = Vec::new();
        if declared.is_empty() {
            return Ok(Resolved::default());
        }
        let vault = self.core.vault()?;
        let variables = variable::Entity::find()
            .filter(variable::Column::Name.is_in(declared.iter().cloned()))
            .all(&self.core.db)
            .await?;
        for row in variables {
            let value = if row.secret {
                open_row(&vault, &row.value, VARIABLE_COLUMN, row.id, &row.name)?
            } else {
                row.value
            };
            if row.secret {
                sensitive.push(value.clone());
            }
            found.insert(row.name, value);
        }
        let wanted = |name: &str| {
            declared.iter().any(|declared| declared == name || declared.starts_with(&format!("{name}_")))
        };
        let mut limited: Vec<(String, Scope)> = Vec::new();
        let credentials = credential::Entity::find().all(&self.core.db).await?;
        for row in credentials.into_iter().filter(|row| wanted(&row.name)) {
            let scope = Scope::parse(Some(&row.scope), row.scope_target.as_deref())?;
            // A field is readable when a workflow that declares it may read this credential.
            let readable = |name: &str| {
                declarations.iter().any(|d| scope.allows(&d.context) && d.names.iter().any(|n| n == name))
            };
            if !declared.iter().any(|name| readable(name) && (name == &row.name || name.starts_with(&format!("{}_", row.name)))) {
                limited.push((row.name.clone(), scope));
                continue;
            }
            let row = self.renewed(row).await?;
            for (name, value, hidden) in self.flatten(&row)? {
                if !readable(&name) {
                    continue;
                }
                if hidden {
                    sensitive.push(value.clone());
                }
                found.entry(name).or_insert(value);
            }
        }
        let missing = declared.iter().filter(|name| !found.contains_key(*name)).cloned().collect::<Vec<_>>();
        if let Some((name, scope)) = limited
            .iter()
            .find(|(name, _)| missing.iter().any(|m| m == name || m.starts_with(&format!("{name}_"))))
        {
            return Err(CoreError::Invalid(format!(
                "`{name}` can only be used by {}, not by this workflow. Change its scope under Settings, in Credentials.",
                scope.describe()
            )));
        }
        if !missing.is_empty() {
            return Err(CoreError::Invalid(format!(
                "The workflow uses {} that {} not defined. Add {} under Settings, in Credentials or Variables.",
                missing.iter().map(|name| format!("`{name}`")).collect::<Vec<_>>().join(", "),
                if missing.len() == 1 { "is" } else { "are" },
                if missing.len() == 1 { "it" } else { "them" },
            )));
        }
        found.retain(|name, _| declared.contains(name));
        sensitive.retain(|value| found.values().any(|found| found == value));
        sensitive.sort();
        sensitive.dedup();
        Ok(Resolved { values: found, sensitive })
    }

    /// Renew an OAuth 2 credential's access token now, whatever its expiry says.
    pub async fn refresh_credential(&self, id: i32) -> CoreResult<CredentialResponse> {
        let row = self.load_credential(id).await?;
        if row.kind != "oauth2" {
            return Err(CoreError::Invalid("Only OAuth 2 credentials have tokens to renew.".into()));
        }
        let row = self.renew(row, true).await?;
        self.credential_response(row)
    }

    /// Seal again everything that is not sealed in the current form: plain text an earlier version
    /// stored, values under a key being rotated away from, and values not yet bound to their row.
    /// Safe to run on every start.
    pub(crate) async fn reseal_all(&self) -> CoreResult<u64> {
        let vault = self.core.vault()?;
        let mut done = 0;
        for row in crate::models::ai_provider::Entity::find().all(&self.core.db).await? {
            if !needs_reseal(&vault, &row.api_key, crate::services::ai::API_KEY_COLUMN, row.id) {
                continue;
            }
            let key = crate::services::ai::open_key(&vault, &row)?;
            let sealed = vault.seal_str(&key, &bound(crate::services::ai::API_KEY_COLUMN, row.id));
            let mut active = row.into_active_model();
            active.api_key = Set(sealed);
            active.update(&self.core.db).await?;
            done += 1;
        }
        for row in credential::Entity::find().all(&self.core.db).await? {
            if !needs_reseal(&vault, &row.secret, CREDENTIAL_COLUMN, row.id) {
                continue;
            }
            let plain = open_row(&vault, &row.secret, CREDENTIAL_COLUMN, row.id, &row.name)?;
            let sealed = vault.seal_str(&plain, &bound(CREDENTIAL_COLUMN, row.id));
            let mut active = row.into_active_model();
            active.secret = Set(sealed);
            active.update(&self.core.db).await?;
            done += 1;
        }
        for row in variable::Entity::find().filter(variable::Column::Secret.eq(true)).all(&self.core.db).await? {
            if !needs_reseal(&vault, &row.value, VARIABLE_COLUMN, row.id) {
                continue;
            }
            let plain = open_row(&vault, &row.value, VARIABLE_COLUMN, row.id, &row.name)?;
            let sealed = vault.seal_str(&plain, &bound(VARIABLE_COLUMN, row.id));
            let mut active = row.into_active_model();
            active.value = Set(sealed);
            active.update(&self.core.db).await?;
            done += 1;
        }
        Ok(done)
    }

    // ---- run history ---------------------------------------------------------------------------

    /// A stored run's text, sealed for its row. Without a master key it is stored as it is, so a
    /// store with no key keeps working.
    pub(crate) fn seal_run_text(&self, column: &str, id: i32, text: String) -> String {
        match self.core.vault() {
            Ok(vault) if !text.is_empty() => vault.seal_str(&text, &bound(column, id)),
            _ => text,
        }
    }

    /// A stored run's text, opened. Plain text (from before runs were sealed) is returned as it
    /// is. A value that cannot be opened says so rather than failing the whole list of runs.
    pub(crate) fn open_run_text(&self, column: &str, id: i32, stored: String) -> String {
        if !vault::is_sealed(&stored) {
            return stored;
        }
        match self.core.vault().and_then(|vault| open_row(&vault, &stored, column, id, "run")) {
            Ok(text) => text,
            Err(_) => "The stored data of this run could not be opened with the current master key.".to_owned(),
        }
    }

    /// Seal every stored run that is plain, or sealed under another key, in the current form.
    /// Returns how many runs were rewritten.
    pub async fn seal_run_history(&self) -> CoreResult<u64> {
        use crate::models::execution;
        let Ok(vault) = self.core.vault() else {
            return Ok(0);
        };
        let current = format!("{}{}:%", vault::PREFIX, vault.key_id());
        let mut done = 0;
        loop {
            let rows = execution::Entity::find()
                .filter(execution::Column::InputJson.not_like(current.clone()))
                .limit(200)
                .all(&self.core.db)
                .await?;
            if rows.is_empty() {
                return Ok(done);
            }
            for row in rows {
                let id = row.id;
                let text = |column: &str, stored: &str| -> CoreResult<String> {
                    if vault::is_sealed(stored) {
                        open_row(&vault, stored, column, id, "run")
                    } else {
                        Ok(stored.to_owned())
                    }
                };
                let (input, logs) = (text(RUN_INPUT, &row.input_json)?, text(RUN_LOGS, &row.logs_json)?);
                let output = row.output_json.as_deref().map(|stored| text(RUN_OUTPUT, stored)).transpose()?;
                let error = row.error.as_deref().map(|stored| text(RUN_ERROR, stored)).transpose()?;
                let seal = |column: &str, plain: String| vault.seal_str(&plain, &bound(column, id));
                let mut active = row.into_active_model();
                active.input_json = Set(seal(RUN_INPUT, input));
                active.logs_json = Set(seal(RUN_LOGS, logs));
                active.output_json = Set(output.map(|plain| seal(RUN_OUTPUT, plain)));
                active.error = Set(error.map(|plain| seal(RUN_ERROR, plain)));
                active.update(&self.core.db).await?;
                done += 1;
            }
        }
    }

    // ---- the master key ------------------------------------------------------------------------

    /// Which key is in use and whether the app may replace it.
    pub fn encryption_status(&self) -> EncryptionStatus {
        let vault = self.core.vault().ok();
        let source = self.core.key_source();
        EncryptionStatus {
            key_id: vault.as_ref().map(|vault| vault.key_id().to_owned()),
            previous_keys: vault.as_ref().map_or(0, |vault| vault.previous_keys()),
            can_rotate: matches!(source, Some(vault::KeySource::File(_))),
            problem: if vault.is_some() { None } else { self.core.key_problem() },
            note: match source {
                Some(vault::KeySource::Environment) => Some(format!(
                    "The key comes from {}. To rotate it, set the new key there and keep the old one in {}.",
                    vault::KEY_ENV,
                    vault::PREVIOUS_KEYS_ENV
                )),
                Some(vault::KeySource::Ephemeral) => Some("This store is in memory, so its key is not kept.".to_owned()),
                _ => None,
            },
        }
    }

    /// Replace the master key with a new one and seal everything under it. The old key is kept as
    /// `<key file>.old`: keep it for as long as a backup made with it may be restored.
    pub async fn rotate_master_key(&self) -> CoreResult<Rotation> {
        static ROTATING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
        let _guard = ROTATING.lock().await;
        let Some(vault::KeySource::File(file)) = self.core.key_source() else {
            return Err(CoreError::Invalid(
                self.encryption_status()
                    .note
                    .unwrap_or_else(|| "There is no master key file to replace.".to_owned()),
            ));
        };
        // Whatever an earlier, interrupted rotation left under the older key is sealed again first,
        // because the older key is about to stop being kept.
        self.reseal_all().await?;
        self.seal_run_history().await?;
        let rotated = self
            .core
            .vault()?
            .rotate_file(&file)
            .map_err(|error| CoreError::Internal(error.to_string()))?;
        let key_id = rotated.key_id().to_owned();
        self.core.replace_vault(rotated);
        let resealed = self.reseal_all().await? + self.seal_run_history().await?;
        Ok(Rotation { key_id, resealed })
    }

    // ---- internals ---------------------------------------------------------------------------

    fn store_value(&self, value: &str, secret: bool, id: i32) -> CoreResult<String> {
        if secret {
            Ok(self.core.vault()?.seal_str(value, &bound(VARIABLE_COLUMN, id)))
        } else {
            Ok(value.to_owned())
        }
    }

    /// A name belongs to one credential or variable, so `$secrets.name` is never ambiguous.
    async fn ensure_free(&self, name: &str, own: Own) -> CoreResult<()> {
        let credential = credential::Entity::find()
            .filter(credential::Column::Name.eq(name))
            .one(&self.core.db)
            .await?;
        let variable =
            variable::Entity::find().filter(variable::Column::Name.eq(name)).one(&self.core.db).await?;
        let clash = credential.is_some_and(|row| own != Own::Credential(row.id))
            || variable.is_some_and(|row| own != Own::Variable(row.id));
        if clash {
            return Err(CoreError::Conflict(format!(
                "A credential or variable named `{name}` already exists. Names are shared, so pick another."
            )));
        }
        Ok(())
    }

    async fn load_credential(&self, id: i32) -> CoreResult<credential::Model> {
        credential::Entity::find_by_id(id)
            .one(&self.core.db)
            .await?
            .ok_or_else(|| CoreError::NotFound("Credential not found.".into()))
    }

    async fn load_variable(&self, id: i32) -> CoreResult<variable::Model> {
        variable::Entity::find_by_id(id)
            .one(&self.core.db)
            .await?
            .ok_or_else(|| CoreError::NotFound("Variable not found.".into()))
    }

    fn stored_fields(&self, row: &credential::Model) -> CoreResult<(Map<String, Value>, Map<String, Value>)> {
        let public = serde_json::from_str::<Value>(&row.public_json)
            .ok()
            .and_then(|value| value.as_object().cloned())
            .unwrap_or_default();
        let opened = open_row(&*self.core.vault()?, &row.secret, CREDENTIAL_COLUMN, row.id, &row.name)?;
        let secret = serde_json::from_str::<Value>(&opened)
            .ok()
            .and_then(|value| value.as_object().cloned())
            .unwrap_or_default();
        Ok((public, secret))
    }

    fn credential_response(&self, row: credential::Model) -> CoreResult<CredentialResponse> {
        let public = serde_json::from_str::<Value>(&row.public_json)
            .ok()
            .and_then(|value| value.as_object().cloned())
            .unwrap_or_default();
        // Which secret fields are set is read from the sealed value, so a list can say "Set"
        // without any secret leaving this function. With no key available, say nothing is set.
        let secrets_set = match self.core.vault() {
            Ok(vault) => open_row(&vault, &row.secret, CREDENTIAL_COLUMN, row.id, &row.name)
                .ok()
                .and_then(|json| serde_json::from_str::<Value>(&json).ok())
                .and_then(|value| value.as_object().cloned())
                .map(|map| {
                    map.into_iter()
                        .filter(|(_, value)| value.as_str().is_some_and(|text| !text.is_empty()))
                        .map(|(name, _)| name)
                        .collect()
                })
                .unwrap_or_default(),
            Err(_) => Vec::new(),
        };
        let spec = credential_kinds::kind(&row.kind);
        Ok(CredentialResponse {
            id: row.id,
            name: row.name,
            kind: row.kind,
            description: row.description,
            fields: public
                .into_iter()
                .filter(|(name, _)| !spec.as_ref().is_some_and(|spec| spec.field(name).is_some_and(|f| f.internal)))
                .filter_map(|(name, value)| value.as_str().map(|text| (name, text.to_owned())))
                .collect(),
            secrets_set,
            scope: row.scope,
            scope_target: row.scope_target,
            labels: Labels::parse(&row.labels_json),
            created_at: row.created_at.to_string(),
            updated_at: row.updated_at.to_string(),
        })
    }

    /// Every field of a credential as workflow secret names.
    fn flatten(&self, row: &credential::Model) -> CoreResult<Vec<(String, String, bool)>> {
        let spec = kind_of(&row.kind)?;
        let (public, secret) = self.stored_fields(row)?;
        let mut fields = BTreeMap::new();
        for (name, value) in public.iter().chain(secret.iter()) {
            if let Some(text) = value.as_str() {
                fields.insert(name.clone(), text.to_owned());
            }
        }
        match spec.id.as_str() {
            "database" => {
                if let Some(url) = database_url(&fields) {
                    fields.insert("url".into(), url);
                }
            }
            "bearer" => {
                if let Some(token) = fields.get("token") {
                    fields.insert("authorization".into(), format!("Bearer {token}"));
                }
            }
            "basic" => {
                use base64::Engine as _;
                let pair = format!(
                    "{}:{}",
                    fields.get("username").map_or("", String::as_str),
                    fields.get("password").map_or("", String::as_str)
                );
                fields.insert(
                    "authorization".into(),
                    format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(pair)),
                );
            }
            "oauth2" => {
                if let Some(token) = fields.get("access_token") {
                    fields.insert("authorization".into(), format!("Bearer {token}"));
                }
            }
            _ => {}
        }
        if spec.connection {
            fields.insert("connection".into(), connection_json(&spec.id, &fields));
        }
        // Secret fields, and values built from them, are hidden from what a run records.
        let hidden = |name: &str| {
            secret.contains_key(name) || matches!(name, "url" | "authorization" | "connection")
        };
        let mut out = Vec::new();
        if let Some(primary) = fields.get(&spec.primary) {
            out.push((row.name.clone(), primary.clone(), hidden(&spec.primary)));
        }
        for (name, value) in &fields {
            if !value.is_empty() {
                out.push((format!("{}_{name}", row.name), value.clone(), hidden(name)));
            }
        }
        Ok(out)
    }

    /// Renew an OAuth 2 credential if its token is missing or about to run out.
    async fn renewed(&self, row: credential::Model) -> CoreResult<credential::Model> {
        if row.kind != "oauth2" {
            return Ok(row);
        }
        let (public, secret) = self.stored_fields(&row)?;
        if !oauth2_needs_renewal(&public, &secret, Utc::now().timestamp()) {
            return Ok(row);
        }
        self.renew(row, false).await
    }

    async fn renew(&self, row: credential::Model, force: bool) -> CoreResult<credential::Model> {
        // Providers that rotate refresh tokens invalidate the old one at once, so two runs must
        // not renew together.
        static RENEWING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
        let _guard = RENEWING.lock().await;
        let row = self.load_credential(row.id).await?;
        let (mut public, mut secret) = self.stored_fields(&row)?;
        // Another run may have renewed it while this one waited.
        if oauth2_needs_renewal(&public, &secret, Utc::now().timestamp()) || force {
            let token = request_token(&public, &secret).await?;
            secret.insert("access_token".into(), Value::String(token.access_token));
            if let Some(refresh) = token.refresh_token {
                secret.insert("refresh_token".into(), Value::String(refresh));
            }
            match token.expires_in {
                Some(seconds) => {
                    let at = Utc::now().timestamp() + seconds;
                    public.insert("expires_at".into(), Value::String(at.to_string()));
                }
                None => {
                    public.remove("expires_at");
                }
            }
            let row_id = row.id;
            let mut active = row.into_active_model();
            active.public_json = Set(Value::Object(public).to_string());
            active.secret = Set(self
                .core
                .vault()?
                .seal_str(&Value::Object(secret).to_string(), &bound(CREDENTIAL_COLUMN, row_id)));
            active.updated_at = Set(Utc::now().naive_utc());
            return Ok(active.update(&self.core.db).await?);
        }
        Ok(row)
    }
}

/// Whether an OAuth 2 credential has no usable access token at `now` (epoch seconds).
pub(crate) fn oauth2_needs_renewal(public: &Map<String, Value>, secret: &Map<String, Value>, now: i64) -> bool {
    let token = secret.get("access_token").and_then(Value::as_str).unwrap_or_default();
    if token.is_empty() {
        return true;
    }
    match public.get("expires_at").and_then(Value::as_str).and_then(|text| text.parse::<i64>().ok()) {
        Some(expires_at) => expires_at - EXPIRY_MARGIN_SECONDS <= now,
        // A token with no expiry was pasted in and is used as it is.
        None => false,
    }
}

struct Token {
    access_token: String,
    refresh_token: Option<String>,
    expires_in: Option<i64>,
}

async fn request_token(public: &Map<String, Value>, secret: &Map<String, Value>) -> CoreResult<Token> {
    let text = |map: &Map<String, Value>, name: &str| {
        map.get(name).and_then(Value::as_str).filter(|text| !text.is_empty()).map(str::to_owned)
    };
    let token_url = text(public, "token_url")
        .ok_or_else(|| CoreError::Invalid("The OAuth 2 credential has no token URL.".into()))?;
    let refresh = text(secret, "refresh_token");
    let grant = text(public, "grant").unwrap_or_else(|| "client_credentials".into());
    let mut form: Vec<(&str, String)> = Vec::new();
    match (grant.as_str(), refresh) {
        ("refresh_token", Some(refresh)) => {
            form.push(("grant_type", "refresh_token".into()));
            form.push(("refresh_token", refresh));
        }
        ("refresh_token", None) => {
            return Err(CoreError::Invalid(
                "This OAuth 2 credential needs a refresh token. Add one, or use the client credentials grant."
                    .into(),
            ));
        }
        _ => form.push(("grant_type", "client_credentials".into())),
    }
    if let Some(id) = text(public, "client_id") {
        form.push(("client_id", id));
    }
    if let Some(client_secret) = text(secret, "client_secret") {
        form.push(("client_secret", client_secret));
    }
    if let Some(scope) = text(public, "scope") {
        form.push(("scope", scope));
    }
    let body = url::form_urlencoded::Serializer::new(String::new()).extend_pairs(&form).finish();
    let response = reqwest::Client::new()
        .post(&token_url)
        .timeout(std::time::Duration::from_secs(20))
        .header("accept", "application/json")
        .header("content-type", "application/x-www-form-urlencoded")
        .body(body)
        .send()
        .await
        .map_err(|_| CoreError::Upstream("Could not reach the OAuth 2 token URL.".into()))?;
    let status = response.status();
    let body: Value = response
        .json()
        .await
        .map_err(|_| CoreError::Upstream("The OAuth 2 token URL returned something unreadable.".into()))?;
    if !status.is_success() {
        // Name the provider's reason but never echo the body: it can repeat what was sent.
        let reason = body["error_description"].as_str().or(body["error"].as_str()).unwrap_or("it refused the request");
        return Err(CoreError::Upstream(format!("The OAuth 2 token URL said: {reason}")));
    }
    let access_token = body["access_token"]
        .as_str()
        .filter(|token| !token.is_empty())
        .ok_or_else(|| CoreError::Upstream("The OAuth 2 token URL returned no access token.".into()))?
        .to_owned();
    Ok(Token {
        access_token,
        refresh_token: body["refresh_token"].as_str().filter(|token| !token.is_empty()).map(str::to_owned),
        expires_in: body["expires_in"].as_i64().or_else(|| body["expires_in"].as_str()?.parse().ok()),
    })
}

fn kind_of(id: &str) -> CoreResult<KindSpec> {
    credential_kinds::kind(id).ok_or_else(|| CoreError::Invalid(format!("`{id}` is not a kind of credential.")))
}

/// What a workflow writes before a slot to read its default.
const DEFAULT_PREFIX: &str = "default_";

/// The slots a connection of this kind can be the default for, besides those of its labels.
pub(crate) fn kind_slots(kind: &str, public: &Map<String, Value>) -> Vec<String> {
    match kind {
        "database" => {
            let engine = public.get("engine").and_then(Value::as_str).unwrap_or("postgres");
            vec!["database".to_owned(), engine.to_owned()]
        }
        "smtp" | "redis" | "kafka" | "mongodb" => vec![kind.to_owned()],
        _ => Vec::new(),
    }
}

/// Every taken slot and the name of its holder.
async fn default_holders<C: sea_orm::ConnectionTrait>(db: &C) -> CoreResult<Vec<(String, String)>> {
    let credentials = credential::Entity::find().all(db).await?.into_iter().map(|row| (row.name, row.labels_json));
    let variables = variable::Entity::find().all(db).await?.into_iter().map(|row| (row.name, row.labels_json));
    Ok(credentials
        .chain(variables)
        .flat_map(|(name, labels)| {
            Labels::parse(&labels).default_for.into_iter().map(move |slot| (slot, name.clone()))
        })
        .collect())
}

/// A slot has one holder, so whoever takes it takes it from the others.
async fn take_slots<C: sea_orm::ConnectionTrait>(db: &C, slots: &[String], keeper: Own) -> CoreResult<()> {
    if slots.is_empty() {
        return Ok(());
    }
    let release = |json: &str| {
        let mut labels = Labels::parse(json);
        let before = labels.default_for.len();
        labels.default_for.retain(|slot| !slots.contains(slot));
        (labels.default_for.len() != before).then(|| labels.to_json())
    };
    for row in credential::Entity::find().all(db).await? {
        if keeper != Own::Credential(row.id)
            && let Some(labels) = release(&row.labels_json)
        {
            let mut active = row.into_active_model();
            active.labels_json = Set(labels);
            active.update(db).await?;
        }
    }
    for row in variable::Entity::find().all(db).await? {
        if keeper != Own::Variable(row.id)
            && let Some(labels) = release(&row.labels_json)
        {
            let mut active = row.into_active_model();
            active.labels_json = Set(labels);
            active.update(db).await?;
        }
    }
    Ok(())
}

/// A connection's settings under the names the workflow nodes read, as JSON text.
fn connection_json(kind: &str, fields: &BTreeMap<String, String>) -> String {
    let mut out = Map::new();
    for (from, to) in [
        ("host", "host"),
        ("port", "port"),
        ("database", "database"),
        ("username", "user"),
        ("password", "password"),
        ("brokers", "brokers"),
        ("security", "security"),
        ("connection_string", "connectionString"),
    ] {
        if let Some(value) = fields.get(from).filter(|value| !value.is_empty()) {
            let value = match value.parse::<u64>() {
                Ok(number) if to == "port" || (kind == "redis" && to == "database") => Value::from(number),
                _ => Value::String(value.clone()),
            };
            out.insert(to.to_owned(), value);
        }
    }
    Value::Object(out).to_string()
}

/// A name a workflow can write after `$secrets.`.
pub fn clean_name(name: &str) -> CoreResult<String> {
    let name = name.trim();
    if name.starts_with(DEFAULT_PREFIX) {
        return Err(CoreError::Invalid(format!(
            "Names cannot start with `{DEFAULT_PREFIX}`: workflows use that for whatever is the default."
        )));
    }
    let valid = !name.is_empty()
        && name.len() <= 64
        && name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if valid {
        Ok(name.to_owned())
    } else {
        Err(CoreError::Invalid(
            "Names start with a letter and use only letters, digits and underscores, up to 64 characters, so a workflow can write `$secrets.name`."
                .into(),
        ))
    }
}

fn clean_description(description: Option<String>) -> Option<String> {
    description.map(|text| text.trim().to_owned()).filter(|text| !text.is_empty())
}

/// Check what was entered against the kind and split it into readable and secret parts. `old_*`
/// are what is stored already: an empty secret keeps its old value.
fn split_fields(
    spec: &KindSpec, entered: &BTreeMap<String, String>, old_public: &Map<String, Value>,
    old_secret: &Map<String, Value>,
) -> CoreResult<(Map<String, Value>, Map<String, Value>)> {
    if let Some(unknown) = entered.keys().find(|name| spec.field(name).is_none_or(|field| field.internal)) {
        return Err(CoreError::Invalid(format!("`{unknown}` is not a field of {}.", spec.label)));
    }
    let mut public = Map::new();
    let mut secret = Map::new();
    for field in spec.fields.iter() {
        let typed = entered.get(&field.name).map(|text| text.trim()).filter(|text| !text.is_empty());
        let keep = |map: &Map<String, Value>| {
            map.get(&field.name).and_then(Value::as_str).filter(|text| !text.is_empty()).map(str::to_owned)
        };
        let value = if field.internal {
            keep(old_public)
        } else if field.secret {
            // A secret is kept as typed apart from the edges; a space inside a password counts.
            entered
                .get(&field.name)
                .filter(|text| !text.trim().is_empty())
                .cloned()
                .or_else(|| keep(old_secret))
        } else {
            typed.map(str::to_owned).or_else(|| {
                // Editing keeps what was there; creating falls back to the default.
                keep(old_public).or_else(|| field.default.clone())
            })
        };
        let Some(value) = value else {
            if field.required {
                return Err(CoreError::Invalid(format!("{} is required.", field.label)));
            }
            continue;
        };
        check_value(field, &value, &spec.id)?;
        let value = Value::String(value);
        if field.secret {
            secret.insert(field.name.clone(), value);
        } else {
            public.insert(field.name.clone(), value);
        }
    }
    if spec.id == "database" {
        let engine = public.get("engine").and_then(Value::as_str).unwrap_or_default();
        if engine != "sqlite" && public.get("host").and_then(Value::as_str).is_none_or(str::is_empty) {
            return Err(CoreError::Invalid("Host is required for this engine.".into()));
        }
    }
    if spec.id == "oauth2"
        && public.get("grant").and_then(Value::as_str) == Some("refresh_token")
        && !secret.contains_key("refresh_token")
    {
        return Err(CoreError::Invalid("A refresh token is required for the refresh token grant.".into()));
    }
    Ok((public, secret))
}

fn check_value(field: &credential_kinds::FieldSpec, value: &str, kind: &str) -> CoreResult<()> {
    match field.kind {
        FieldType::Number => {
            if value.parse::<u16>().is_ok_and(|port| port > 0) {
                Ok(())
            } else {
                Err(CoreError::Invalid(format!("{} must be a number from 1 to 65535.", field.label)))
            }
        }
        FieldType::Url => match url::Url::parse(value) {
            Ok(url) if matches!(url.scheme(), "http" | "https") && url.host_str().is_some() => Ok(()),
            _ => Err(CoreError::Invalid(format!("{} must be an http or https address.", field.label))),
        },
        FieldType::Choice => {
            if field.options.iter().any(|option| option == value) {
                Ok(())
            } else {
                Err(CoreError::Invalid(format!(
                    "{} must be one of {} (in {kind}).",
                    field.label,
                    field.options.join(", ")
                )))
            }
        }
        FieldType::Text => {
            if value.len() > 8192 {
                Err(CoreError::TooLarge(format!("{} is too long.", field.label)))
            } else {
                Ok(())
            }
        }
    }
}

fn variable_response(row: variable::Model) -> VariableResponse {
    VariableResponse {
        id: row.id,
        name: row.name,
        value: (!row.secret).then_some(row.value),
        secret: row.secret,
        description: row.description,
        labels: Labels::parse(&row.labels_json),
        created_at: row.created_at.to_string(),
        updated_at: row.updated_at.to_string(),
    }
}

/// The connection URL for a database credential, with the user and password escaped.
fn database_url(fields: &BTreeMap<String, String>) -> Option<String> {
    let get = |name: &str| fields.get(name).map(String::as_str).filter(|text| !text.is_empty());
    let engine = get("engine")?;
    let database = get("database")?;
    if engine == "sqlite" {
        return Some(format!("sqlite://{database}"));
    }
    let scheme = if engine == "postgres" { "postgres" } else { engine };
    let default_port = if engine == "postgres" { 5432 } else { 3306 };
    let mut url = url::Url::parse(&format!("{scheme}://{}:{}", get("host")?, get("port").and_then(|p| p.parse().ok()).unwrap_or(default_port)))
        .ok()?;
    url.set_path(database);
    if let Some(user) = get("username") {
        url.set_username(user).ok()?;
    }
    if let Some(password) = get("password") {
        url.set_password(Some(password)).ok()?;
    }
    Some(url.to_string())
}

/// Blank every secret value out of a JSON value, wherever it sits inside a string.
pub fn redact_value(value: &mut Value, secrets: &[String]) {
    match value {
        Value::String(text) => {
            if let Some(clean) = redact_text(text, secrets) {
                *text = clean;
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|item| redact_value(item, secrets)),
        Value::Object(map) => map.values_mut().for_each(|item| redact_value(item, secrets)),
        _ => {}
    }
}

/// `text` with every secret blanked out, or `None` when it held none.
pub fn redact_text(text: &str, secrets: &[String]) -> Option<String> {
    let mut found = false;
    let mut out = text.to_owned();
    // Longest first, so a secret that contains another is blanked whole.
    let mut ordered = secrets.iter().filter(|secret| !secret.is_empty()).collect::<Vec<_>>();
    ordered.sort_by_key(|secret| std::cmp::Reverse(secret.len()));
    for secret in ordered {
        if out.contains(secret.as_str()) {
            out = out.replace(secret.as_str(), REDACTED);
            found = true;
        }
    }
    found.then_some(out)
}

/// What each definition declares, with what it is, for [`Secrets::resolve_for`].
pub fn declarations(definitions: &[Value]) -> Vec<Declared> {
    definitions
        .iter()
        .map(|definition| Declared { context: Context::of(definition), names: declared_secrets(definition) })
        .collect()
}

/// The secret names a workflow definition declares in `use.secrets`.
pub fn declared_secrets(definition: &Value) -> Vec<String> {
    definition
        .pointer("/use/secrets")
        .and_then(Value::as_array)
        .map(|names| names.iter().filter_map(Value::as_str).map(str::to_owned).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn entered(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs.iter().map(|(name, value)| ((*name).to_owned(), (*value).to_owned())).collect()
    }

    fn check(kind: &str, pairs: &[(&str, &str)]) -> CoreResult<(Map<String, Value>, Map<String, Value>)> {
        split_fields(&kind_of(kind).unwrap(), &entered(pairs), &Map::new(), &Map::new())
    }

    #[test]
    fn names_are_what_a_workflow_can_write() {
        assert!(clean_name("github_token").is_ok());
        assert!(clean_name(" Mail2 ").is_ok());
        for bad in ["", "1abc", "has space", "dash-name", "dot.name", &"a".repeat(65)] {
            assert!(clean_name(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn secret_fields_split_from_readable_ones_and_defaults_fill_in() {
        let (public, secret) = check("api_key", &[("key", "abc123")]).unwrap();
        assert_eq!(secret["key"], "abc123");
        assert_eq!(public["name"], "X-API-Key");
        assert_eq!(public["placement"], "header");
        assert!(!public.contains_key("key"));
    }

    #[test]
    fn each_kind_asks_for_what_it_needs() {
        assert!(check("bearer", &[]).unwrap_err().to_string().contains("Token is required"));
        assert!(check("basic", &[("username", "me")]).unwrap_err().to_string().contains("Password is required"));
        assert!(check("smtp", &[("host", "mail.example.com"), ("port", "99999")]).unwrap_err().to_string().contains("Port"));
        assert!(check("smtp", &[("host", "mail.example.com"), ("security", "ssl")]).unwrap_err().to_string().contains("one of"));
        assert!(check("oauth2", &[("token_url", "ftp://x"), ("client_id", "c")]).unwrap_err().to_string().contains("http"));
        assert!(check("database", &[("engine", "postgres"), ("database", "app")]).unwrap_err().to_string().contains("Host"));
        assert!(check("database", &[("engine", "sqlite"), ("database", "/tmp/a.db")]).is_ok());
        assert!(check("bearer", &[("token", "t"), ("bogus", "x")]).unwrap_err().to_string().contains("bogus"));
        assert!(check("oauth2", &[("token_url", "https://id.example.com/token"), ("client_id", "c"), ("grant", "refresh_token")])
            .unwrap_err()
            .to_string()
            .contains("refresh token"));
    }

    #[test]
    fn an_empty_secret_keeps_the_stored_one_and_a_typed_one_replaces_it() {
        let spec = kind_of("basic").unwrap();
        let old_secret = json!({ "password": "old" }).as_object().unwrap().clone();
        let old_public = json!({ "username": "me" }).as_object().unwrap().clone();
        let (_, kept) = split_fields(&spec, &entered(&[("username", "me")]), &old_public, &old_secret).unwrap();
        assert_eq!(kept["password"], "old");
        let (_, changed) =
            split_fields(&spec, &entered(&[("username", "me"), ("password", "new pass")]), &old_public, &old_secret).unwrap();
        assert_eq!(changed["password"], "new pass");
    }

    #[test]
    fn a_database_url_escapes_the_user_and_password() {
        let fields = entered(&[
            ("engine", "postgres"),
            ("host", "db.internal"),
            ("database", "app"),
            ("username", "me@corp"),
            ("password", "p@ss/word"),
        ]);
        let url = database_url(&fields).unwrap();
        assert_eq!(url, "postgres://me%40corp:p%40ss%2Fword@db.internal:5432/app");
        assert_eq!(database_url(&entered(&[("engine", "sqlite"), ("database", "/tmp/a.db")])).unwrap(), "sqlite:///tmp/a.db");
    }

    #[test]
    fn redaction_blanks_a_secret_wherever_it_hides() {
        let secrets = vec!["sk-live-123".to_owned(), "".to_owned()];
        let mut value = json!({
            "header": "Bearer sk-live-123",
            "list": ["x", "sk-live-123 and sk-live-123"],
            "number": 5,
            "nested": { "ok": "fine" }
        });
        redact_value(&mut value, &secrets);
        assert_eq!(
            value,
            json!({ "header": "Bearer ***", "list": ["x", "*** and ***"], "number": 5, "nested": { "ok": "fine" } })
        );
        assert_eq!(redact_text("nothing here", &secrets), None);
        // The longer secret goes first so the shorter one inside it cannot leave a stub.
        let overlapping = vec!["abc".to_owned(), "abcdef".to_owned()];
        assert_eq!(redact_text("x abcdef y", &overlapping).unwrap(), "x *** y");
    }

    #[test]
    fn declared_secrets_are_read_from_the_definition() {
        let definition = json!({ "use": { "secrets": ["a", "b"] } });
        assert_eq!(declared_secrets(&definition), ["a", "b"]);
        assert!(declared_secrets(&json!({})).is_empty());
    }

    #[test]
    fn a_token_is_renewed_when_missing_or_nearly_expired() {
        let secret = |token: &str| json!({ "access_token": token }).as_object().unwrap().clone();
        let public = |at: Option<i64>| match at {
            Some(at) => json!({ "expires_at": at.to_string() }).as_object().unwrap().clone(),
            None => Map::new(),
        };
        assert!(oauth2_needs_renewal(&public(None), &secret(""), 1000));
        assert!(!oauth2_needs_renewal(&public(None), &secret("pasted"), 1000));
        assert!(!oauth2_needs_renewal(&public(Some(2000)), &secret("t"), 1000));
        assert!(oauth2_needs_renewal(&public(Some(1050)), &secret("t"), 1000));
        assert!(oauth2_needs_renewal(&public(Some(900)), &secret("t"), 1000));
    }
}
