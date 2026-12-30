//! Public content: what someone may read without signing in.
//!
//! Everything is private unless it says `"visibility": "public"`. A plugin says so in its manifest,
//! for itself or for one page or view; a stored page says so in its document; a workflow says so in
//! `document.metadata`. The choice an administrator makes for a plugin wins over its manifest.
//!
//! This is the only code that answers a visitor. It never writes, and it returns `None` for anything
//! that is not public, so a caller cannot tell private content from content that does not exist.

use super::{
    page_data::{PageAddress, collection_path, get_route, input_of, source_of},
    plugins::MenuItem,
    workflows::{ExecuteRequest, RestCall, RunMode},
};
use crate::{
    Core, CoreError, CoreResult,
    models::{content_type, plugin, workflow},
};
use gpui_kit_json::{PageDocument, SourceKind, WidgetRegistry};
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

/// The parts of a view's config that change or export records. Visitors do not get them.
const EDITING_CONFIG: [&str; 7] =
    ["createAction", "actions", "rowActions", "rowAction", "dataTransfer", "entriesTable", "exportPlugin"];

/// What a visitor sees when public content cannot be loaded. The reason may name internals.
const FAILED: &str = "This content could not be loaded.";

/// Whether something may be read without signing in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Visibility {
    Public,
    Private,
}

impl Visibility {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Private => "private",
        }
    }

    /// Reads `public` or `private`.
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "public" => Some(Self::Public),
            "private" => Some(Self::Private),
            _ => None,
        }
    }

    /// The `visibility` that `value` declares. A value that is not understood counts as private.
    pub(crate) fn declared(value: &Value) -> Option<Self> {
        value
            .get("visibility")
            .filter(|visibility| !visibility.is_null())
            .map(|visibility| visibility.as_str().and_then(Self::parse).unwrap_or(Self::Private))
    }

    /// The visibility a plugin manifest declares, at its top level or in its `plugin` section.
    pub(crate) fn of_manifest(manifest: &Value) -> Self {
        Self::declared(manifest)
            .or_else(|| manifest.get("plugin").and_then(Self::declared))
            .unwrap_or(Self::Private)
    }

    /// Checks an optional `visibility` in `value`; `what` names it in the message.
    pub(crate) fn validate(value: &Value, what: &str) -> CoreResult<()> {
        match value.get("visibility") {
            None | Some(Value::Null) => Ok(()),
            Some(Value::String(text)) if Self::parse(text).is_some() => Ok(()),
            Some(_) => Err(CoreError::Invalid(format!("{what} visibility must be 'public' or 'private'"))),
        }
    }
}

/// What a plugin allows for the things it owns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PluginAccess {
    /// Nothing is public, whatever its parts declare: it is off, or an administrator made it private.
    Closed,
    /// Its parts have this visibility unless they declare their own.
    Default(Visibility),
}

impl PluginAccess {
    fn of(row: &plugin::Model, manifest: &Value) -> Self {
        let chosen = row.visibility.as_deref().map(|text| Visibility::parse(text).unwrap_or(Visibility::Private));
        match chosen {
            _ if !row.enabled => Self::Closed,
            Some(Visibility::Private) => Self::Closed,
            Some(Visibility::Public) => Self::Default(Visibility::Public),
            None => Self::Default(Visibility::of_manifest(manifest)),
        }
    }

    fn allows(self, part: &Value) -> bool {
        match self {
            Self::Closed => false,
            Self::Default(visibility) => Visibility::declared(part).unwrap_or(visibility) == Visibility::Public,
        }
    }
}

/// A stored page in the list of public content.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicPage {
    pub record_id: i32,
    pub id: String,
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub source: String,
}

/// A workflow in the list of public content.
#[derive(Clone, Debug, Serialize)]
pub struct PublicWorkflow {
    pub id: i32,
    pub name: String,
    pub description: Option<String>,
}

/// Everything a visitor can open.
#[derive(Clone, Debug, Default, Serialize)]
pub struct PublicContent {
    pub menu_items: Vec<MenuItem>,
    pub pages: Vec<PublicPage>,
    pub workflows: Vec<PublicWorkflow>,
}

/// The public pages and views of one plugin.
struct PublicParts {
    pages: Vec<Value>,
    views: Vec<Value>,
}

fn parse(text: &str) -> CoreResult<Value> {
    serde_json::from_str(text).map_err(|error| CoreError::Internal(error.to_string()))
}

fn items<'a>(manifest: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    manifest.get(key).and_then(Value::as_array).into_iter().flatten()
}

fn id_of(value: &Value) -> Option<&str> {
    value.get("id").and_then(Value::as_str)
}

fn public_parts(access: PluginAccess, manifest: &Value) -> PublicParts {
    let pages: Vec<Value> = items(manifest, "pages").filter(|page| access.allows(page)).cloned().collect();
    // A public page is no use without its view, so it brings the view along.
    let shown: HashSet<&str> = pages.iter().filter_map(|page| page.get("view")?.as_str()).collect();
    let views = items(manifest, "views")
        .filter(|view| match Visibility::declared(view) {
            Some(_) => access.allows(view),
            None => access.allows(view) || id_of(view).is_some_and(|id| shown.contains(id)),
        })
        .cloned()
        .map(|mut view| {
            if let Some(config) = view.get_mut("config").and_then(Value::as_object_mut) {
                for key in EDITING_CONFIG {
                    config.remove(key);
                }
            }
            view
        })
        .collect();
    PublicParts { pages, views }
}

/// Whether a menu entry of plugin `uid` leads somewhere a visitor can go.
fn leads_to_public(path: &str, uid: &str, access: PluginAccess, parts: &PublicParts) -> bool {
    if path.starts_with("https://") {
        return access == PluginAccess::Default(Visibility::Public);
    }
    let path = path.split(['?', '#']).next().unwrap_or_default();
    match path.trim_matches('/').split('/').collect::<Vec<_>>().as_slice() {
        ["plugins", owner, "pages", page, ..] => {
            *owner == uid && parts.pages.iter().any(|item| id_of(item) == Some(page))
        }
        ["plugins", owner, "views", view] => {
            *owner == uid && parts.views.iter().any(|item| id_of(item) == Some(view))
        }
        _ => false,
    }
}

fn owner_of(definition: &Value) -> Option<&str> {
    definition.pointer("/document/metadata/ferrisflow/plugin").and_then(Value::as_str)
}

pub struct Public<'a> {
    core: &'a Core,
}

impl<'a> Public<'a> {
    pub(super) fn new(core: &'a Core) -> Self {
        Self { core }
    }

    /// Everything a visitor can open. Empty when nothing is public.
    pub async fn content(&self) -> CoreResult<PublicContent> {
        let mut content = PublicContent::default();
        for (row, manifest) in self.plugins().await? {
            let access = PluginAccess::of(&row, &manifest);
            let parts = public_parts(access, &manifest);
            content.menu_items.extend(
                super::plugins::menu_items_of(&row, &manifest)
                    .into_iter()
                    .filter(|item| leads_to_public(&item.path, &row.uid, access, &parts)),
            );
        }
        for doc in self.core.content_views().list_all().await? {
            if Visibility::declared(&doc) == Some(Visibility::Public) {
                let text = |key: &str| doc[key].as_str().unwrap_or_default().to_owned();
                content.pages.push(PublicPage {
                    record_id: doc["recordId"].as_i64().and_then(|id| i32::try_from(id).ok()).unwrap_or_default(),
                    id: text("id"),
                    name: text("name"),
                    kind: text("type"),
                    source: text("source"),
                });
            }
        }
        let owners = self.plugin_access().await?;
        for row in self.active_workflows().await? {
            let Ok(definition) = parse(&row.definition_json) else { continue };
            if publishes_definition(&owners, &definition) {
                content.workflows.push(PublicWorkflow { id: row.id, name: row.name, description: row.description });
            }
        }
        Ok(content)
    }

    /// A plugin as a visitor sees it: its public pages and views, and nothing that edits.
    pub async fn plugin(&self, uid: &str) -> CoreResult<Option<Value>> {
        let Some(row) = plugin::Entity::find_by_id(uid).one(&self.core.db).await? else { return Ok(None) };
        let manifest = parse(&row.manifest_json)?;
        let mut parts = public_parts(PluginAccess::of(&row, &manifest), &manifest);
        if parts.pages.is_empty() && parts.views.is_empty() {
            return Ok(None);
        }
        for page in &mut parts.pages {
            self.expand(page).await?;
        }
        Ok(Some(json!({
            "uid": row.uid,
            "name": row.name,
            "version": row.version,
            "description": row.description,
            "enabled": row.enabled,
            "visibility": Visibility::Public,
            "manifest": { "id": row.uid, "name": row.name, "pages": parts.pages, "views": parts.views },
        })))
    }

    /// A workflow that is itself public, with its definition. A plugin's visibility opens the data its
    /// workflows serve, not their definitions, so those are only shown when the workflow says so.
    pub async fn workflow(&self, id: i32) -> CoreResult<Option<Value>> {
        let Some(row) = workflow::Entity::find_by_id(id).one(&self.core.db).await? else { return Ok(None) };
        let definition = parse(&row.definition_json)?;
        if !row.active || !publishes_definition(&self.plugin_access().await?, &definition) {
            return Ok(None);
        }
        let response = crate::models::workflow::WorkflowResponse::from(row);
        serde_json::to_value(response).map(Some).map_err(|error| CoreError::Internal(error.to_string()))
    }

    /// Answers a `GET` with the public workflow that exposes its route. The run is not recorded, so
    /// visitors cannot push real runs out of the history.
    pub async fn call_rest(&self, call: RestCall) -> CoreResult<Option<Value>> {
        if !call.method.eq_ignore_ascii_case("GET") {
            return Ok(None);
        }
        let route = match self.core.workflows().find_rest_route("GET", &call.path).await {
            Ok(route) => route,
            Err(CoreError::NotFound(_) | CoreError::Conflict(_)) => return Ok(None),
            Err(error) => return Err(error),
        };
        let definition = parse(&route.workflow.definition_json)?;
        if !workflow_visible(&self.plugin_access().await?, &definition) {
            return Ok(None);
        }
        let run = self
            .core
            .workflows()
            .run_as(
                ExecuteRequest {
                    definition_json: route.workflow.definition_json,
                    input: Some(json!({"request": {
                        "method": "GET", "path": call.path, "params": route.params,
                        "query": call.query, "headers": call.headers, "body": Value::Null,
                    }})),
                    workflow_id: Some(route.workflow.id),
                    workflow_name: Some(route.workflow.name),
                },
                RunMode::Unrecorded,
            )
            .await?;
        Ok(Some(match run["success"].as_bool() {
            Some(true) => json!({ "success": true, "output": run["output"] }),
            _ => json!({ "success": false, "output": null, "error": FAILED }),
        }))
    }

    /// A public stored page, by its record id.
    pub async fn page(&self, record_id: i32) -> CoreResult<Option<Value>> {
        let mut found = only_public(self.core.content_views().record(record_id).await)?;
        if let Some(doc) = &mut found {
            self.expand(doc).await?;
        }
        Ok(found)
    }

    /// Replaces the widgets of a typed page with what they draw. Visitors cannot read the plugins the
    /// widgets come from.
    async fn expand(&self, doc: &mut Value) -> CoreResult<()> {
        if !PageDocument::is_page(doc) || !doc.to_string().contains("\"Widget\"") {
            return Ok(());
        }
        let Ok(page) = PageDocument::from_json(doc.clone()) else { return Ok(()) };
        let mut widgets = WidgetRegistry::default();
        for (row, manifest) in self.plugins().await? {
            if row.enabled {
                widgets.insert_all(&row.uid, &manifest["widgets"]);
            }
        }
        *doc = page.expanded(&widgets).to_json();
        Ok(())
    }

    /// The content types that public data views show, as the content type registry lists them.
    pub async fn content_types(&self) -> CoreResult<Vec<Value>> {
        let shown: HashSet<String> = self
            .core
            .content_views()
            .list_all()
            .await?
            .into_iter()
            .filter(|doc| Visibility::declared(doc) == Some(Visibility::Public))
            .filter_map(|doc| doc["source"].as_str().map(str::to_owned))
            .collect();
        content_type::Entity::find()
            .filter(content_type::Column::Uid.is_in(shown))
            .all(&self.core.db)
            .await?
            .into_iter()
            .map(|row| {
                Ok(json!({
                    "uid": row.uid, "display_name": row.display_name, "schema": parse(&row.schema_json)?,
                }))
            })
            .collect()
    }

    /// Loads the rows of a public page: its data source, or a list on it. Only the filters, sort and
    /// page of `request` are used. Forms and buttons need a sign-in, because they may change things.
    pub async fn load_page_rows(
        &self, content_type_uid: &str, view_id: &str, slot: &str, request: &Value,
    ) -> CoreResult<Option<Value>> {
        let views = self.core.content_views();
        let Some(doc) = only_public(views.get(content_type_uid, view_id).await)? else { return Ok(None) };
        if !loads_rows(&doc, slot) {
            return Ok(None);
        }
        let Some(reference) = doc["workflows"].get(slot).and_then(|config| config.get("workflow")) else {
            return Ok(None);
        };
        let resolved = match views.resolve_workflow(reference).await {
            Ok(resolved) => resolved,
            Err(CoreError::NotFound(_) | CoreError::Invalid(_)) => return Ok(None),
            Err(error) => return Err(error),
        };
        // A public page shares what it shows, unless the workflow behind it was made private.
        if closed(&self.plugin_access().await?, &resolved.definition) {
            return Ok(None);
        }
        let pick = |key: &str, empty: Value| request.get(key).cloned().unwrap_or(empty);
        let (filters, sort, page) = (pick("filters", json!({})), pick("sort", json!([])), pick("page", json!({})));
        let request = json!({
            "filters": filters, "sort": sort, "page": page,
            "event": { "uid": content_type_uid, "filters": filters, "sort": sort, "page": page },
        });
        let run = views.execute_workflow_as(content_type_uid, view_id, slot, request, RunMode::Unrecorded).await?;
        Ok(Some(if run["success"] == true {
            json!({ "success": true, "result": run["result"], "ui": run["ui"] })
        } else {
            json!({ "success": false, "result": null, "ui": null, "execution": { "error": FAILED } })
        }))
    }

    /// Loads one data source of a public page. Actions of a page need a sign-in; there is no call for
    /// them here.
    pub async fn load_page_data(
        &self, address: &PageAddress, source: &str, context: &Value,
    ) -> CoreResult<Option<Value>> {
        let doc = match address {
            PageAddress::Stored(id) => self.page(*id).await?,
            PageAddress::Plugin { uid, page } => self.plugin(uid).await?.and_then(|plugin| {
                items(&plugin["manifest"], "pages").find(|item| id_of(item) == Some(page)).cloned()
            }),
        };
        let Some(doc) = doc else { return Ok(None) };
        let source = match source_of(doc, source) {
            Ok(source) => source,
            Err(CoreError::NotFound(_)) => return Ok(None),
            Err(error) => return Err(error),
        };
        let owners = self.plugin_access().await?;
        // A page someone published shares what it shows, unless the workflow behind it was made private.
        // A plugin's page shares what the plugin's own visibility opens.
        let open = |definition: &Value| match address {
            PageAddress::Stored(_) => !closed(&owners, definition),
            PageAddress::Plugin { .. } => get_route(definition).is_some() && workflow_visible(&owners, definition),
        };
        let data = self.core.page_data();
        let run = match &source.kind {
            SourceKind::Static { value } => return Ok(Some(json!({ "success": true, "output": value }))),
            SourceKind::Workflow { workflow, .. } => {
                let found = match data.find(workflow).await {
                    Ok(found) => found,
                    Err(CoreError::NotFound(_) | CoreError::Invalid(_) | CoreError::Forbidden(_)) => return Ok(None),
                    Err(error) => return Err(error),
                };
                if !open(&found.definition) {
                    return Ok(None);
                }
                data.run(found, input_of(&source, context)).await?
            }
            SourceKind::Collection { collection } => {
                let Ok(path) = collection_path(collection) else { return Ok(None) };
                let route = match self.core.workflows().find_rest_route("GET", &path).await {
                    Ok(route) => route,
                    Err(CoreError::NotFound(_) | CoreError::Conflict(_)) => return Ok(None),
                    Err(error) => return Err(error),
                };
                if !open(&parse(&route.workflow.definition_json)?) {
                    return Ok(None);
                }
                data.run_route(route.workflow, collection).await?
            }
            _ => return Ok(None),
        };
        Ok(Some(match run["success"].as_bool() {
            Some(true) => json!({ "success": true, "output": run["output"] }),
            _ => json!({ "success": false, "output": null, "error": FAILED }),
        }))
    }

    async fn plugins(&self) -> CoreResult<Vec<(plugin::Model, Value)>> {
        plugin::Entity::find()
            .order_by_asc(plugin::Column::Name)
            .all(&self.core.db)
            .await?
            .into_iter()
            .map(|row| {
                let manifest = parse(&row.manifest_json)?;
                Ok((row, manifest))
            })
            .collect()
    }

    async fn plugin_access(&self) -> CoreResult<HashMap<String, PluginAccess>> {
        Ok(self
            .plugins()
            .await?
            .into_iter()
            .map(|(row, manifest)| {
                let access = PluginAccess::of(&row, &manifest);
                (row.uid, access)
            })
            .collect())
    }

    async fn active_workflows(&self) -> CoreResult<Vec<workflow::Model>> {
        Ok(workflow::Entity::find()
            .filter(workflow::Column::Active.eq(true))
            .order_by_asc(workflow::Column::Name)
            .all(&self.core.db)
            .await?)
    }
}

/// Keeps a view that is public. One that is private or missing is `None`.
fn only_public(found: CoreResult<Value>) -> CoreResult<Option<Value>> {
    match found {
        Ok(doc) => Ok((Visibility::declared(&doc) == Some(Visibility::Public)).then_some(doc)),
        Err(CoreError::NotFound(_)) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Whether `slot` of a page only loads rows: the data source of a view, or a list component.
fn loads_rows(doc: &Value, slot: &str) -> bool {
    if slot == "dataSource" {
        return doc["type"] != "form";
    }
    let Some(id) = slot.strip_prefix("component-") else { return false };
    items(doc, "components").filter(|component| id_of(component) == Some(id)).any(|component| {
        let kind = component.get("component").or_else(|| component.get("type")).and_then(Value::as_str);
        kind.is_some_and(|kind| matches!(kind.trim_start_matches("ferrisflow/"), "list" | "workflow-list"))
    })
}

fn metadata(definition: &Value) -> &Value {
    &definition["document"]["metadata"]
}

/// What the plugin that owns a workflow allows. A plugin that is gone allows nothing.
fn access_for(owners: &HashMap<String, PluginAccess>, definition: &Value) -> PluginAccess {
    match owner_of(definition) {
        Some(uid) => owners.get(uid).copied().unwrap_or(PluginAccess::Closed),
        None => PluginAccess::Default(Visibility::Private),
    }
}

/// Whether visitors may read what the workflow's `GET` route answers.
fn workflow_visible(owners: &HashMap<String, PluginAccess>, definition: &Value) -> bool {
    access_for(owners, definition).allows(metadata(definition))
}

/// Whether visitors may read the workflow itself, which it must declare.
fn publishes_definition(owners: &HashMap<String, PluginAccess>, definition: &Value) -> bool {
    Visibility::declared(metadata(definition)).is_some() && workflow_visible(owners, definition)
}

/// Whether the workflow was made private, by itself or through its plugin.
fn closed(owners: &HashMap<String, PluginAccess>, definition: &Value) -> bool {
    access_for(owners, definition) == PluginAccess::Closed
        || Visibility::declared(metadata(definition)) == Some(Visibility::Private)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PUBLIC: PluginAccess = PluginAccess::Default(Visibility::Public);
    const PRIVATE: PluginAccess = PluginAccess::Default(Visibility::Private);

    fn owned(metadata: Value) -> Value {
        let mut definition = json!({ "document": { "metadata": metadata } });
        definition["document"]["metadata"]["ferrisflow"] = json!({ "plugin": "acme" });
        definition
    }

    #[test]
    fn a_misspelled_visibility_is_private() {
        assert_eq!(Visibility::declared(&json!({})), None);
        assert_eq!(Visibility::declared(&json!({ "visibility": "public" })), Some(Visibility::Public));
        assert_eq!(Visibility::declared(&json!({ "visibility": "Public" })), Some(Visibility::Private));
        assert_eq!(Visibility::declared(&json!({ "visibility": true })), Some(Visibility::Private));
    }

    #[test]
    fn a_workflow_follows_its_plugin_unless_it_says_otherwise() {
        let owners = |access| HashMap::from([("acme".to_owned(), access)]);
        let (plain, public, private) = (
            owned(json!({})),
            owned(json!({ "visibility": "public" })),
            owned(json!({ "visibility": "private" })),
        );
        assert!(workflow_visible(&owners(PUBLIC), &plain));
        assert!(!workflow_visible(&owners(PUBLIC), &private));
        assert!(!workflow_visible(&owners(PRIVATE), &plain));
        assert!(workflow_visible(&owners(PRIVATE), &public));
        assert!(!workflow_visible(&owners(PluginAccess::Closed), &public));
        assert!(!workflow_visible(&HashMap::new(), &public), "its plugin was removed");
        // Following a public plugin opens the data, not the definition.
        assert!(!publishes_definition(&owners(PUBLIC), &plain));
        assert!(publishes_definition(&owners(PUBLIC), &public));
    }

    #[test]
    fn a_public_page_brings_its_view_without_the_editing_actions() {
        let manifest = json!({
            "pages": [{ "id": "open", "view": "table", "visibility": "public" }, { "id": "inner", "view": "other" }],
            "views": [
                { "id": "table", "config": { "columns": [], "createAction": {}, "actions": [], "rowActions": [] } },
                { "id": "other" }
            ],
        });
        let parts = public_parts(PRIVATE, &manifest);
        assert_eq!(parts.pages.iter().filter_map(id_of).collect::<Vec<_>>(), ["open"]);
        assert_eq!(parts.views, vec![json!({ "id": "table", "config": { "columns": [] } })]);
        assert!(public_parts(PluginAccess::Closed, &manifest).pages.is_empty());
        assert!(public_parts(PluginAccess::Closed, &manifest).views.is_empty());
        assert!(leads_to_public("/plugins/acme/pages/open", "acme", PRIVATE, &parts));
        assert!(!leads_to_public("/plugins/acme/pages/inner", "acme", PRIVATE, &parts));
        assert!(!leads_to_public("/workflows", "acme", PUBLIC, &parts));
    }

    #[test]
    fn only_data_sources_and_lists_load_rows() {
        let doc = json!({
            "type": "grid",
            "components": [{ "id": "a", "component": "ferrisflow/list" }, { "id": "b", "component": "ferrisflow/button" }],
        });
        assert!(loads_rows(&doc, "dataSource"));
        assert!(loads_rows(&doc, "component-a"));
        assert!(!loads_rows(&doc, "component-b"));
        assert!(!loads_rows(&doc, "pageAction"));
        assert!(!loads_rows(&doc, "onSubmit"));
        assert!(!loads_rows(&json!({ "type": "form" }), "dataSource"));
    }
}
