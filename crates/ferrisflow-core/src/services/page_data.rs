//! Data for typed pages: the output of the workflow or collection behind each data source.
//!
//! The caller names a stored page and one of its sources, never a workflow. The workflow and how its
//! input is made come from the page as it is stored, so someone who may only read a page cannot run
//! anything its author did not put there. Loading is not recorded: a dashboard would push the real
//! runs out of the history.

use super::workflows::{ExecuteRequest, RestCall, RunMode};
use crate::{
    Core, CoreError, CoreResult,
    models::workflow::{self, Column, Entity},
};
use gpui_kit_json::{ActionRef, DataSourceSpec, PageDocument, Scopes, SourceKind, WorkflowRef};
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder};
use semver::{Version, VersionReq};
use serde::Serialize;
use serde_json::{Map, Value, json};

/// Where a page is stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PageAddress {
    /// A page someone made, by its record id.
    Stored(i32),
    /// A page a plugin brings.
    Plugin { uid: String, page: String },
}

/// What a page or an editor needs to know about a workflow to use it, without its definition.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowSummary {
    pub id: i32,
    /// The name people gave it.
    pub title: String,
    pub description: Option<String>,
    pub namespace: String,
    pub name: String,
    pub version: String,
    /// The plugin that owns it.
    pub plugin: Option<String>,
    /// Whether pages may load data from it.
    pub loads: bool,
    /// The JSON schema of its input, when it has one.
    pub input_schema: Option<Value>,
}

fn metadata(definition: &Value) -> &Value {
    &definition["document"]["metadata"]
}

/// The path a workflow answers with `GET`, if it does.
pub(super) fn get_route(definition: &Value) -> Option<&str> {
    let route = &metadata(definition)["rest_api"];
    let reads = route["enabled"] == true && route["method"].as_str().is_some_and(|m| m.eq_ignore_ascii_case("GET"));
    route["path"].as_str().filter(|_| reads)
}

/// Whether a page may load data from a workflow: it says it may run in views, or it answers a `GET`.
/// One that asks for a permission does not, because nothing here could check it.
fn may_load(definition: &Value) -> bool {
    let metadata = metadata(definition);
    let exposed = metadata["exposedTo"].as_array().is_some_and(|places| places.iter().any(|place| place == "view"));
    metadata.get("permission").is_none() && (exposed || get_route(definition).is_some())
}

fn summary(row: workflow::Model) -> Option<WorkflowSummary> {
    let definition: Value = serde_json::from_str(&row.definition_json).ok()?;
    let document = &definition["document"];
    let text = |key: &str| document[key].as_str().unwrap_or_default().to_owned();
    let input_schema = definition
        .pointer("/input/schema/document")
        .or_else(|| metadata(&definition)["ui"].get("input_schema"))
        .filter(|schema| schema["properties"].as_object().is_some_and(|properties| !properties.is_empty()))
        .cloned();
    Some(WorkflowSummary {
        id: row.id,
        title: row.name,
        description: row.description,
        namespace: text("namespace"),
        name: text("name"),
        version: text("version"),
        plugin: metadata(&definition)["ferrisflow"]["plugin"].as_str().map(str::to_owned),
        loads: may_load(&definition),
        input_schema,
    })
}

/// A saved workflow a page refers to.
pub(super) struct Found {
    row: workflow::Model,
    pub definition: Value,
}

pub struct PageData<'a> {
    core: &'a Core,
}

impl<'a> PageData<'a> {
    pub(super) fn new(core: &'a Core) -> Self {
        Self { core }
    }

    /// Every active workflow, by name, without definitions.
    pub async fn workflows(&self) -> CoreResult<Vec<WorkflowSummary>> {
        Ok(self.active().await?.into_iter().filter_map(summary).collect())
    }

    async fn active(&self) -> CoreResult<Vec<workflow::Model>> {
        Ok(Entity::find()
            .filter(Column::Active.eq(true))
            .order_by_asc(Column::Name)
            .order_by_asc(Column::Id)
            .all(&self.core.db)
            .await?)
    }

    /// The stored page at an address, as JSON.
    pub(super) async fn document(&self, address: &PageAddress) -> CoreResult<Value> {
        match address {
            PageAddress::Stored(id) => self.core.content_views().record(*id).await,
            PageAddress::Plugin { uid, page } => {
                let plugin = self.core.plugins().get(uid).await?;
                let pages = plugin.manifest["pages"].as_array().filter(|_| plugin.enabled);
                pages
                    .into_iter()
                    .flatten()
                    .find(|item| item["id"].as_str() == Some(page))
                    .cloned()
                    .ok_or_else(|| CoreError::NotFound("Page not found".to_owned()))
            }
        }
    }

    /// Loads one data source of a page for someone who is signed in. `context` holds the page's
    /// `params` and `state`. Answers with `success`, `output` and `error`.
    pub async fn load(&self, address: &PageAddress, source: &str, context: &Value) -> CoreResult<Value> {
        let source = source_of(self.document(address).await?, source)?;
        match &source.kind {
            SourceKind::Workflow { workflow, .. } => {
                let found = self.find(workflow).await?;
                self.run(found, input_of(&source, context)).await
            }
            SourceKind::Collection { collection } => {
                match self.core.workflows().find_rest_route("GET", &collection_path(collection)?).await {
                    Ok(route) => self.run_route(route.workflow, collection).await,
                    // Types made by hand have no workflows of their own.
                    Err(CoreError::NotFound(_)) => {
                        let path = format!("/api/content/{collection}");
                        let call =
                            RestCall { method: "GET".into(), path, query: None, headers: Map::new(), body: Value::Null };
                        let run = self.core.workflows().call_rest(call).await?;
                        Ok(json!({ "success": run["success"], "output": run["output"], "error": run["error"] }))
                    }
                    Err(error) => Err(error),
                }
            }
            SourceKind::Static { value } => Ok(json!({ "success": true, "output": value })),
            _ => Err(CoreError::Invalid("This kind of data source cannot be loaded".to_owned())),
        }
    }

    /// The newest active version of a workflow that a page may load data from.
    pub(super) async fn find(&self, reference: &WorkflowRef) -> CoreResult<Found> {
        newest(&self.active().await?, reference, true)
    }

    pub(super) async fn run(&self, found: Found, input: Value) -> CoreResult<Value> {
        let request = ExecuteRequest {
            definition_json: found.row.definition_json,
            input: Some(input),
            workflow_id: Some(found.row.id),
            workflow_name: Some(found.row.name),
        };
        self.core.workflows().run_as(request, RunMode::Unrecorded).await
    }

    /// Runs the workflow that lists a collection, with the request its route would get.
    pub(super) async fn run_route(&self, row: workflow::Model, collection: &str) -> CoreResult<Value> {
        let input = json!({ "request": {
            "method": "GET", "path": collection_path(collection)?, "params": {}, "query": null, "headers": {}, "body": null,
        }});
        self.run(Found { row, definition: Value::Null }, input).await
    }

    /// Checks the workflows a page refers to, so a page cannot be saved with one that is not there.
    pub(super) async fn validate(&self, doc: &Value) -> CoreResult<()> {
        let page = PageDocument::from_json(doc.clone()).map_err(|error| CoreError::Invalid(error.to_string()))?;
        let rows = self.active().await?;
        for source in &page.data {
            if let SourceKind::Workflow { workflow, .. } = &source.kind {
                newest(&rows, workflow, true)
                    .map_err(|error| CoreError::Unprocessable(format!("Data source “{}”: {error}", source.id)))?;
            }
        }
        let mut problem = None;
        page.walk(&mut |node| {
            for (_, action) in node.kind.actions() {
                if let ActionRef::Workflow { workflow, .. } = action {
                    if let (Err(error), None) = (newest(&rows, workflow, false), &problem) {
                        problem = Some(CoreError::Unprocessable(format!("{}: {error}", node.title())));
                    }
                }
            }
        });
        problem.map_or(Ok(()), Err)
    }
}

/// One data source of a stored page.
pub(super) fn source_of(doc: Value, source: &str) -> CoreResult<DataSourceSpec> {
    if !PageDocument::is_page(&doc) {
        return Err(CoreError::NotFound("The page has no such data source".to_owned()));
    }
    let page = PageDocument::from_json(doc).map_err(|error| CoreError::Unprocessable(error.to_string()))?;
    page.source(source).cloned().ok_or_else(|| CoreError::NotFound("The page has no such data source".to_owned()))
}

/// The input of a source's workflow. Only the page's parameters and state can be used in it.
pub(super) fn input_of(source: &DataSourceSpec, context: &Value) -> Value {
    let SourceKind::Workflow { input, .. } = &source.kind else { return json!({}) };
    if input.is_empty() {
        return json!({});
    }
    let scopes = Scopes { params: context["params"].as_object(), state: context["state"].as_object(), ..Default::default() };
    input.resolve(&scopes)
}

/// Where a content type's entries are listed. The name goes into a path, so it has to be a plain one.
pub(super) fn collection_path(collection: &str) -> CoreResult<String> {
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.');
    if collection.is_empty() || collection.starts_with('.') || !collection.chars().all(plain) {
        return Err(CoreError::Invalid(format!("“{collection}” is not a content type")));
    }
    Ok(format!("/api/collections/{collection}"))
}

fn newest(rows: &[workflow::Model], reference: &WorkflowRef, for_loading: bool) -> CoreResult<Found> {
    let range = if reference.version.is_empty() { "*" } else { &*reference.version };
    let requirement = VersionReq::parse(range)
        .map_err(|error| CoreError::Invalid(format!("invalid workflow version range: {error}")))?;
    let found = rows
        .iter()
        .filter_map(|row| {
            let definition: Value = serde_json::from_str(&row.definition_json).ok()?;
            let document = &definition["document"];
            let version = Version::parse(document["version"].as_str()?).ok()?;
            let named = document["name"].as_str() == Some(&*reference.name)
                && document["namespace"].as_str() == Some(&*reference.namespace);
            (named && requirement.matches(&version)).then_some((version, row, definition))
        })
        .max_by(|(a, ..), (b, ..)| a.cmp(b));
    let Some((_, row, definition)) = found else {
        return Err(CoreError::NotFound(format!("There is no active workflow “{}”.", reference.name)));
    };
    if for_loading && !may_load(&definition) {
        return Err(CoreError::Forbidden(format!("The workflow “{}” is not available to pages.", reference.name)));
    }
    Ok(Found { row: row.clone(), definition })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: i32, name: &str, version: &str, metadata: Value) -> workflow::Model {
        let definition = json!({ "document": { "namespace": "shop", "name": name, "version": version, "metadata": metadata } });
        workflow::Model {
            id,
            created_at: Default::default(),
            last_updated: Default::default(),
            active: true,
            definition_json: definition.to_string(),
            description: None,
            name: name.to_owned(),
            version: 1,
        }
    }

    fn reference(name: &str, version: &str) -> WorkflowRef {
        serde_json::from_value(json!({ "namespace": "shop", "name": name, "version": version })).unwrap()
    }

    #[test]
    fn a_page_gets_the_newest_version_in_its_range() {
        let view = json!({ "exposedTo": ["view"] });
        let rows = [row(1, "list", "1.2.0", view.clone()), row(2, "list", "1.10.0", view.clone()), row(3, "list", "2.0.0", view)];
        let id = |range: &str| newest(&rows, &reference("list", range), true).map(|found| found.row.id);
        assert_eq!(id("").unwrap(), 3);
        assert_eq!(id("^1").unwrap(), 2);
        assert!(matches!(id("^3"), Err(CoreError::NotFound(_))));
        assert!(matches!(id("one"), Err(CoreError::Invalid(_))));
    }

    #[test]
    fn data_comes_only_from_workflows_that_are_open_to_pages() {
        let route = |method: &str| json!({ "rest_api": { "enabled": true, "method": method, "path": "/api/x" } });
        assert!(may_load(&json!({ "document": { "metadata": { "exposedTo": ["view"] } } })));
        assert!(may_load(&json!({ "document": { "metadata": route("get") } })));
        assert!(!may_load(&json!({ "document": { "metadata": route("POST") } })));
        assert!(!may_load(&json!({ "document": { "metadata": {} } })));
        assert!(!may_load(&json!({ "document": { "metadata": { "exposedTo": ["view"], "permission": "admin" } } })));
        let rows = [row(1, "wipe", "1.0.0", json!({}))];
        assert!(matches!(newest(&rows, &reference("wipe", ""), true), Err(CoreError::Forbidden(_))));
        assert!(newest(&rows, &reference("wipe", ""), false).is_ok(), "a button may still run it");
    }

    #[test]
    fn collection_names_stay_one_part_of_the_path() {
        assert_eq!(collection_path("library_book").unwrap(), "/api/collections/library_book");
        for name in ["", "a/b", "..", "a?b", "a%2fb"] {
            assert!(collection_path(name).is_err(), "{name}");
        }
    }
}
