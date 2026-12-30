//! Preferences kept on this device: small key/value settings such as the sidebar width.
//!
//! Only keys under `ui.` can be written here, so the auth and setup settings stay out of reach.

use crate::{Core, CoreError, CoreResult, models::app_setting};
use sea_orm::{ActiveModelTrait, EntityTrait, IntoActiveModel, Set};

/// The prefix every preference key must carry.
const PREFIX: &str = "ui.";
/// The longest key a preference may have.
const MAX_KEY: usize = 64;
/// The largest value a preference may hold. The layout of a table with many columns takes a few kilobytes.
const MAX_VALUE: usize = 8 * 1024;

fn check_key(key: &str) -> CoreResult<()> {
    if key.starts_with(PREFIX) && key.len() <= MAX_KEY && key.len() > PREFIX.len() {
        Ok(())
    } else {
        Err(CoreError::Invalid(format!("preference keys start with `{PREFIX}` and are at most {MAX_KEY} characters")))
    }
}

fn check_value(value: &str) -> CoreResult<()> {
    if value.len() <= MAX_VALUE {
        Ok(())
    } else {
        Err(CoreError::TooLarge(format!("preference values are at most {MAX_VALUE} bytes")))
    }
}

pub struct Preferences<'a> {
    core: &'a Core,
}

impl<'a> Preferences<'a> {
    pub(super) fn new(core: &'a Core) -> Self {
        Self { core }
    }

    /// The stored value of a preference, or `None` when it has never been set.
    pub async fn get(&self, key: &str) -> CoreResult<Option<String>> {
        check_key(key)?;
        Ok(app_setting::Entity::find_by_id(key.to_owned()).one(&self.core.db).await?.map(|row| row.value))
    }

    /// Stores a preference, replacing any earlier value.
    pub async fn set(&self, key: &str, value: &str) -> CoreResult<()> {
        check_key(key)?;
        check_value(value)?;
        match app_setting::Entity::find_by_id(key.to_owned()).one(&self.core.db).await? {
            Some(row) => {
                let mut active = row.into_active_model();
                active.value = Set(value.to_owned());
                active.update(&self.core.db).await?;
            }
            None => {
                app_setting::ActiveModel { key: Set(key.to_owned()), value: Set(value.to_owned()) }
                    .insert(&self.core.db)
                    .await?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{check_key, check_value};

    #[test]
    fn only_ui_keys_are_accepted() {
        assert!(check_key("ui.sidebar.width").is_ok());
        assert!(check_key("auth.admin_password").is_err());
        assert!(check_key("ui.").is_err());
        assert!(check_key(&format!("ui.{}", "x".repeat(80))).is_err());
    }

    #[test]
    fn a_value_has_room_for_the_layout_of_a_wide_table_and_no_more() {
        assert!(check_value(&"x".repeat(8 * 1024)).is_ok());
        assert!(check_value(&"x".repeat(8 * 1024 + 1)).is_err());
    }
}
