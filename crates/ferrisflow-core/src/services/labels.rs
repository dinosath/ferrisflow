//! What tells connections and variables apart: tags, MIME types and schemas, and which one is
//! the default. A default slot (`sqlite`, `database`, `image_png`) has one holder at a time.

use crate::{CoreError, CoreResult};
use serde::{Deserialize, Serialize};

/// The labels of a connection or variable.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
pub struct Labels {
    pub tags: Vec<String>,
    pub mime_types: Vec<String>,
    pub schemas: Vec<String>,
    /// The slots this one is the default for, as a workflow writes them after `default_`.
    pub default_for: Vec<String>,
}

/// A label as it reads inside a secret name: `image/png` is `image_png`.
pub fn slot(label: &str) -> String {
    label.trim().chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).collect()
}

fn tidy(list: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for item in list {
        let item = item.trim().to_owned();
        if !item.is_empty() && !out.iter().any(|kept| kept.eq_ignore_ascii_case(&item)) {
            out.push(item);
        }
    }
    out
}

impl Labels {
    pub fn parse(json: &str) -> Self {
        serde_json::from_str(json).unwrap_or_default()
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{}".to_owned())
    }

    /// Trimmed, without repeats, and only claiming slots it can fill: those of its kind
    /// (`own`) and those of its own labels.
    pub fn checked(self, own: &[String]) -> CoreResult<Self> {
        let mut labels = Self {
            tags: tidy(self.tags),
            mime_types: tidy(self.mime_types),
            schemas: tidy(self.schemas),
            default_for: tidy(self.default_for),
        };
        labels.default_for = tidy(labels.default_for.iter().map(|name| slot(name)).collect());
        let allowed: Vec<String> = own
            .iter()
            .cloned()
            .chain(labels.tags.iter().chain(&labels.mime_types).chain(&labels.schemas).map(|label| slot(label)))
            .collect();
        if let Some(unknown) = labels.default_for.iter().find(|name| !allowed.contains(name)) {
            return Err(CoreError::Invalid(if allowed.is_empty() {
                format!("Add a tag, MIME type or schema before making this the default for `{unknown}`.")
            } else {
                format!("This can be the default for {}, not for `{unknown}`.", allowed.join(", "))
            }));
        }
        Ok(labels)
    }
}
