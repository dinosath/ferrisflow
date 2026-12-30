//! A plugin's workflow list: the workflows a view names, with the search, filter and columns
//! the view is set up with. The setup can be changed and is saved with the plugin.

use super::{
    list_settings::ListSettings,
    view::{LoadedView, back_to_plugins, open_run},
    view_model::{ListView, StatusFilter, list_rows, page_of, workflow_cell},
};
use crate::{
    nav::Navigate,
    parts::{self, Choice, ChoiceState},
    records, visitor,
};
use ferrisflow_client::{Backend, BackendError, ErrorKind, Workflow, plain_message};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AppContext as _, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    Styled as _, Subscription, WeakEntity, Window, div,
    component::{
        ActiveTheme as _, WindowExt as _,
        button::Button,
        dialog::DialogButtonProps,
        h_flex,
        input::{Input, InputEvent, InputState},
        notification::NotificationType,
        pagination::Pagination,
        select::{Select, SelectEvent},
        v_flex,
    },
};
use gpui_kit_json::render::table::{RecordColumn, RecordTable, RecordTableSpec, RecordTableState, RowAction};
use gpui_kit_json::table::{SortBy, SortValue, Wording};
use serde_json::json;
use std::rc::Rc;

pub struct WorkflowListView {
    backend: Rc<dyn Backend>,
    loaded: LoadedView,
    config: ListView,
    query: Entity<InputState>,
    status: ChoiceState,
    page: usize,
    /// How many workflows match the search and the filter, on every page.
    matching: usize,
    /// `None` is the order the view is set up with.
    sort: Option<SortBy>,
    table: Entity<RecordTableState<Workflow>>,
    saving: bool,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<Navigate> for WorkflowListView {}

impl WorkflowListView {
    pub fn new(backend: Rc<dyn Backend>, loaded: LoadedView, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let config = ListView::read(loaded.view.pointer("/config/listView"));
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Search workflows"));
        let status = parts::choice_state(
            &[("all", "All workflows"), ("active", "Active"), ("inactive", "Inactive")],
            "all",
            window,
            cx,
        );
        let subscriptions = vec![
            cx.subscribe_in(&query, window, |this, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.go_to_page(1, cx);
                }
            }),
            cx.subscribe_in(&status, window, |this, _, _: &SelectEvent<Vec<Choice>>, _, cx| {
                this.go_to_page(1, cx);
            }),
        ];
        let spec = table_spec(&backend, &loaded, &config, cx.weak_entity());
        let table = cx.new(|cx| RecordTableState::new(spec, window, cx));
        let mut this = Self {
            backend,
            loaded,
            config,
            query,
            status,
            page: 1,
            matching: 0,
            sort: None,
            table,
            saving: false,
            _subscriptions: subscriptions,
        };
        this.go_to_page(1, cx);
        this
    }

    /// Gives the table the workflows of a page of what matches.
    fn go_to_page(&mut self, page: usize, cx: &mut Context<Self>) {
        let query = self.query.read(cx).value().to_string();
        let status = self.status.read(cx).selected_value().map(|value| value.to_string()).unwrap_or_default();
        let mut rows = list_rows(&self.loaded.workflows, &self.config, &query, StatusFilter::from_value(&status));
        if let Some(sort) = &self.sort {
            rows.sort_by(|a, b| sort_value(a, &sort.key).order(&sort_value(b, &sort.key), sort.descending));
        }
        let (current, _, range) = page_of(rows.len(), self.config.page_size, page);
        (self.page, self.matching) = (current, rows.len());
        self.table.update(cx, |table, cx| table.set_rows(rows.drain(range), cx));
        cx.notify();
    }

    fn run(&mut self, workflow: Workflow, window: &mut Window, cx: &mut Context<Self>) {
        open_run(self.backend.clone(), workflow, None, window, cx);
    }

    fn configure(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let settings = cx.new(|cx| ListSettings::new(self.config.clone(), window, cx));
        let list = cx.entity();
        window.open_dialog(cx, move |dialog, _, _| {
            let (list, settings) = (list.clone(), settings.clone());
            dialog
                .title("Configure view")
                .w(gpui_kit::px(640.))
                .child(settings.clone())
                .button_props(DialogButtonProps::default().ok_text("Save"))
                .footer(parts::confirm_footer("Save"))
                .on_ok(move |_, window, cx| {
                    let config = settings.read(cx).collect(cx);
                    list.update(cx, |this, cx| this.save(config, window, cx));
                    true
                })
        });
    }

    fn save(&mut self, config: ListView, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.saving = true;
        cx.notify();
        let patch = json!({ "listView": config.to_value() });
        let (backend, uid, view_id) =
            (self.backend.clone(), self.loaded.plugin_uid.clone(), self.loaded.view_id.clone());
        cx.spawn_in(window, async move |this, cx| {
            let result = backend.update_plugin_view_config(&uid, &view_id, &patch).await;
            this.update_in(cx, |this, window, cx| {
                this.saving = false;
                match result {
                    Ok(_) => {
                        this.config = config;
                        let spec = table_spec(&this.backend, &this.loaded, &this.config, cx.weak_entity());
                        this.table.update(cx, |table, cx| table.set_spec(spec, window, cx));
                        this.go_to_page(1, cx);
                        window.push_notification((NotificationType::Success, "Saved the view."), cx);
                    }
                    Err(error) => window.push_notification(
                        (NotificationType::Error, format!("Couldn’t save the view. {}", error.message())),
                        cx,
                    ),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

/// The name of the column that says whether a workflow is active.
const STATUS: &str = "status";

fn status(workflow: &Workflow) -> &'static str {
    if workflow.active { "Active" } else { "Inactive" }
}

fn sort_value(workflow: &Workflow, column: &str) -> SortValue {
    if column == STATUS { SortValue::text(status(workflow)) } else { SortValue::of(&workflow_cell(workflow, column).into()) }
}

fn table_spec(
    backend: &Rc<dyn Backend>, loaded: &LoadedView, config: &ListView, view: WeakEntity<WorkflowListView>,
) -> RecordTableSpec<Workflow> {
    let mut columns: Vec<_> = config
        .fields
        .iter()
        .filter(|field| field.name != STATUS)
        .map(|field| {
            let name = field.name.clone();
            RecordColumn::new(name.clone(), field.label.clone(), move |workflow: &Workflow| workflow_cell(workflow, &name)).grow()
        })
        .collect();
    columns.push(RecordColumn::new(STATUS, "Status", status).width(7.));
    let sorted = view.clone();
    let running = view.clone();
    let label = loaded.view["name"].as_str().unwrap_or("Plugin workflows").to_owned();
    let spec = RecordTableSpec::new(label, |workflow: &Workflow| workflow.id.to_string(), |workflow| workflow.name.clone(), columns)
        .paged()
        .layout(records::layout(backend, &format!("plugin-view.{}.{}", loaded.plugin_uid, loaded.view_id)))
        .on_sort(move |sort, _, cx| {
            let sort = sort.cloned();
            sorted
                .update(cx, |list, cx| {
                    list.sort = sort;
                    list.go_to_page(1, cx);
                })
                .ok();
        })
        .row_action(
            RowAction::new("run", "Run…", move |workflow: &Rc<Workflow>, window, cx| {
                running.update(cx, |list, cx| list.run((**workflow).clone(), window, cx)).ok();
            })
            .primary(),
        );
    if !config.bulk {
        return spec;
    }
    let run = records::each(
        "run-all",
        Wording { verb: "Run", done: "run", one: "workflow", many: "workflows" },
        backend,
        view,
        |backend, workflow: Rc<Workflow>| async move {
            let outcome = backend.run_workflow(workflow.id, None).await?;
            if outcome.success {
                return Ok(());
            }
            let reason = outcome.error.as_deref().map(plain_message).unwrap_or_else(|| "The run failed.".to_owned());
            Err(BackendError::new(ErrorKind::Failed, reason))
        },
        |_, _, _| {},
    );
    spec.bulk_action(run.icon(IconName::Play).confirm("They run one after the other, without any input."))
}

impl Render for WorkflowListView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let visiting = visitor::is_visiting(cx);
        let (current, count, _) = page_of(self.matching, self.config.page_size, self.page);
        let title = self.loaded.view["name"].as_str().unwrap_or("Plugin workflows").to_owned();
        let description = self.loaded.view["description"].as_str().filter(|text| !text.is_empty()).map(str::to_owned);
        let searching = !self.query.read(cx).value().trim().is_empty();

        let empty = if self.loaded.workflows.is_empty() {
            let about = if visiting {
                "Sign in to see and run the workflows of this view."
            } else {
                "This view doesn’t list any workflows."
            };
            records::nothing_yet("No workflows to run", about, None)
        } else {
            let about = if searching { "Try a different name, or clear the search." } else { "Try another status." };
            records::nothing_yet("No matching workflows", about, None)
        };
        let table = RecordTable::new(&self.table).empty(empty);

        v_flex()
            .size_full()
            .child(parts::page_header(
                title,
                h_flex()
                    .gap_2()
                    .children(back_to_plugins(cx))
                    .when(!visiting, |actions| {
                        actions.child(
                            Button::new("configure-view")
                                .outline()
                                .icon(IconName::Settings)
                                .label("Configure view…")
                                .loading(self.saving)
                                .on_click(cx.listener(|this, _, window, cx| this.configure(window, cx))),
                        )
                    }),
                cx,
            ))
            .child(
                v_flex()
                    .id("plugin-workflow-list")
                    .flex_1()
                    .min_h_0()
                    .gap_3()
                    .p_6()
                    .child(div().text_color(muted).child(
                        description.unwrap_or_else(|| format!("Workflows from {}.", self.loaded.plugin_name)),
                    ))
                    .child(
                        h_flex()
                            .gap_3()
                            .items_center()
                            .when(self.config.search, |row| {
                                row.child(
                                    div().w_72().child(Input::new(&self.query).prefix(IconName::Search).cleanable(true)),
                                )
                            })
                            .when(self.config.filters, |row| row.child(div().w_48().child(Select::new(&self.status))))
                            .child(div().flex_1())
                            .child(div().text_sm().text_color(muted).child(format!(
                                "{} workflow{}",
                                self.matching,
                                if self.matching == 1 { "" } else { "s" }
                            ))),
                    )
                    .child(table)
                    .when(count > 1, |column| {
                        column.child(
                            Pagination::new("plugin-workflow-pages")
                                .current_page(current)
                                .total_pages(count)
                                .on_click(cx.listener(|this, page: &usize, _, cx| this.go_to_page(*page, cx))),
                        )
                    }),
            )
    }
}
