//! User accounts: listing, reading, creating, updating and removing.
//!
//! The REST server exposes these under `/api/users`. Passwords are stored only as Argon2 hashes
//! and never leave this service.

use crate::{Core, CoreError, CoreResult, models::user};
use sea_orm::{ActiveModelTrait, EntityTrait, IntoActiveModel, QueryOrder, Set};
use serde::{Deserialize, Serialize};

const USERNAME_MAX: usize = 128;
const DISPLAY_NAME_MAX: usize = 256;
const EMAIL_MAX: usize = 320;
const PASSWORD_MIN: usize = 12;

/// What a person fills in to create or change an account.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct UserInput {
    pub username: String,
    #[serde(default)]
    pub email: Option<String>,
    pub display_name: String,
    /// Left out when updating, the password stays as it is.
    #[serde(default)]
    pub password: Option<String>,
}

/// An account as shown to clients: never the password or its hash.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct UserResponse {
    pub id: i32,
    pub username: String,
    pub email: Option<String>,
    pub display_name: String,
    pub created_at: chrono::NaiveDateTime,
    pub updated_at: chrono::NaiveDateTime,
}

impl From<user::Model> for UserResponse {
    fn from(model: user::Model) -> Self {
        Self {
            id: model.id,
            username: model.username,
            email: model.email,
            display_name: model.display_name,
            created_at: model.created_at,
            updated_at: model.updated_at,
        }
    }
}

/// An Argon2 hash of `password` with a fresh random salt.
pub fn hash_password(password: &str) -> String {
    use argon2::password_hash::{PasswordHasher, SaltString};

    let salt_bytes: [u8; 16] = rand::random();
    let salt = SaltString::encode_b64(&salt_bytes).expect("encode random password salt");
    argon2::Argon2::default().hash_password(password.as_bytes(), &salt).expect("hash user password").to_string()
}

/// Trimmed and checked input: username, email, display name and the new password if there is one.
struct Checked {
    username: String,
    email: Option<String>,
    display_name: String,
    password: Option<String>,
}

fn validate(input: UserInput) -> CoreResult<Checked> {
    let username = input.username.trim().to_owned();
    let display_name = input.display_name.trim().to_owned();
    let email = input.email.map(|value| value.trim().to_owned()).filter(|value| !value.is_empty());
    let password = input.password.filter(|value| !value.is_empty());
    if username.is_empty() || username.len() > USERNAME_MAX {
        return Err(CoreError::Invalid(format!("username must contain 1 to {USERNAME_MAX} characters")));
    }
    if display_name.is_empty() || display_name.len() > DISPLAY_NAME_MAX {
        return Err(CoreError::Invalid(format!("display_name must contain 1 to {DISPLAY_NAME_MAX} characters")));
    }
    if email.as_ref().is_some_and(|value| value.len() > EMAIL_MAX) {
        return Err(CoreError::Invalid(format!("email must be at most {EMAIL_MAX} characters")));
    }
    if password.as_ref().is_some_and(|value| value.len() < PASSWORD_MIN) {
        return Err(CoreError::Invalid(format!("password must contain at least {PASSWORD_MIN} characters")));
    }
    Ok(Checked { username, email, display_name, password })
}

/// A unique-constraint failure means the username is taken; anything else is not the caller's doing.
fn storage_error(error: sea_orm::DbErr) -> CoreError {
    let detail = error.to_string();
    let normalized = detail.to_ascii_lowercase();
    if normalized.contains("unique") || normalized.contains("duplicate") {
        return CoreError::Conflict("username already exists".to_owned());
    }
    tracing::error!(error = %detail, "user database operation failed");
    CoreError::Internal("user operation failed".to_owned())
}

fn not_found() -> CoreError {
    CoreError::NotFound("user not found".to_owned())
}

pub struct Users<'a> {
    core: &'a Core,
}

impl<'a> Users<'a> {
    pub(super) fn new(core: &'a Core) -> Self {
        Self { core }
    }

    pub async fn list(&self) -> CoreResult<Vec<UserResponse>> {
        let users =
            user::Entity::find().order_by_asc(user::Column::Id).all(&self.core.db).await.map_err(storage_error)?;
        Ok(users.into_iter().map(Into::into).collect())
    }

    pub async fn get(&self, id: i32) -> CoreResult<UserResponse> {
        user::Entity::find_by_id(id)
            .one(&self.core.db)
            .await
            .map_err(storage_error)?
            .map(Into::into)
            .ok_or_else(not_found)
    }

    pub async fn create(&self, input: UserInput) -> CoreResult<UserResponse> {
        let checked = validate(input)?;
        let now = chrono::Utc::now().naive_utc();
        let active = user::ActiveModel {
            username: Set(checked.username),
            email: Set(checked.email),
            display_name: Set(checked.display_name),
            password_hash: Set(checked.password.map(|password| hash_password(&password))),
            created_at: Set(now),
            updated_at: Set(now),
            ..Default::default()
        };
        Ok(active.insert(&self.core.db).await.map_err(storage_error)?.into())
    }

    pub async fn update(&self, id: i32, input: UserInput) -> CoreResult<UserResponse> {
        let checked = validate(input)?;
        let existing =
            user::Entity::find_by_id(id).one(&self.core.db).await.map_err(storage_error)?.ok_or_else(not_found)?;
        let mut active = existing.into_active_model();
        active.username = Set(checked.username);
        active.email = Set(checked.email);
        active.display_name = Set(checked.display_name);
        if let Some(password) = checked.password {
            active.password_hash = Set(Some(hash_password(&password)));
        }
        active.updated_at = Set(chrono::Utc::now().naive_utc());
        Ok(active.update(&self.core.db).await.map_err(storage_error)?.into())
    }

    pub async fn delete(&self, id: i32) -> CoreResult<()> {
        let existing =
            user::Entity::find_by_id(id).one(&self.core.db).await.map_err(storage_error)?.ok_or_else(not_found)?;
        existing.into_active_model().delete(&self.core.db).await.map_err(storage_error)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(username: &str, display_name: &str) -> UserInput {
        UserInput { username: username.into(), email: None, display_name: display_name.into(), password: None }
    }

    fn message(result: CoreResult<Checked>) -> String {
        match result {
            Err(CoreError::Invalid(message)) => message,
            _ => panic!("expected an Invalid error"),
        }
    }

    #[test]
    fn names_are_trimmed_and_blank_ones_refused() {
        let checked = validate(input("  ada ", " Ada Lovelace ")).ok().unwrap();
        assert_eq!((checked.username.as_str(), checked.display_name.as_str()), ("ada", "Ada Lovelace"));
        assert!(message(validate(input("   ", "Ada"))).starts_with("username"));
        assert!(message(validate(input("ada", ""))).starts_with("display_name"));
        assert!(message(validate(input(&"a".repeat(129), "Ada"))).starts_with("username"));
    }

    #[test]
    fn a_blank_email_is_no_email_and_a_short_password_is_refused() {
        let mut blank = input("ada", "Ada");
        blank.email = Some("  ".into());
        blank.password = Some(String::new());
        let checked = validate(blank).ok().unwrap();
        assert_eq!((checked.email, checked.password), (None, None));

        let mut short = input("ada", "Ada");
        short.password = Some("too short".into());
        assert!(message(validate(short)).starts_with("password"));
    }

    #[test]
    fn hashes_are_salted_and_verify() {
        use argon2::{PasswordHash, PasswordVerifier};
        let (first, second) = (hash_password("correct horse battery"), hash_password("correct horse battery"));
        assert_ne!(first, second, "each hash needs its own salt");
        let parsed = PasswordHash::new(&first).unwrap();
        assert!(argon2::Argon2::default().verify_password(b"correct horse battery", &parsed).is_ok());
        assert!(argon2::Argon2::default().verify_password(b"wrong", &parsed).is_err());
    }
}
