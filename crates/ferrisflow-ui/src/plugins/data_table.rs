//! A plugin's data table: rows come from a REST path that a workflow exposes, columns and actions
//! from the view. Actions start workflows, and a finished run refreshes the rows.

use super::{
    view::{LoadedView, back_to_plugins, open_run},
    view_model::{action_input, cell_line, mapped_value, row_navigation_path, table_rows, workflow_named},
};
use crate::{
    data_transfer::{self, Data, Imported},
    nav::{Navigate, Route},
    parts, visitor,
    workflows::run_dialog::RunFinished,
};
use ferrisflow_client::Backend;
use gpui_kit::assets::IconName;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::{
    Context, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, Styled as _,
    Subscription, Task, Window, div, rems,
    component::{
        Sizable as _,
        button::{Button, ButtonVariants as _},
        empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle},
        h_flex,
        scroll::ScrollableElement as _,
        skeleton::Skeleton,
        table::{Table, TableBody, TableCell, TableHead, TableHeader, TableRow},
        v_flex,
    },
};
use serde_json::Value;
use std::rc::Rc;

/// The narrowest a column gets, and the room each row action needs, in rems. A table wider than
/// its page scrolls sideways rather than squeezing its cells into each other.
const COLUMN_WIDTH: f32 = 12.;
const ACTION_WIDTH: f32 = 6.5;

/// A cell's content: one line that ends in an ellipsis where its column does.
fn clipped(text: String) -> impl IntoElement {
    div().w_full().min_w_0().truncate().child(text.clone()).test_text(text)
}

struct Column {
    label: String,
    mapping: String,
}

enum Rows {
    Loading,
    Ready(Vec<Value>),
    Failed(SharedString),
}

pub struct DataTableView {
    backend: Rc<dyn Backend>,
    loaded: LoadedView,
    source: String,
    columns: Vec<Column>,
    /// Buttons above the table, such as "Create".
    actions: Vec<Value>,
    /// Buttons on each row.
    row_actions: Vec<Value>,
    navigation: Option<String>,
    rows: Rows,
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

impl DataTableView {
    pub fn new(backend: Rc<dyn Backend>, loaded: LoadedView, _: &mut Window, cx: &mut Context<Self>) -> Self {
        let config = loaded.view["config"].clone();
        let columns = config["columns"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|column| Column {
                label: column["label"].as_str().unwrap_or_default().to_owned(),
                mapping: column["mapping"].as_str().unwrap_or_default().to_owned(),
            })
            .collect();
        let mut this = Self {
            backend,
            source: loaded.view["dataSource"]["api"]["path"].as_str().unwrap_or_default().to_owned(),
            columns,
            actions: actions_of(&config, "actions", "createAction", "Create"),
            row_actions: actions_of(&config, "rowActions", "rowAction", "Edit"),
            navigation: config["rowNavigation"]["pathTemplate"].as_str().map(str::to_owned),
            loaded,
            rows: Rows::Loading,
            _load: None,
            _subscriptions: Vec::new(),
        };
        this.reload(cx);
        this
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        if self.source.is_empty() {
            self.rows = Rows::Failed("This view doesn’t say where its rows come from.".into());
            cx.notify();
            return;
        }
        let (backend, path) = (self.backend.clone(), self.source.clone());
        self._load = Some(cx.spawn(async move |this, cx| {
            let result = backend
                .api_get(&path)
                .await
                .map_err(|error| error.message().to_owned())
                .and_then(|response| table_rows(&response));
            this.update(cx, |this, cx| {
                this.rows = match result {
                    Ok(rows) => Rows::Ready(rows),
                    Err(message) => Rows::Failed(message.into()),
                };
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Start the action's workflow from `row` (or from nothing, for an action above the table).
    fn run_action(&mut self, action: &Value, row: &Value, window: &mut Window, cx: &mut Context<Self>) {
        let Some(workflow) = action["workflow"].as_str().and_then(|name| workflow_named(&self.loaded.workflows, name))
        else {
            return;
        };
        let dialog = open_run(
            self.backend.clone(),
            workflow.clone(),
            Some(action_input(action, row)),
            window,
            cx,
        );
        self._subscriptions.push(cx.subscribe(&dialog, |this, _, _: &RunFinished, cx| this.reload(cx)));
    }

    fn ask_to_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let form = data_transfer::open_import(self.backend.clone(), Data::ContentTypes, window, cx);
        self._subscriptions.push(cx.subscribe(&form, |this, _, _: &Imported, cx| this.reload(cx)));
    }

    /// Whether the action's workflow is one this view has, which is when its button shows.
    fn can_run(&self, action: &Value) -> bool {
        action["workflow"].as_str().is_some_and(|name| workflow_named(&self.loaded.workflows, name).is_some())
    }

    fn render_table(&self, rows: &[Value], cx: &mut Context<Self>) -> impl IntoElement {
        let action_count = self.row_actions.iter().filter(|action| self.can_run(action)).count();
        let has_row_actions = action_count > 0;
        let actions_width = rems(ACTION_WIDTH * action_count as f32);
        let table_width = rems(COLUMN_WIDTH * self.columns.len() as f32 + ACTION_WIDTH * action_count as f32);
        let column_head = || TableHead::new().w(rems(COLUMN_WIDTH)).flex_none().flex_grow_1().overflow_hidden();
        let column_cell = || TableCell::new().w(rems(COLUMN_WIDTH)).flex_none().flex_grow_1().overflow_hidden();
        let mut head = TableRow::new();
        for column in &self.columns {
            head = head.child(column_head().child(clipped(column.label.clone())));
        }
        if has_row_actions {
            head = head.child(TableHead::new().w(actions_width).flex_none().child(""));
        }
        let mut body = TableBody::new();
        for (index, row) in rows.iter().enumerate() {
            let key = row
                .get("id")
                .or_else(|| row.get("uid"))
                .map(|value| value.as_str().map_or_else(|| value.to_string(), str::to_owned))
                .unwrap_or_else(|| index.to_string());
            let target = self
                .navigation
                .as_deref()
                .and_then(|template| row_navigation_path(template, row))
                .and_then(|path| Route::from_path(&path))
                .filter(|route| !visitor::is_visiting(cx) || visitor::can_open(route));
            let mut line = TableRow::new().id(SharedString::from(format!("plugin-row-{key}")));
            for (column_index, column) in self.columns.iter().enumerate() {
                let text = cell_line(&mapped_value(row, &column.mapping));
                let cell = match (&target, column_index) {
                    (Some(route), 0) => {
                        let route = route.clone();
                        Button::new(SharedString::from(format!("open-row-{key}")))
                            .ghost()
                            .small()
                            .max_w_full()
                            .accessibility_label(text.clone())
                            .child(clipped(text))
                            .on_click(cx.listener(move |_, _, _, cx| cx.emit(Navigate(route.clone()))))
                            .into_any_element()
                    }
                    _ => clipped(text).into_any_element(),
                };
                line = line.child(column_cell().child(cell));
            }
            if has_row_actions {
                let mut buttons = h_flex().gap_1().justify_end();
                for (action_index, action) in self.row_actions.iter().enumerate().filter(|(_, action)| self.can_run(action)) {
                    let (action, row) = (action.clone(), row.clone());
                    buttons = buttons.child(
                        Button::new(SharedString::from(format!("row-action-{key}-{action_index}")))
                            .small()
                            .outline()
                            .label(format!("{}…", action_label(&action, "Run")))
                            .on_click(cx.listener(move |this, _, window, cx| this.run_action(&action, &row, window, cx))),
                    );
                }
                line = line.child(TableCell::new().w(actions_width).flex_none().child(buttons));
            }
            body = body.child(line);
        }
        let table = Table::new().min_w(table_width).child(TableHeader::new().child(head)).child(body);
        div().w_full().child(table).overflow_x_scrollbar()
    }
}

impl Render for DataTableView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = self.loaded.view["name"].as_str().unwrap_or("Data table").to_owned();
        let mut actions = h_flex().gap_2().flex_wrap().children(back_to_plugins(cx));
        for (index, action) in self.actions.iter().enumerate().filter(|(_, action)| self.can_run(action)) {
            let action = action.clone();
            let create = action["label"].as_str() == Some("Create");
            let label = format!("{}…", action_label(&action, "Run"));
            let button = Button::new(("table-action", index)).label(label).on_click(cx.listener(
                move |this, _, window, cx| this.run_action(&action, &Value::Null, window, cx),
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
        let body = match &self.rows {
            Rows::Loading => {
                v_flex().gap_2().children((0..5usize).map(|_| Skeleton::new().h_8().w_full())).into_any_element()
            }
            Rows::Failed(message) => parts::load_error(
                "plugin-rows-error",
                message.clone(),
                cx.listener(|this, _, _, cx| this.reload(cx)),
            )
            .into_any_element(),
            Rows::Ready(rows) if rows.is_empty() => Empty::new()
                .header(
                    EmptyHeader::new()
                        .title(EmptyTitle::new().child("No entries yet"))
                        .description(EmptyDescription::new().child("Entries appear here once they exist.")),
                )
                .into_any_element(),
            Rows::Ready(rows) => {
                let rows = rows.clone();
                self.render_table(&rows, cx).into_any_element()
            }
        };
        v_flex()
            .size_full()
            .child(parts::page_header(title, actions, cx))
            .child(
                v_flex()
                    .id("plugin-data-table")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .gap_3()
                    .p_6()
                    .child(body),
            )
    }
}
