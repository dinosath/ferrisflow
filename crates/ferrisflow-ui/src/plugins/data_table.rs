//! A plugin's data table: rows come from a REST path that a workflow exposes, columns and actions
//! from the view. Actions start workflows, and a finished run refreshes the rows.

use super::{
    view::{LoadedView, back_to_plugins, open_run},
    view_model::{action_input, bulk_input, cell_line, mapped_value, row_navigation_path, table_rows, value_at, workflow_named},
};
use crate::{
    data_transfer::{self, Data, Imported},
    nav::{Navigate, Route},
    parts, records, visitor,
    workflows::run_dialog::RunFinished,
};
use ferrisflow_client::{Backend, BackendError, ErrorKind, Remote};
use gpui_kit::assets::IconName;
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Subscription, Task, WeakEntity, Window,
    component::{
        button::{Button, ButtonVariants as _},
        h_flex, v_flex,
    },
};
use gpui_kit_json::render::table::{BulkAction, RecordColumn, RecordTableSpec, RecordTableState, RowAction};
use gpui_kit_json::table::SortValue;
use serde_json::Value;
use std::{collections::HashSet, rc::Rc};

struct Column {
    label: String,
    mapping: String,
}

/// A row, with what tells it apart: its `id` or `uid`, else its place.
struct Entry {
    key: String,
    row: Value,
}

pub struct DataTableView {
    backend: Rc<dyn Backend>,
    loaded: LoadedView,
    source: String,
    /// Buttons above the table, such as "Create".
    actions: Vec<Value>,
    rows: Remote<()>,
    table: Entity<RecordTableState<Entry>>,
    _load: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<Navigate> for DataTableView {}

/// `config.<list>` plus the single `config.<single>` action under `label`, as the view declares them.
fn actions_of(config: &Value, list: &str, single: &str, label: &str) -> Vec<Value> {
    let mut actions = config[list].as_array().cloned().unwrap_or_default();
    if let Some(action) = config.get(single) {
        let mut action = action.clone();
        action["label"] = Value::String(label.to_owned());
        actions.push(action);
    }
    actions
}

fn action_label(action: &Value, fallback: &str) -> String {
    action["label"].as_str().filter(|label| !label.is_empty()).unwrap_or(fallback).to_owned()
}

/// Where a row leads, for someone who may go there.
fn target(template: Option<&str>, row: &Value, cx: &App) -> Option<Route> {
    row_navigation_path(template?, row)
        .and_then(|path| Route::from_path(&path))
        .filter(|route| !visitor::is_visiting(cx) || visitor::can_open(route))
}

fn table_spec(backend: &Rc<dyn Backend>, loaded: &LoadedView, view: WeakEntity<DataTableView>) -> RecordTableSpec<Entry> {
    let config = &loaded.view["config"];
    let mut taken = HashSet::new();
    let columns: Vec<Column> = config["columns"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|column| Column {
            label: column["label"].as_str().unwrap_or_default().to_owned(),
            mapping: column["mapping"].as_str().unwrap_or_default().to_owned(),
        })
        .collect();
    let named = columns.first().map(|column| column.mapping.clone()).unwrap_or_default();
    let navigation = config["rowNavigation"]["pathTemplate"].as_str().map(str::to_owned);
    let shown = columns.into_iter().enumerate().map(|(at, Column { label, mapping })| {
        // Two columns can show the same value.
        let key = if taken.insert(mapping.clone()) { mapping.clone() } else { format!("{mapping}#{at}") };
        let (text, value) = (mapping.clone(), mapping.clone());
        let column = RecordColumn::new(key, label, move |entry: &Entry| cell_line(&mapped_value(&entry.row, &text)))
            .sort_by(move |entry| value_at(&entry.row, &value).map_or(SortValue::Empty, SortValue::of))
            .width(12.)
            .grow();
        if at > 0 || navigation.is_none() {
            return column;
        }
        let (view, template) = (view.clone(), navigation.clone());
        column.cell(move |entry, _, cx| {
            let text = cell_line(&mapped_value(&entry.row, &mapping));
            let Some(route) = target(template.as_deref(), &entry.row, cx) else {
                return records::line(text).into_any_element();
            };
            let view = view.clone();
            Button::new(SharedString::from(format!("open-row-{}", entry.key)))
                .link()
                .px_0()
                .max_w_full()
                .accessibility_label(text.clone())
                .child(records::line(text))
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    view.update(cx, |_, cx| cx.emit(Navigate(route.clone()))).ok();
                })
                .into_any_element()
        })
    });
    let label = loaded.view["name"].as_str().unwrap_or("Data table").to_owned();
    let mut spec = RecordTableSpec::new(
        label,
        |entry: &Entry| entry.key.clone(),
        move |entry| {
            let name = cell_line(&mapped_value(&entry.row, &named));
            if name.is_empty() { format!("row {}", entry.key) } else { name }
        },
        shown.collect(),
    )
    .layout(records::layout(backend, &format!("plugin-view.{}.{}", loaded.plugin_uid, loaded.view_id)));
    if navigation.is_some() {
        let view = view.clone();
        spec = spec.on_open(move |entry, _, cx| {
            if let Some(route) = target(navigation.as_deref(), &entry.row, cx) {
                view.update(cx, |_, cx| cx.emit(Navigate(route))).ok();
            }
        });
    }
    let row_actions: Vec<Value> =
        actions_of(config, "rowActions", "rowAction", "Edit").into_iter().filter(|action| can_run(loaded, action)).collect();
    let only = row_actions.len() == 1;
    for (at, action) in row_actions.into_iter().enumerate() {
        let view = view.clone();
        let label = format!("{}…", action_label(&action, "Run"));
        let item = RowAction::new(format!("row-action-{at}"), label, move |entry: &Rc<Entry>, window, cx| {
            let input = action_input(&action, &entry.row);
            view.update(cx, |this, cx| this.run_action(&action, input, window, cx)).ok();
        });
        spec = spec.row_action(if only { item.primary() } else { item });
    }
    let bulk_actions = config["bulkActions"].as_array().into_iter().flatten().filter(|action| can_run(loaded, action));
    for (at, action) in bulk_actions.cloned().enumerate() {
        let view = view.clone();
        let label = format!("{}…", action_label(&action, "Run"));
        spec = spec.bulk_action(BulkAction::all(format!("bulk-action-{at}"), label, move |entries: Vec<Rc<Entry>>, window, cx| {
            let input = bulk_input(&action, entries.iter().map(|entry| &entry.row));
            view.update(cx, |this, cx| this.run_action(&action, input, window, cx)).ok();
        }));
    }
    spec
}

/// Whether the action's workflow is one this view has, which is when its button shows.
fn can_run(loaded: &LoadedView, action: &Value) -> bool {
    action["workflow"].as_str().is_some_and(|name| workflow_named(&loaded.workflows, name).is_some())
}

impl DataTableView {
    pub fn new(backend: Rc<dyn Backend>, loaded: LoadedView, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let spec = table_spec(&backend, &loaded, cx.weak_entity());
        let mut this = Self {
            backend,
            source: loaded.view["dataSource"]["api"]["path"].as_str().unwrap_or_default().to_owned(),
            actions: actions_of(&loaded.view["config"], "actions", "createAction", "Create"),
            loaded,
            rows: Remote::default(),
            table: cx.new(|cx| RecordTableState::new(spec, window, cx)),
            _load: None,
            _subscriptions: Vec::new(),
        };
        this.reload(cx);
        this
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let revision = self.rows.begin();
        let (backend, path) = (self.backend.clone(), self.source.clone());
        self._load = Some(cx.spawn(async move |this, cx| {
            let result = if path.is_empty() {
                Err("This view doesn’t say where its rows come from.".to_owned())
            } else {
                let answer = backend.api_get(&path).await.map_err(|error| error.message().to_owned());
                answer.and_then(|response| table_rows(&response))
            };
            this.update(cx, |this, cx| {
                let (rows, result) = match result {
                    Ok(rows) => (Some(rows), Ok(())),
                    Err(message) => (None, Err(BackendError::new(ErrorKind::Failed, message))),
                };
                if this.rows.finish(revision, result)
                    && let Some(rows) = rows
                {
                    let entries = rows.into_iter().enumerate().map(|(at, row)| Entry {
                        key: row
                            .get("id")
                            .or_else(|| row.get("uid"))
                            .map(|value| value.as_str().map_or_else(|| value.to_string(), str::to_owned))
                            .unwrap_or_else(|| at.to_string()),
                        row,
                    });
                    this.table.update(cx, |table, cx| table.set_rows(entries, cx));
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Start the action's workflow with `input`.
    fn run_action(&mut self, action: &Value, input: Value, window: &mut Window, cx: &mut Context<Self>) {
        let Some(workflow) = action["workflow"].as_str().and_then(|name| workflow_named(&self.loaded.workflows, name))
        else {
            return;
        };
        let dialog = open_run(
            self.backend.clone(),
            workflow.clone(),
            Some(input),
            window,
            cx,
        );
        self._subscriptions.push(cx.subscribe(&dialog, |this, _, _: &RunFinished, cx| this.reload(cx)));
    }

    fn ask_to_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let form = data_transfer::open_import(self.backend.clone(), Data::ContentTypes, window, cx);
        self._subscriptions.push(cx.subscribe(&form, |this, _, _: &Imported, cx| this.reload(cx)));
    }
}

impl Render for DataTableView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = self.loaded.view["name"].as_str().unwrap_or("Data table").to_owned();
        let mut actions = h_flex().gap_2().flex_wrap().children(back_to_plugins(cx));
        for (index, action) in self.actions.iter().enumerate().filter(|(_, action)| can_run(&self.loaded, action)) {
            let action = action.clone();
            let create = action["label"].as_str() == Some("Create");
            let label = format!("{}…", action_label(&action, "Run"));
            let button = Button::new(("table-action", index)).label(label).on_click(cx.listener(
                move |this, _, window, cx| this.run_action(&action, action_input(&action, &Value::Null), window, cx),
            ));
            actions = actions.child(if create { button.icon(IconName::Plus) } else { button.outline() });
        }
        // A view asks for this; which plugin it belongs to plays no part.
        if self.loaded.view["config"]["dataTransfer"] == "content-types" && !visitor::is_visiting(cx) {
            actions = actions
                .child(
                    Button::new("import-content-types")
                        .outline()
                        .icon(IconName::Upload)
                        .label("Import…")
                        .on_click(cx.listener(|this, _, window, cx| this.ask_to_import(window, cx))),
                )
                .child(data_transfer::export_button("Export", self.backend.clone(), Data::ContentTypes));
        }
        actions = actions.child(
            Button::new("refresh-rows")
                .outline()
                .icon(IconName::RefreshCw)
                .label("Refresh")
                .on_click(cx.listener(|this, _, _, cx| this.reload(cx))),
        );
        let table = records::table(&self.table, &self.rows, "plugin-rows-error", cx.listener(|this, _, _, cx| this.reload(cx)))
            .empty(records::nothing_yet("No entries yet", "Entries appear here once they exist.", None));
        v_flex()
            .size_full()
            .child(parts::page_header(title, actions, cx))
            .child(
                v_flex()
                    .id("plugin-data-table")
                    .flex_1()
                    .min_h_0()
                    .gap_3()
                    .p_6()
                    .child(table),
            )
    }
}
