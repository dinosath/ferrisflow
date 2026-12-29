//! The workflow list: search, create, import, run, export and delete.

use crate::{parts, status_bead::status_bead};
use super::run_dialog::RunDialog;
use ferrisflow_client::{Remote, format, groups, runs, transfer};
use ferrisflow_client::{Backend, Execution, ListQuery, Page, Workflow, WorkflowDraft};
use std::collections::{HashMap, HashSet};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AppContext as _, ClipboardItem, Context, Entity, EventEmitter, IntoElement,
    ParentElement as _, Render, Styled as _, Subscription, Task, Window, div,
    component::{
        ActiveTheme as _, Sizable as _, WindowExt as _,
        button::{Button, ButtonVariant, ButtonVariants as _},
        dialog::DialogButtonProps,
        empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyTitle},
        h_flex,
        form::Field,
        input::{Input, InputEvent, InputState, Textarea, TextareaState},
        menu::{DropdownMenu as _, PopupMenuItem},
        notification::NotificationType,
        pagination::Pagination,
        skeleton::Skeleton,
        table::{Table, TableBody, TableCell, TableHead, TableHeader, TableRow},
        v_flex,
    },
};
use crate::nav::{Navigate, Route};
use std::rc::Rc;

const PAGE_SIZE: u64 = 25;

impl EventEmitter<Navigate> for WorkflowList {}

pub struct WorkflowList {
    backend: Rc<dyn Backend>,
    search: Entity<InputState>,
    page: u64,
    workflows: Remote<Page<Workflow>>,
    /// The most recent run of each workflow, by workflow id.
    last_runs: HashMap<i32, Execution>,
    /// Plugin groups the user has collapsed. `None` is the group of workflows made in the workspace.
    collapsed: HashSet<Option<String>>,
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
        let mut this = Self {
            backend,
            search,
            page: 1,
            workflows: Remote::default(),
            last_runs: HashMap::new(),
            collapsed: HashSet::new(),
            _load: None,
            _subscriptions: vec![on_search],
        };
        this.reload(cx);
        this
    }

    /// Fetch the current page again.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let revision = self.workflows.begin();
        let search = self.search.read(cx).value().trim().to_owned();
        let query = ListQuery {
            page: self.page,
            page_size: PAGE_SIZE,
            search: (!search.is_empty()).then_some(search),
            sort: Some("last_updated".to_owned()),
            order: Some("desc".to_owned()),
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
                this.workflows.finish(revision, result);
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

    fn confirm_delete(&mut self, workflow: &Workflow, window: &mut Window, cx: &mut Context<Self>) {
        let (id, name) = (workflow.id, workflow.name.clone());
        let list = cx.entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let list = list.clone();
            alert
                .title(format!("Delete “{name}”?"))
                .description("You can recover it later from Deleted workflows.")
                .confirm()
                .ok_text("Delete")
                .ok_variant(ButtonVariant::Danger)
                .show_cancel(true)
                .on_ok(move |_, window, cx| {
                    list.update(cx, |list, cx| list.delete(id, window, cx));
                    true
                })
        });
    }

    fn delete(&mut self, id: i32, window: &mut Window, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = backend.delete_workflow(id).await;
            this.update_in(cx, |this, window, cx| {
                if let Err(error) = result {
                    window.push_notification((NotificationType::Error, error.message().to_owned()), cx);
                }
                this.reload(cx);
            })
            .ok();
        })
        .detach();
    }

    fn render_row(&self, workflow: &Workflow, cx: &mut Context<Self>) -> TableRow {
        let id = workflow.id;
        let view = cx.entity();
        let target = workflow.clone();
        let run_target = workflow.clone();
        let muted = cx.theme().muted_foreground;
        let name = runs::display_name(&workflow.definition_json, &workflow.name);
        let last = match self.last_runs.get(&id) {
            Some(run) => status_bead(&run.status, cx).into_any_element(),
            None => div().text_sm().text_color(muted).child("Never run").into_any_element(),
        };
        TableRow::new().id(("workflow", id as usize)).child(
            TableCell::new().child(
                v_flex()
                    .child(
                        Button::new(("name-workflow", id as usize))
                            .link()
                            .label(name.clone())
                            .on_click(cx.listener(move |_, _, _, cx| cx.emit(Navigate(Route::WorkflowDetail(id))))),
                    )
                    .when_some(workflow.description.clone(), |column, description| {
                        column.child(div().text_sm().text_color(muted).child(description))
                    }),
            ),
        )
        .child(
            TableCell::new()
                .w_40()
                .flex_none()
                .text_sm()
                .child(runs::trigger_summary(&workflow.definition_json)),
        )
        .child(TableCell::new().w_40().flex_none().child(last))
        .child(
            TableCell::new()
                .w_48()
                .flex_none()
                .text_color(muted)
                .child(format::timestamp(&workflow.last_updated)),
        )
        .child(
            TableCell::new().w_56().flex_none().child(
                h_flex()
                    .gap_2()
                    .justify_end()
                    .child(
                        Button::new(("run-workflow", id as usize))
                            .small()
                            .primary()
                            .label("Run")
                            .on_click(cx.listener(move |this, _, window, cx| this.open_run(&run_target, window, cx))),
                    )
                    .child(
                        Button::new(("workflow-actions", id as usize))
                            .small()
                            .ghost()
                            .icon(IconName::Ellipsis)
                            .tooltip(format!("More actions for {}", workflow.name))
                            .dropdown_menu(move |menu, window, _| {
                                let view = view.clone();
                                let item = |label: &'static str, action: fn(&mut WorkflowList, &Workflow, &mut Window, &mut Context<WorkflowList>)| {
                                    let target = target.clone();
                                    PopupMenuItem::new(label).on_click(window.listener_for(
                                        &view,
                                        move |this, _, window, cx| action(this, &target, window, cx),
                                    ))
                                };
                                menu.item(item("Edit", |_, workflow, _, cx| cx.emit(Navigate(Route::WorkflowEdit(workflow.id)))))
                                    .item(item("Run…", |this, workflow, window, cx| this.open_run(workflow, window, cx)))
                                    .separator()
                                    .item(item("Export as JSON", |this, workflow, window, cx| this.export(workflow, false, window, cx)))
                                    .item(item("Export as YAML", |this, workflow, window, cx| this.export(workflow, true, window, cx)))
                                    .separator()
                                    .item(item("Delete…", |this, workflow, window, cx| this.confirm_delete(workflow, window, cx)))
                            }),
                    ),
            ),
        )
    }

    fn toggle_group(&mut self, plugin: Option<String>, cx: &mut Context<Self>) {
        if !self.collapsed.remove(&plugin) {
            self.collapsed.insert(plugin);
        }
        cx.notify();
    }

    /// A plugin's header row. It names the plugin, counts its workflows on this page and folds them.
    fn render_group_header(
        &self, index: usize, plugin: &Option<String>, count: usize, open: bool, cx: &mut Context<Self>,
    ) -> TableRow {
        let name = plugin.clone().unwrap_or_else(|| "Made in this workspace".to_owned());
        let noun = if count == 1 { "workflow" } else { "workflows" };
        let key = plugin.clone();
        TableRow::new().id(("workflow-group", index)).child(
            TableCell::new().child(
                Button::new(("toggle-group", index))
                    .ghost()
                    .small()
                    .icon(if open { IconName::ChevronDown } else { IconName::ChevronRight })
                    .label(format!("{name} · {count} {noun}"))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_group(key.clone(), cx))),
            ),
        )
    }

    fn render_table(&self, page: &Page<Workflow>, cx: &mut Context<Self>) -> impl IntoElement {
        let grouped = groups::group_by_plugin(&page.items, |workflow| runs::plugin_of(&workflow.definition_json));
        let mut rows = Vec::new();
        for (index, (plugin, members)) in grouped.iter().enumerate() {
            let open = !self.collapsed.contains(plugin);
            rows.push(self.render_group_header(index, plugin, members.len(), open, cx));
            if open {
                rows.extend(members.iter().map(|workflow| self.render_row(workflow, cx)));
            }
        }
        Table::new()
            .child(
                TableHeader::new().child(
                    TableRow::new()
                        .child(TableHead::new().child("Name"))
                        .child(TableHead::new().w_40().flex_none().child("Trigger"))
                        .child(TableHead::new().w_40().flex_none().child("Last run"))
                        .child(TableHead::new().w_48().flex_none().child("Updated"))
                        .child(TableHead::new().w_56().flex_none().child("")),
                ),
            )
            .child(TableBody::new().children(rows))
    }

    fn render_empty(&self, searching: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let (title, description) = if searching {
            ("No matching workflows", "Try a different name, or clear the search.")
        } else {
            ("No workflows yet", "Create one to automate a task.")
        };
        Empty::new()
            .header(
                EmptyHeader::new()
                    .title(EmptyTitle::new().child(title))
                    .description(EmptyDescription::new().child(description)),
            )
            .when(!searching, |empty| {
                empty.content(
                    EmptyContent::new().child(
                        Button::new("create-first-workflow")
                            .label("New workflow…")
                            .on_click(cx.listener(|this, _, window, cx| this.ask_for_name(window, cx))),
                    ),
                )
            })
    }
}

impl Render for WorkflowList {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let searching = !self.search.read(cx).value().trim().is_empty();
        let total_pages = self.workflows.value().map_or(1, |page| page.total.div_ceil(PAGE_SIZE).max(1));
        let body = if self.workflows.is_first_load() {
            v_flex()
                .gap_2()
                .children((0..5usize).map(|_| Skeleton::new().h_8().w_full()))
                .into_any_element()
        } else if let (Some(message), None) = (self.workflows.error(), self.workflows.value()) {
            parts::load_error("workflows-error", message.to_owned().into(), cx.listener(|this, _, _, cx| this.reload(cx)))
                .into_any_element()
        } else if let Some(page) = self.workflows.value() {
            if page.items.is_empty() {
                self.render_empty(searching, cx).into_any_element()
            } else {
                self.render_table(page, cx).into_any_element()
            }
        } else {
            div().into_any_element()
        };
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
                            .child(
                                Button::new("deleted-workflows")
                                    .ghost()
                                    .icon(IconName::Trash)
                                    .label("Deleted workflows")
                                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Navigate(Route::DeletedWorkflows)))),
                            ),
                    )
                    .child(body)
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
