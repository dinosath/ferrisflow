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
    visitor,
};
use ferrisflow_client::{Backend, Workflow};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AppContext as _, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    Styled as _, Subscription, Window, div,
    component::{
        ActiveTheme as _, Sizable as _, WindowExt as _,
        button::Button,
        checkbox::Checkbox,
        dialog::DialogButtonProps,
        empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle},
        h_flex,
        input::{Input, InputEvent, InputState},
        notification::NotificationType,
        pagination::Pagination,
        scroll::ScrollableElement as _,
        select::{Select, SelectEvent},
        table::{Table, TableBody, TableCell, TableHead, TableHeader, TableRow},
        v_flex,
    },
};
use serde_json::json;
use std::rc::Rc;

pub struct WorkflowListView {
    backend: Rc<dyn Backend>,
    loaded: LoadedView,
    config: ListView,
    query: Entity<InputState>,
    status: ChoiceState,
    page: usize,
    selected: Vec<i32>,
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
                    this.page = 1;
                    cx.notify();
                }
            }),
            cx.subscribe_in(&status, window, |this, _, _: &SelectEvent<Vec<Choice>>, _, cx| {
                this.page = 1;
                cx.notify();
            }),
        ];
        Self { backend, loaded, config, query, status, page: 1, selected: Vec::new(), saving: false, _subscriptions: subscriptions }
    }

    fn rows(&self, cx: &Context<Self>) -> Vec<Workflow> {
        let query = self.query.read(cx).value().to_string();
        let status = self.status.read(cx).selected_value().map(|value| value.to_string()).unwrap_or_default();
        list_rows(&self.loaded.workflows, &self.config, &query, StatusFilter::from_value(&status))
    }

    fn toggle(&mut self, id: i32, checked: bool, cx: &mut Context<Self>) {
        self.selected.retain(|selected| *selected != id);
        if checked {
            self.selected.push(id);
        }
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
                        this.page = 1;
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

    fn render_table(&self, rows: &[Workflow], cx: &mut Context<Self>) -> impl IntoElement {
        let mut head = TableRow::new();
        if self.config.bulk {
            head = head.child(TableHead::new().w_12().flex_none().child(""));
        }
        for field in &self.config.fields {
            head = head.child(TableHead::new().child(field.label.clone()));
        }
        head = head
            .child(TableHead::new().w_24().flex_none().child("Status"))
            .child(TableHead::new().w_24().flex_none().child(""));
        let mut body = TableBody::new();
        for workflow in rows {
            let id = workflow.id;
            let target = workflow.clone();
            let mut row = TableRow::new().id(("plugin-workflow", id as usize));
            if self.config.bulk {
                row = row.child(
                    TableCell::new().w_12().flex_none().child(
                        Checkbox::new(("select-workflow", id as usize))
                            .checked(self.selected.contains(&id))
                            .on_click(cx.listener(move |this, checked: &bool, _, cx| this.toggle(id, *checked, cx))),
                    ),
                );
            }
            for field in &self.config.fields {
                row = row.child(TableCell::new().child(workflow_cell(workflow, &field.name)));
            }
            row = row
                .child(TableCell::new().w_24().flex_none().child(if workflow.active { "Active" } else { "Inactive" }))
                .child(
                    TableCell::new().w_24().flex_none().child(
                        Button::new(("run-plugin-workflow", id as usize))
                            .small()
                            .label("Run…")
                            .on_click(cx.listener(move |this, _, window, cx| this.run(target.clone(), window, cx))),
                    ),
                );
            body = body.child(row);
        }
        Table::new().child(TableHeader::new().child(head)).child(body)
    }
}

impl Render for WorkflowListView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let visiting = visitor::is_visiting(cx);
        let rows = self.rows(cx);
        let (current, count, range) = page_of(rows.len(), self.config.page_size, self.page);
        let title = self.loaded.view["name"].as_str().unwrap_or("Plugin workflows").to_owned();
        let description = self.loaded.view["description"].as_str().filter(|text| !text.is_empty()).map(str::to_owned);
        let searching = !self.query.read(cx).value().trim().is_empty();

        let body = if self.loaded.workflows.is_empty() {
            Empty::new()
                .header(
                    EmptyHeader::new()
                        .title(EmptyTitle::new().child("No workflows to run"))
                        .description(EmptyDescription::new().child(if visiting {
                            "Sign in to see and run the workflows of this view."
                        } else {
                            "This view doesn’t list any workflows."
                        })),
                )
                .into_any_element()
        } else if rows.is_empty() {
            let text = if searching { "Try a different name, or clear the search." } else { "Try another status." };
            Empty::new()
                .header(
                    EmptyHeader::new()
                        .title(EmptyTitle::new().child("No matching workflows"))
                        .description(EmptyDescription::new().child(text)),
                )
                .into_any_element()
        } else {
            self.render_table(&rows[range], cx).into_any_element()
        };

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
                    .overflow_y_scrollbar()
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
                                rows.len(),
                                if rows.len() == 1 { "" } else { "s" }
                            ))),
                    )
                    .child(body)
                    .when(count > 1, |column| {
                        column.child(
                            Pagination::new("plugin-workflow-pages")
                                .current_page(current)
                                .total_pages(count)
                                .on_click(cx.listener(|this, page: &usize, _, cx| {
                                    this.page = *page;
                                    cx.notify();
                                })),
                        )
                    })
                    .when(self.config.bulk && !self.selected.is_empty(), |column| {
                        column.child(div().text_sm().text_color(muted).child(format!("{} selected", self.selected.len())))
                    }),
            )
    }
}
