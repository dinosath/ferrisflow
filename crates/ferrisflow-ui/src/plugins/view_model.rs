//! What a plugin view declares and how its rows read. Pure functions over manifest JSON, so they
//! can be tested without a window.

use ferrisflow_client::{Plugin, Workflow, page_migration};
use serde_json::{Value, json};
use std::ops::Range;

/// The name a workflow gives itself in its OWS document. Plugin views refer to workflows by it.
pub fn document_name(definition_json: &str) -> Option<String> {
    let definition: Value = serde_json::from_str(definition_json).ok()?;
    definition.get("document")?.get("name")?.as_str().map(str::to_owned)
}

pub fn workflow_named<'a>(workflows: &'a [Workflow], name: &str) -> Option<&'a Workflow> {
    workflows.iter().find(|workflow| document_name(&workflow.definition_json).as_deref() == Some(name))
}

/// The workflows a view works with: those named in its `config.workflowNames`.
pub fn workflows_of_view(all: Vec<Workflow>, view: &Value) -> Vec<Workflow> {
    let names: Vec<&str> = view
        .pointer("/config/workflowNames")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    all.into_iter()
        .filter(|workflow| document_name(&workflow.definition_json).is_some_and(|name| names.contains(&name.as_str())))
        .collect()
}

/// A page of the plugin that is a page of its own, in either format, not the name of a view.
pub fn typed_page<'a>(manifest: &'a Value, page_id: &str) -> Option<&'a Value> {
    let page = manifest["pages"].as_array()?.iter().find(|page| page["id"] == page_id)?;
    let is_document = page.get("schemaVersion").is_some() || page_migration::is_standalone(page);
    is_document.then_some(page)
}

/// The view a page shows, by the page's id.
pub fn view_of_page(manifest: &Value, page_id: &str) -> Result<String, String> {
    let page = manifest
        .get("pages")
        .and_then(Value::as_array)
        .and_then(|pages| pages.iter().find(|page| page.get("id").and_then(Value::as_str) == Some(page_id)))
        .ok_or_else(|| format!("This plugin has no page “{page_id}”."))?;
    page.get("view")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| format!("The page “{page_id}” doesn’t say which view to show."))
}

pub fn find_view(manifest: &Value, view_id: &str) -> Result<Value, String> {
    manifest
        .get("views")
        .and_then(Value::as_array)
        .and_then(|views| views.iter().find(|view| view.get("id").and_then(Value::as_str) == Some(view_id)))
        .cloned()
        .ok_or_else(|| format!("This plugin has no view “{view_id}”."))
}

/// Rows of a data table, from what its REST source answered: the array itself, or the `output` or
/// `data` array of the answer.
pub fn table_rows(response: &Value) -> Result<Vec<Value>, String> {
    // A workflow that ran and failed still answers; say what went wrong rather than "no array".
    if response.get("success") == Some(&Value::Bool(false)) {
        let reason = response.get("error").and_then(Value::as_str).unwrap_or("it didn’t say why");
        return Err(format!("The workflow behind this table failed: {reason}"));
    }
    response
        .get("output")
        .or_else(|| response.get("data"))
        .and_then(Value::as_array)
        .or_else(|| response.as_array())
        .cloned()
        .ok_or_else(|| "The data source must answer with an array, or an object holding an output or data array.".to_owned())
}

/// The value at a dotted path such as `$.author.name`.
pub fn value_at<'a>(row: &'a Value, path: &str) -> Option<&'a Value> {
    path.trim_start_matches('$')
        .trim_start_matches('.')
        .split('.')
        .filter(|part| !part.is_empty())
        .try_fold(row, |value, part| value.get(part))
}

/// A cell: the value at a dotted path in the row (`$.author.name` or `author.name`), as text.
pub fn mapped_value(row: &Value, mapping: &str) -> String {
    let Some(value) = value_at(row, mapping) else { return String::new() };
    match value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// A table cell's one line: markup removed, whitespace collapsed, long values cut. Crawled values
/// such as a synopsis arrive as HTML, often with its brackets escaped.
pub fn cell_line(text: &str) -> String {
    const LIMIT: usize = 80;
    let decoded = [("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&#39;", "'"), ("&#x27;", "'"), ("&apos;", "'"), ("&nbsp;", " "), ("&amp;", "&")]
        .iter()
        .fold(text.to_owned(), |text, (entity, plain)| text.replace(entity, plain));
    let mut plain = String::with_capacity(decoded.len());
    let mut rest = decoded.as_str();
    while let Some(start) = rest.find('<') {
        let (before, tag) = rest.split_at(start);
        plain.push_str(before);
        // Only what looks like a tag goes: “1 < 2” stays as it is.
        let opens_tag = tag[1..].starts_with(|next: char| next.is_ascii_alphabetic() || next == '/' || next == '!');
        match tag.find('>').filter(|_| opens_tag) {
            Some(end) => {
                plain.push(' ');
                rest = &tag[end + 1..];
            }
            None => {
                plain.push('<');
                rest = &tag[1..];
            }
        }
    }
    plain.push_str(rest);
    let line = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(LIMIT) {
        Some((cut, _)) => format!("{}…", &line[..cut]),
        None => line,
    }
}

/// Where a row leads, from a template such as `/types/{uid}`. `None` when the row lacks
/// a value the template needs.
pub fn row_navigation_path(template: &str, row: &Value) -> Option<String> {
    let mut path = template.to_owned();
    for key in ["uid", "id"] {
        let placeholder = format!("{{{key}}}");
        if path.contains(&placeholder) {
            let value = row
                .get(key)?
                .as_str()
                .map(str::to_owned)
                .or_else(|| row.get(key).and_then(Value::as_i64).map(|number| number.to_string()))?;
            path = path.replace(&placeholder, &value);
        }
    }
    (!path.contains('{') && !path.contains('}')).then_some(path)
}

/// The input a bulk action starts its workflow with: the selected rows as `rows`, each reduced to what
/// `inputMapping` picks when there is one, next to the fields of the action's own `input`.
pub fn bulk_input<'a>(action: &Value, rows: impl IntoIterator<Item = &'a Value>) -> Value {
    let mapped = action["inputMapping"].is_object();
    let rows: Vec<Value> =
        rows.into_iter().map(|row| if mapped { action_input(action, row) } else { row.clone() }).collect();
    let mut input = action["input"].as_object().cloned().unwrap_or_default();
    input.insert("rows".to_owned(), Value::Array(rows));
    Value::Object(input)
}

/// The input an action starts a workflow with: values picked from the row by `inputMapping`, else the
/// action's own `input`, else the whole row.
pub fn action_input(action: &Value, row: &Value) -> Value {
    if let Some(mapping) = action["inputMapping"].as_object() {
        Value::Object(
            mapping
                .iter()
                .map(|(key, path)| {
                    let value = path
                        .as_str()
                        .unwrap_or_default()
                        .split('.')
                        .try_fold(row, |value, part| value.get(part))
                        .cloned()
                        .unwrap_or(Value::Null);
                    (key.clone(), value)
                })
                .collect(),
        )
    } else {
        action.get("input").cloned().unwrap_or_else(|| row.clone())
    }
}

/// One column of a workflow list.
#[derive(Clone, Debug, PartialEq)]
pub struct ListField {
    pub name: String,
    pub label: String,
    pub sortable: bool,
}

/// How a view lists its workflows, as saved in `config.listView`.
#[derive(Clone, Debug, PartialEq)]
pub struct ListView {
    pub search: bool,
    pub filters: bool,
    pub bulk: bool,
    pub page_size: usize,
    pub sort: String,
    pub descending: bool,
    pub fields: Vec<ListField>,
}

pub const PAGE_SIZES: [usize; 4] = [10, 20, 50, 100];

impl Default for ListView {
    fn default() -> Self {
        Self {
            search: true,
            filters: true,
            bulk: false,
            page_size: 20,
            sort: "name".to_owned(),
            descending: false,
            fields: vec![
                ListField { name: "name".into(), label: "Workflow".into(), sortable: true },
                ListField { name: "description".into(), label: "Description".into(), sortable: false },
            ],
        }
    }
}

impl ListView {
    /// Read a saved `listView`; anything it leaves out keeps its default.
    pub fn read(saved: Option<&Value>) -> Self {
        let mut view = Self::default();
        let Some(saved) = saved else { return view };
        let settings = &saved["settings"];
        view.search = settings["enableSearch"].as_bool().unwrap_or(view.search);
        view.filters = settings["enableFilters"].as_bool().unwrap_or(view.filters);
        view.bulk = settings["enableBulkActions"].as_bool().unwrap_or(view.bulk);
        view.page_size = settings["entriesPerPage"].as_u64().map_or(view.page_size, |size| (size as usize).max(1));
        if let Some(sort) = settings["defaultSortAttribute"].as_str() {
            view.sort = sort.to_owned();
        }
        view.descending = settings["defaultSortOrder"].as_str() == Some("desc");
        if let Some(fields) = saved["fields"].as_array() {
            view.fields = fields
                .iter()
                .filter_map(|field| {
                    let name = field["name"].as_str()?.to_owned();
                    let label = field["label"].as_str().unwrap_or(&name).to_owned();
                    Some(ListField { name, label, sortable: field["sortable"].as_bool().unwrap_or(false) })
                })
                .collect();
        }
        view
    }

    pub fn to_value(&self) -> Value {
        json!({
            "settings": {
                "enableSearch": self.search,
                "enableFilters": self.filters,
                "enableBulkActions": self.bulk,
                "entriesPerPage": self.page_size,
                "defaultSortAttribute": self.sort,
                "defaultSortOrder": if self.descending { "desc" } else { "asc" },
            },
            "fields": self.fields.iter().map(|field| json!({
                "name": field.name, "label": field.label, "sortable": field.sortable,
            })).collect::<Vec<_>>(),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusFilter {
    All,
    Active,
    Inactive,
}

impl StatusFilter {
    pub fn from_value(value: &str) -> Self {
        match value {
            "active" => Self::Active,
            "inactive" => Self::Inactive,
            _ => Self::All,
        }
    }
}

/// The workflows a list shows: searched, filtered and sorted as the view is set up.
pub fn list_rows(workflows: &[Workflow], view: &ListView, query: &str, status: StatusFilter) -> Vec<Workflow> {
    let needle = query.trim().to_lowercase();
    let mut rows: Vec<Workflow> = workflows
        .iter()
        .filter(|workflow| {
            let matches = !view.search
                || needle.is_empty()
                || workflow.name.to_lowercase().contains(&needle)
                || workflow.description.as_deref().is_some_and(|text| text.to_lowercase().contains(&needle));
            let in_status = !view.filters
                || match status {
                    StatusFilter::All => true,
                    StatusFilter::Active => workflow.active,
                    StatusFilter::Inactive => !workflow.active,
                };
            matches && in_status
        })
        .cloned()
        .collect();
    rows.sort_by(|a, b| {
        let ordering = match view.sort.as_str() {
            "description" => a.description.cmp(&b.description),
            "active" => a.active.cmp(&b.active),
            _ => a.name.cmp(&b.name),
        };
        if view.descending { ordering.reverse() } else { ordering }
    });
    rows
}

/// The page to show, how many pages there are, and which rows are on it.
pub fn page_of(len: usize, page_size: usize, page: usize) -> (usize, usize, Range<usize>) {
    let size = page_size.max(1);
    let count = len.div_ceil(size).max(1);
    let current = page.clamp(1, count);
    let start = (current - 1) * size;
    (current, count, start..(start + size).min(len))
}

/// What a workflow shows under a list column.
pub fn workflow_cell(workflow: &Workflow, field: &str) -> String {
    match field {
        "name" => workflow.name.clone(),
        "description" => workflow.description.clone().unwrap_or_else(|| "—".to_owned()),
        "active" => if workflow.active { "Active" } else { "Inactive" }.to_owned(),
        _ => "—".to_owned(),
    }
}

/// A data table that an enabled plugin adds to the data tables screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginTable {
    pub plugin_uid: String,
    pub view_id: String,
    pub name: String,
}

/// The `datatable` views of the enabled plugins, in plugin order.
pub fn plugin_tables(plugins: &[Plugin]) -> Vec<PluginTable> {
    plugins
        .iter()
        .filter(|plugin| plugin.enabled)
        .flat_map(|plugin| {
            plugin.manifest.get("views").and_then(Value::as_array).into_iter().flatten().filter_map(|view| {
                if view.get("type").and_then(Value::as_str) != Some("datatable") {
                    return None;
                }
                Some(PluginTable {
                    plugin_uid: plugin.uid.clone(),
                    view_id: view.get("id")?.as_str()?.to_owned(),
                    name: view.get("name")?.as_str()?.to_owned(),
                })
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workflow(id: i32, name: &str, active: bool, description: Option<&str>) -> Workflow {
        Workflow {
            id,
            name: name.into(),
            description: description.map(str::to_owned),
            active,
            version: 1,
            definition_json: json!({ "document": { "name": name.to_lowercase() } }).to_string(),
            created_at: String::new(),
            last_updated: String::new(),
        }
    }

    #[test]
    fn a_bulk_action_takes_every_row_as_one_input() {
        let rows = [json!({ "id": 1, "name": "Ada" }), json!({ "id": 2, "name": "Grace" })];
        assert_eq!(bulk_input(&json!({}), &rows), json!({ "rows": rows }));
        let picked = json!({ "input": { "reason": "tidy" }, "inputMapping": { "key": "id" } });
        assert_eq!(bulk_input(&picked, &rows), json!({ "reason": "tidy", "rows": [{ "key": 1 }, { "key": 2 }] }));
    }

    #[test]
    fn views_list_the_workflows_they_name() {
        let all = vec![workflow(1, "List", true, None), workflow(2, "Other", true, None)];
        let view = json!({ "config": { "workflowNames": ["list"] } });
        let picked = workflows_of_view(all.clone(), &view);
        assert_eq!(picked.iter().map(|workflow| workflow.id).collect::<Vec<_>>(), vec![1]);
        assert_eq!(workflow_named(&all, "other").map(|workflow| workflow.id), Some(2));
        assert!(workflow_named(&all, "missing").is_none());
    }

    #[test]
    fn finds_views_and_pages() {
        let manifest = json!({
            "views": [{ "id": "table" }],
            "pages": [
                { "id": "home", "view": "table" }, { "id": "bare" }, { "id": "typed", "schemaVersion": 2 },
                { "id": "old", "source": "core.page", "components": {} },
            ],
        });
        assert!(typed_page(&manifest, "typed").is_some() && typed_page(&manifest, "old").is_some());
        assert!(typed_page(&manifest, "home").is_none() && typed_page(&manifest, "bare").is_none());
        assert_eq!(view_of_page(&manifest, "home").unwrap(), "table");
        assert!(view_of_page(&manifest, "bare").unwrap_err().contains("doesn’t say"));
        assert!(view_of_page(&manifest, "none").unwrap_err().contains("no page"));
        assert!(find_view(&manifest, "table").is_ok());
        assert!(find_view(&manifest, "none").is_err());
    }

    #[test]
    fn table_rows_come_from_an_array_or_its_wrapper() {
        assert_eq!(table_rows(&json!([1, 2])).unwrap().len(), 2);
        assert_eq!(table_rows(&json!({ "output": [1] })).unwrap().len(), 1);
        assert_eq!(table_rows(&json!({ "data": [1, 2, 3] })).unwrap().len(), 3);
        assert!(table_rows(&json!({ "output": "text" })).is_err());
        let failed = table_rows(&json!({ "success": false, "error": "no database", "output": null })).unwrap_err();
        assert!(failed.contains("no database"), "{failed}");
    }

    #[test]
    fn cells_follow_dotted_mappings() {
        let row = json!({ "title": "Dune", "author": { "name": "Herbert" }, "pages": 412, "gone": null });
        assert_eq!(mapped_value(&row, "title"), "Dune");
        assert_eq!(mapped_value(&row, "$.author.name"), "Herbert");
        assert_eq!(mapped_value(&row, "pages"), "412");
        assert_eq!(mapped_value(&row, "gone"), "");
        assert_eq!(mapped_value(&row, "missing.deep"), "");
    }

    #[test]
    fn cells_show_one_short_line_of_plain_text() {
        assert_eq!(cell_line("&lt;p&gt;&lt;strong&gt;Max&lt;/strong&gt; &amp;amp; co&lt;/p&gt;"), "Max &amp; co");
        assert_eq!(cell_line("<p>One</p>\n<p>Two</p>"), "One Two");
        assert_eq!(cell_line("1 < 2 > 0, a<"), "1 < 2 > 0, a<");
        assert_eq!(cell_line(&"é".repeat(200)), format!("{}…", "é".repeat(80)));
        assert_eq!(cell_line(""), "");
    }

    #[test]
    fn rows_lead_where_their_template_says() {
        let row = json!({ "uid": "book", "id": 7 });
        assert_eq!(row_navigation_path("/types/{uid}", &row).as_deref(), Some("/types/book"));
        assert_eq!(row_navigation_path("/books/{id}", &row).as_deref(), Some("/books/7"));
        assert_eq!(row_navigation_path("/books/{id}", &json!({})), None);
        assert_eq!(row_navigation_path("/x/{other}", &row), None);
    }

    #[test]
    fn actions_pick_their_input() {
        let row = json!({ "source": "https://x", "id": 1 });
        let mapped = json!({ "inputMapping": { "book_url": "source" } });
        assert_eq!(action_input(&mapped, &row), json!({ "book_url": "https://x" }));
        let fixed = json!({ "input": { "a": 1 } });
        assert_eq!(action_input(&fixed, &row), json!({ "a": 1 }));
        assert_eq!(action_input(&json!({}), &row), row);
    }

    #[test]
    fn list_settings_read_and_write_back() {
        assert_eq!(ListView::read(None), ListView::default());
        let saved = json!({
            "settings": { "enableSearch": false, "entriesPerPage": 50, "defaultSortAttribute": "active", "defaultSortOrder": "desc" },
            "fields": [{ "name": "active", "label": "Status", "sortable": true }],
        });
        let view = ListView::read(Some(&saved));
        assert!(!view.search && view.filters && !view.bulk);
        assert_eq!((view.page_size, view.sort.as_str(), view.descending), (50, "active", true));
        assert_eq!(view.fields, vec![ListField { name: "active".into(), label: "Status".into(), sortable: true }]);
        assert_eq!(ListView::read(Some(&view.to_value())), view);
    }

    #[test]
    fn lists_search_filter_sort_and_page() {
        let all = vec![
            workflow(1, "Beta", true, Some("sends mail")),
            workflow(2, "Alpha", false, None),
            workflow(3, "Gamma", true, None),
        ];
        let view = ListView::default();
        let names = |rows: Vec<Workflow>| rows.into_iter().map(|workflow| workflow.name).collect::<Vec<_>>();
        assert_eq!(names(list_rows(&all, &view, "", StatusFilter::All)), ["Alpha", "Beta", "Gamma"]);
        assert_eq!(names(list_rows(&all, &view, "MAIL", StatusFilter::All)), ["Beta"]);
        assert_eq!(names(list_rows(&all, &view, "", StatusFilter::Inactive)), ["Alpha"]);
        let descending = ListView { descending: true, ..view.clone() };
        assert_eq!(names(list_rows(&all, &descending, "", StatusFilter::Active)), ["Gamma", "Beta"]);
        // A view that turns search and filters off ignores them.
        let plain = ListView { search: false, filters: false, ..view };
        assert_eq!(list_rows(&all, &plain, "zzz", StatusFilter::Inactive).len(), 3);
    }

    #[test]
    fn paging_clamps_to_the_rows() {
        assert_eq!(page_of(0, 20, 1), (1, 1, 0..0));
        assert_eq!(page_of(45, 20, 3), (3, 3, 40..45));
        assert_eq!(page_of(45, 20, 9), (3, 3, 40..45));
        assert_eq!(page_of(5, 0, 1), (1, 5, 0..1));
    }

    #[test]
    fn cells_read_workflow_fields() {
        let item = workflow(1, "A", true, None);
        assert_eq!(workflow_cell(&item, "name"), "A");
        assert_eq!(workflow_cell(&item, "description"), "—");
        assert_eq!(workflow_cell(&item, "active"), "Active");
    }

    #[test]
    fn only_enabled_plugins_add_data_tables() {
        let plugin = |uid: &str, enabled: bool, views: Value| Plugin {
            uid: uid.into(),
            name: uid.into(),
            version: "1.0.0".into(),
            description: None,
            manifest: json!({ "views": views }),
            files: Value::Null,
            source_url: None,
            enabled,
            visibility: "private".into(),
        };
        let views = json!([
            { "id": "rows", "name": "Rows", "type": "datatable" },
            { "id": "flows", "name": "Flows", "type": "workflow-list" },
            { "id": "nameless", "type": "datatable" }
        ]);
        let found = plugin_tables(&[plugin("a", true, views.clone()), plugin("b", false, views)]);
        assert_eq!(found, vec![PluginTable { plugin_uid: "a".into(), view_id: "rows".into(), name: "Rows".into() }]);
    }
}
