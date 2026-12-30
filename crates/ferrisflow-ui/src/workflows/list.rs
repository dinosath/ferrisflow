//! The workflow list: search, create, import, run, export and delete.

use crate::{parts::{self, Choice, ChoiceState}, records, status_bead::status_bead};
use super::run_dialog::RunDialog;
use ferrisflow_client::{Remote, format, runs, transfer};
use ferrisflow_client::{Backend, Execution, ListQuery, Page, Workflow, WorkflowDraft};
use gpui_kit_json::render::table::{RecordColumn, RecordTableSpec, RecordTableState, RowAction};
use gpui_kit_json::table::{SortBy, Wording};
use std::collections::{BTreeMap, HashMap};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, ClipboardItem, Context, Entity, EventEmitter, IntoElement,
    ParentElement as _, Render, Styled as _, Subscription, Task, WeakEntity, Window, div,
    component::{
        ActiveTheme as _, Sizable as _, WindowExt as _,
        button::{Button, ButtonVariants as _},
        dialog::DialogButtonProps,
        h_flex,
        form::Field,
        input::{Input, InputEvent, InputState, Textarea, TextareaState},
        notification::NotificationType,
        pagination::Pagination,
        select::{Select, SelectEvent},
        v_flex,
    },
};
use crate::nav::{Navigate, Route};
use std::rc::Rc;

const PAGE_SIZE: u64 = 25;

impl EventEmitter<Navigate> for WorkflowList {}

/// What the source filter says for everything, for what no plugin brought, and before a plugin's ID.
const ANY_SOURCE: &str = "any";
const NO_PLUGIN: &str = "workspace";
const PLUGIN: &str = "plugin:";

/// A workflow as its row shows it.
struct Entry {
    workflow: Workflow,
    name: String,
    trigger: String,
    source: String,
    last_run: Option<Execution>,
}

pub struct WorkflowList {
    backend: Rc<dyn Backend>,
    search: Entity<InputState>,
    page: u64,
    workflows: Remote<Page<Workflow>>,
    /// The most recent run of each workflow, by workflow id.
    last_runs: HashMap<i32, Execution>,
    table: Entity<RecordTableState<Entry>>,
    /// `None` is the latest change first.
    sort: Option<SortBy>,
    /// Which plugin's workflows are listed.
    source: ChoiceState,
    /// The names of the installed plugins, by their ID.
    plugins: BTreeMap<String, String>,
    _load: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl WorkflowList {
    pub fn new(backend: Rc<dyn Backend>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search workflows"));
        let on_search = cx.subscribe_in(&search, window, |this, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.page = 1;
                this.reload(cx);
            }
        });
        let source = parts::choice_state(&[(ANY_SOURCE, "All sources"), (NO_PLUGIN, THIS_WORKSPACE)], ANY_SOURCE, window, cx);
        let on_source = cx.subscribe_in(&source, window, |this, _, _: &SelectEvent<Vec<Choice>>, _, cx| this.go_to_page(1, cx));
        let spec = table_spec(&backend, cx.weak_entity());
        let table = cx.new(|cx| RecordTableState::new(spec, window, cx));
        let mut this = Self {
            backend,
            table,
            sort: None,
            source,
            plugins: BTreeMap::new(),
            search,
            page: 1,
            workflows: Remote::default(),
            last_runs: HashMap::new(),
            _load: None,
            _subscriptions: vec![on_search, on_source],
        };
        this.load_plugins(window, cx);
        this.reload(cx);
        this
    }

    /// The plugins a workflow can come from. Without them the filter offers fewer choices and the
    /// column shows IDs.
    fn load_plugins(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        cx.spawn_in(window, async move |this, cx| {
            let plugins = backend.plugins().await.unwrap_or_default();
            this.update_in(cx, |this, window, cx| {
                this.plugins = plugins.into_iter().map(|plugin| (plugin.uid, plugin.name)).collect();
                let mut choices = vec![Choice::new(ANY_SOURCE, "All sources"), Choice::new(NO_PLUGIN, THIS_WORKSPACE)];
                choices.extend(this.plugins.iter().map(|(uid, name)| Choice::new(format!("{PLUGIN}{uid}"), name.clone())));
                this.source.update(cx, |source, cx| source.set_items(choices, window, cx));
                this.show_rows(cx);
            })
            .ok();
        })
        .detach();
    }

    fn show_rows(&mut self, cx: &mut Context<Self>) {
        let Some(page) = self.workflows.value() else { return };
        let rows: Vec<Entry> = page
            .items
            .iter()
            .map(|workflow| Entry {
                name: runs::display_name(&workflow.definition_json, &workflow.name),
                trigger: runs::trigger_summary(&workflow.definition_json).to_string(),
                source: match runs::plugin_of(&workflow.definition_json) {
                    Some(plugin) => self.plugins.get(&plugin).cloned().unwrap_or(plugin),
                    None => THIS_WORKSPACE.to_owned(),
                },
                last_run: self.last_runs.get(&workflow.id).cloned(),
                workflow: workflow.clone(),
            })
            .collect();
        self.table.update(cx, |table, cx| table.set_rows(rows, cx));
        cx.notify();
    }

    fn chosen_source(&self, cx: &Context<Self>) -> Option<String> {
        let chosen = self.source.read(cx).selected_value()?.to_string();
        match chosen.strip_prefix(PLUGIN) {
            Some(plugin) => Some(plugin.to_owned()),
            None => (chosen == NO_PLUGIN).then(String::new),
        }
    }

    /// Fetch the current page again.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let revision = self.workflows.begin();
        let search = self.search.read(cx).value().trim().to_owned();
        let query = ListQuery {
            page: self.page,
            page_size: PAGE_SIZE,
            search: (!search.is_empty()).then_some(search),
            sort: Some(self.sort.as_ref().map_or("last_updated", |sort| &*sort.key).to_owned()),
            order: self.sort.as_ref().is_none_or(|sort| sort.descending).then(|| "desc".to_owned()),
            source: self.chosen_source(cx),
        };
        let backend = self.backend.clone();
        self._load = Some(cx.spawn(async move |this, cx| {
            let result = backend.list_workflows(&query).await;
            // Runs come newest first, so the first run seen for a workflow is its last.
            let mut last_runs = HashMap::new();
            for run in backend.executions().await.unwrap_or_default() {
                if let Some(workflow) = run.workflow_id {
                    last_runs.entry(workflow).or_insert(run);
                }
            }
            this.update(cx, |this, cx| {
                this.last_runs = last_runs;
                if !this.workflows.finish(revision, result) {
                    return;
                }
                // Deleting can empty the last page.
                let last = this.workflows.value().map_or(1, |page| page.total.div_ceil(PAGE_SIZE).max(1));
                if this.page > last {
                    return this.go_to_page(last, cx);
                }
                this.show_rows(cx);
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn go_to_page(&mut self, page: u64, cx: &mut Context<Self>) {
        self.page = page.max(1);
        self.reload(cx);
    }

    pub(crate) fn ask_for_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Name"));
        let list = cx.entity();
        window.open_dialog(cx, move |dialog, _, _| {
            let list = list.clone();
            let name_input = name.clone();
            // Enter and the Create button both confirm, so they share this handler.
            dialog
                .title("New workflow")
                .child(Input::new(&name).aria_label("Workflow name"))
                .button_props(DialogButtonProps::default().ok_text("Create"))
                .footer(parts::confirm_footer("Create"))
                .on_ok(move |_, window, cx| {
                    let name = name_input.read(cx).value().trim().to_owned();
                    if name.is_empty() {
                        window.push_notification((NotificationType::Warning, "Name the workflow to create it."), cx);
                        return false;
                    }
                    list.update(cx, |list, cx| list.create(name, window, cx));
                    true
                })
        });
    }

    fn create(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        cx.spawn_in(window, async move |this, cx| {
            let created = backend.create_workflow(&WorkflowDraft::blank(name)).await;
            this.update_in(cx, |this, window, cx| match created {
                Ok(workflow) => cx.emit(Navigate(Route::WorkflowEdit(workflow.id))),
                Err(error) => {
                    window.push_notification((NotificationType::Error, error.message().to_owned()), cx);
                    this.reload(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Ask for the starting input, then run.
    fn open_run(&mut self, workflow: &Workflow, window: &mut Window, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        let target = workflow.clone();
        let dialog_view = cx.new(|cx| RunDialog::new(backend, target, window, cx));
        let title = format!("Run {}", workflow.name);
        window.open_dialog(cx, move |dialog, _, _| {
            dialog
                .title(title.clone())
                .w(gpui_kit::px(576.))
                .child(dialog_view.clone())
                .footer(div())
        });
    }

    /// Put the workflow on the clipboard as a document, so it can be pasted anywhere.
    fn export(&mut self, workflow: &Workflow, yaml: bool, window: &mut Window, cx: &mut Context<Self>) {
        let text = if yaml {
            transfer::to_yaml(&workflow.definition_json)
        } else {
            workflow.definition_json.clone()
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        let file = transfer::file_name(&workflow.name, if yaml { "yaml" } else { "json" });
        window.push_notification(
            (NotificationType::Success, format!("Copied {file} to the clipboard.")),
            cx,
        );
    }

    /// Read an OWS document from pasted text (or a chosen file) and add it as a workflow.
    pub(crate) fn ask_to_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = cx.new(|cx| TextareaState::new(window, cx).rows(12));
        let url = cx.new(|cx| InputState::new(window, cx).placeholder("https://example.com/workflow.yaml"));
        let list = cx.entity();
        #[cfg(not(target_family = "wasm"))]
        let chosen = text.clone();
        window.open_dialog(cx, move |dialog, _, _| {
            let list = list.clone();
            let source = text.clone();
            let address = url.clone();
            #[allow(unused_mut)]
            let mut body = v_flex()
                .gap_3()
                .child(Field::new().label("Workflow URL").child(Input::new(&url).aria_label("Workflow URL")))
                .child(
                    Field::new()
                        .label("Or paste an OWS document (JSON or YAML)")
                        .child(Textarea::new(&text).aria_label("OWS document")),
                );
            #[cfg(not(target_family = "wasm"))]
            {
                let chosen = chosen.clone();
                body = body.child(
                    h_flex().child(
                        Button::new("choose-import-file")
                            .outline()
                            .icon(IconName::Upload)
                            .label("Choose a file…")
                            .on_click(move |_, window, cx| {
                                let chosen = chosen.clone();
                                let picked = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
                                    files: true,
                                    directories: false,
                                    multiple: false,
                                    prompt: None,
                                });
                                window
                                    .spawn(cx, async move |cx| {
                                        let Ok(Ok(Some(paths))) = picked.await else { return };
                                        let Some(path) = paths.first() else { return };
                                        let content = std::fs::read_to_string(path);
                                        cx.update(|window, cx| match content {
                                            Ok(content) => {
                                                chosen.update(cx, |state, cx| state.set_value(content, window, cx))
                                            }
                                            Err(error) => window.push_notification(
                                                (NotificationType::Error, format!("Couldn’t read that file: {error}")),
                                                cx,
                                            ),
                                        })
                                        .ok();
                                    })
                                    .detach();
                            }),
                    ),
                );
            }
            dialog
                .title("Import workflow")
                .w(gpui_kit::px(576.))
                .child(body)
                .button_props(DialogButtonProps::default().ok_text("Import"))
                .footer(parts::confirm_footer("Import"))
                .on_ok(move |_, window, cx| {
                    // A URL wins when both are filled in.
                    let link = address.read(cx).value().trim().to_owned();
                    if !link.is_empty() {
                        list.update(cx, |list, cx| list.import_from_url(link, window, cx));
                        return true;
                    }
                    let raw = source.read(cx).value().to_string();
                    match transfer::parse_workflow(&raw) {
                        Ok(imported) => {
                            list.update(cx, |list, cx| list.import(imported, window, cx));
                            true
                        }
                        Err(message) => {
                            window.push_notification((NotificationType::Error, message), cx);
                            false
                        }
                    }
                })
        });
    }

    /// Fetch the document at `url` through the backend, then import it like pasted text.
    fn import_from_url(&mut self, url: String, window: &mut Window, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        cx.spawn_in(window, async move |this, cx| {
            let fetched = backend.fetch_workflow_url(&url).await;
            this.update_in(cx, |this, window, cx| {
                let parsed = fetched
                    .map_err(|error| error.message().to_owned())
                    .and_then(|text| transfer::parse_workflow(&text));
                match parsed {
                    Ok(imported) => this.import(imported, window, cx),
                    Err(message) => window.push_notification(
                        (NotificationType::Error, format!("Couldn’t import. {message}")),
                        cx,
                    ),
                }
            })
            .ok();
        })
        .detach();
    }

    fn import(&mut self, imported: transfer::ImportedWorkflow, window: &mut Window, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        let draft = WorkflowDraft {
            name: imported.name,
            description: imported.description,
            active: true,
            version: imported.version,
            definition_json: imported.definition_json,
        };
        cx.spawn_in(window, async move |this, cx| {
            let created = backend.create_workflow(&draft).await;
            this.update_in(cx, |this, window, cx| match created {
                Ok(workflow) => {
                    window.push_notification((NotificationType::Success, format!("Imported {}.", workflow.name)), cx);
                    this.reload(cx);
                }
                Err(error) => {
                    window.push_notification((NotificationType::Error, error.message().to_owned()), cx)
                }
            })
            .ok();
        })
        .detach();
    }

}

const THIS_WORKSPACE: &str = "This workspace";

fn table_spec(backend: &Rc<dyn Backend>, view: WeakEntity<WorkflowList>) -> RecordTableSpec<Entry> {
    let delete = records::delete(
        Wording::delete("workflow", "workflows"),
        "You can recover it later from Deleted workflows.",
        backend,
        view.clone(),
        |backend, entry: Rc<Entry>| async move { backend.delete_workflow(entry.workflow.id).await },
        |this, _, cx| this.reload(cx),
    );
    let quiet_time = |time: fn(&Workflow) -> &str| records::quiet(move |entry: &Entry| format::timestamp(time(&entry.workflow)));
    let opened = view.clone();
    let columns = vec![
        RecordColumn::new("name", "Name", |entry: &Entry| entry.name.clone()).always_visible().grow().width(16.).cell(
            move |entry, _, cx| {
                let (view, id) = (opened.clone(), entry.workflow.id);
                let name = Button::new(("name-workflow", id as usize))
                    .link()
                    .small()
                    .max_w_full()
                    .accessibility_label(entry.name.clone())
                    .child(records::line(entry.name.clone()))
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        view.update(cx, |_, cx| cx.emit(Navigate(Route::WorkflowDetail(id)))).ok();
                    });
                records::two_lines(h_flex().w_full().child(name), entry.workflow.description.clone(), cx)
            },
        ),
        // The server sorts, and it knows neither triggers, runs nor the names of plugins.
        RecordColumn::new("trigger", "Trigger", |entry: &Entry| entry.trigger.clone()).sortable(false),
        RecordColumn::new("last-run", "Last run", |entry: &Entry| {
            entry.last_run.as_ref().map_or("Never run", |run| runs::state_word(&run.status))
        })
        .sortable(false)
        .width(9.)
        .cell(|entry, _, cx| match &entry.last_run {
            Some(run) => status_bead(&run.status, cx).into_any_element(),
            None => records::line("Never run").text_color(cx.theme().muted_foreground).into_any_element(),
        }),
        RecordColumn::new("source", "Source", |entry: &Entry| entry.source.clone())
            .sortable(false)
            .cell(records::quiet(|entry: &Entry| entry.source.clone())),
        RecordColumn::new("last_updated", "Updated", |entry: &Entry| format::timestamp(&entry.workflow.last_updated))
            .cell(quiet_time(|workflow| &workflow.last_updated)),
        RecordColumn::new("created_at", "Created", |entry: &Entry| format::timestamp(&entry.workflow.created_at))
            .cell(quiet_time(|workflow| &workflow.created_at))
            .hidden(),
        RecordColumn::new("active", "Status", |entry: &Entry| if entry.workflow.active { "Active" } else { "Inactive" })
            .width(7.)
            .hidden(),
    ];
    // What a row action does, with the list it is in.
    let on = |act: fn(&mut WorkflowList, &Workflow, &mut Window, &mut Context<WorkflowList>)| {
        let view = view.clone();
        move |entry: &Rc<Entry>, window: &mut Window, cx: &mut App| {
            view.update(cx, |list, cx| act(list, &entry.workflow, window, cx)).ok();
        }
    };
    let sorted = view.clone();
    RecordTableSpec::new("Workflows", |entry: &Entry| entry.workflow.id.to_string(), |entry| entry.name.clone(), columns)
        .paged()
        .row_height(3.)
        .layout(records::layout(backend, "workflows"))
        .on_open(on(|_, workflow, _, cx| cx.emit(Navigate(Route::WorkflowDetail(workflow.id)))))
        .on_sort(move |sort, _, cx| {
            let sort = sort.cloned();
            sorted
                .update(cx, |list, cx| {
                    list.sort = sort;
                    list.go_to_page(1, cx);
                })
                .ok();
        })
        .row_action(RowAction::new("run", "Run…", on(|list, workflow, window, cx| list.open_run(workflow, window, cx))).primary())
        .row_action(RowAction::new("open", "Open", on(|_, workflow, _, cx| cx.emit(Navigate(Route::WorkflowDetail(workflow.id))))))
        .row_action(RowAction::new("edit", "Edit", on(|_, workflow, _, cx| cx.emit(Navigate(Route::WorkflowEdit(workflow.id))))))
        .row_action(RowAction::new(
            "export-json",
            "Export as JSON",
            on(|list, workflow, window, cx| list.export(workflow, false, window, cx)),
        ))
        .row_action(RowAction::new(
            "export-yaml",
            "Export as YAML",
            on(|list, workflow, window, cx| list.export(workflow, true, window, cx)),
        ))
        .row_action(RowAction::from_bulk(delete.clone()))
        .bulk_action(delete)
}

impl Render for WorkflowList {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let narrowed = !self.search.read(cx).value().trim().is_empty() || self.chosen_source(cx).is_some();
        let total_pages = self.workflows.value().map_or(1, |page| page.total.div_ceil(PAGE_SIZE).max(1));
        let empty = if narrowed {
            records::nothing_yet("No matching workflows", "Try a different name or source, or clear the search.", None)
        } else {
            let add = Button::new("create-first-workflow")
                .label("New workflow…")
                .on_click(cx.listener(|this, _, window, cx| this.ask_for_name(window, cx)));
            records::nothing_yet("No workflows yet", "Create one to automate a task.", Some(add))
        };
        let total = self.workflows.value().map_or(0, |page| page.total);
        let count = if total == 1 { "1 workflow".to_owned() } else { format!("{total} workflows") };
        let table = records::table(&self.table, &self.workflows, "workflows-error", cx.listener(|this, _, _, cx| this.reload(cx)))
            .empty(empty);
        let table = if total > 0 { table.filter(records::count(count, cx)) } else { table };
        v_flex()
            .size_full()
            .child(parts::page_header(
                "Workflows",
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("import-workflow")
                            .outline()
                            .icon(IconName::Upload)
                            .label("Import…")
                            .on_click(cx.listener(|this, _, window, cx| this.ask_to_import(window, cx))),
                    )
                    .child(
                        Button::new("new-workflow")
                            .label("New workflow…")
                            .icon(IconName::Plus)
                            .on_click(cx.listener(|this, _, window, cx| this.ask_for_name(window, cx))),
                    ),
                cx,
            ))
            .child(
                v_flex().flex_1().min_h_0().gap_3().p_6()
                    .child(
                        h_flex()
                            .gap_2()
                            .child(div().flex_1().child(Input::new(&self.search).prefix(IconName::Search).cleanable(true)))
                            .child(div().w_48().child(Select::new(&self.source).accessibility_label("Filter by source")))
                            .child(
                                Button::new("deleted-workflows")
                                    .ghost()
                                    .icon(IconName::Trash)
                                    .label("Deleted workflows")
                                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Navigate(Route::DeletedWorkflows)))),
                            ),
                    )
                    .child(table)
                    .when(
                    total_pages > 1,
                    |column| {
                        column.child(
                            Pagination::new("workflow-pages")
                                .current_page(self.page as usize)
                                .total_pages(total_pages as usize)
                                .on_click(cx.listener(|this, page: &usize, _, cx| this.go_to_page(*page as u64, cx))),
                        )
                    },
                ),
            )
    }
}
