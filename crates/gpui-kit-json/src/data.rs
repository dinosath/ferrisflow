//! Where a page's data comes from.

use crate::{Mapping, ScopeSet, Text, WorkflowRef, binding::walk};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Arc;

/// What fills a data source.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
#[non_exhaustive]
pub enum SourceKind {
    /// The output of a workflow.
    Workflow {
        workflow: WorkflowRef,
        #[serde(default, skip_serializing_if = "Mapping::is_empty")]
        input: Mapping,
    },
    /// The entries of a collection the host knows by name.
    Collection { collection: Text },
    /// Data written in the page.
    Static { value: Value },
}

/// A named set of data on a page. It loads when the page opens, and again when a value its input
/// reads changes or an action refreshes it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DataSourceSpec {
    /// The name expressions use: `{{ data.<id> }}`.
    pub id: Text,
    #[serde(flatten)]
    pub kind: SourceKind,
    /// The part of the output to keep, such as `items`. All of it when empty.
    #[serde(default, skip_serializing_if = "str::is_empty")]
    pub select: Text,
}

impl DataSourceSpec {
    /// The scopes its input reads: when one of these changes, it has to load again.
    pub fn input_scopes(&self) -> ScopeSet {
        match &self.kind {
            SourceKind::Workflow { input, .. } => input.scopes(),
            _ => ScopeSet::default(),
        }
    }

    /// Takes the selected part out of what was loaded. Output that is already a list is kept whole.
    pub fn select(&self, output: Value) -> Result<Value, String> {
        if self.select.is_empty() {
            return Ok(output);
        }
        walk(&output, &crate::binding::split_path(&self.select))
            .or_else(|| output.is_array().then_some(&output))
            .cloned()
            .ok_or_else(|| format!("The result has nothing at “{}”.", self.select))
    }
}

/// How far a data source is.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum LoadState {
    /// Nothing has asked for it yet.
    #[default]
    Idle,
    /// Loading. Earlier data, if there is any, stays on screen.
    Loading,
    Ready,
    Failed(Text),
}

/// A data source's data and state. `revision` grows with every change of the data, so what is
/// computed from it can be kept until then.
#[derive(Clone, Debug, Default)]
pub struct LoadedSource {
    pub state: LoadState,
    pub value: Option<Arc<Value>>,
    pub revision: u64,
    /// Counts requests, so a slow answer cannot replace a newer one.
    request: u64,
}

impl LoadedSource {
    /// Notes that a request started, and returns its number.
    pub fn begin(&mut self) -> u64 {
        self.request += 1;
        self.state = LoadState::Loading;
        self.request
    }

    /// Takes the answer of request `number`. Returns whether it was still wanted.
    pub fn finish(&mut self, number: u64, result: Result<Value, String>) -> bool {
        if number != self.request {
            return false;
        }
        match result {
            Ok(value) => {
                self.value = Some(Arc::new(value));
                self.revision += 1;
                self.state = LoadState::Ready;
            }
            Err(message) => self.state = LoadState::Failed(message.into()),
        }
        true
    }

    pub fn is_loading(&self) -> bool {
        self.state == LoadState::Loading
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_source_keeps_the_selected_part() {
        let source: DataSourceSpec = serde_json::from_value(json!({
            "id": "books", "type": "workflow", "workflow": { "name": "list" }, "select": "result.items",
        }))
        .unwrap();
        assert_eq!(source.select(json!({ "result": { "items": [1] } })).unwrap(), json!([1]));
        assert_eq!(source.select(json!([1, 2])).unwrap(), json!([1, 2]));
        assert!(source.select(json!({ "result": {} })).unwrap_err().contains("result.items"));
    }

    #[test]
    fn a_late_answer_does_not_replace_a_newer_one() {
        let mut source = LoadedSource::default();
        let (first, second) = (source.begin(), source.begin());
        assert!(source.finish(second, Ok(json!("new"))));
        assert!(!source.finish(first, Ok(json!("old"))));
        assert_eq!(source.value.as_deref(), Some(&json!("new")));
        assert_eq!(source.revision, 1);
    }

    #[test]
    fn a_failed_refresh_keeps_the_data() {
        let mut source = LoadedSource::default();
        let request = source.begin();
        source.finish(request, Ok(json!([1])));
        let request = source.begin();
        source.finish(request, Err("offline".into()));
        assert_eq!(source.state, LoadState::Failed("offline".into()));
        assert_eq!(source.value.as_deref(), Some(&json!([1])));
        assert_eq!(source.revision, 1);
    }
}
