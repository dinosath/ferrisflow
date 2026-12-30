//! The inspector: the properties of the page, its content, or the selected component.

use super::fields::{self, CONTENT, Kind, PAGE};
use super::{Held, PageEditor, is_json};
use ferrisflow_client::page_document::{self as pd, component_label, set_sparse_setting, view_kind_label};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, Textarea},
    select::Select,
    switch::Switch,
    v_flex,
};
use gpui_kit::{AnyElement, Context, IntoElement, ParentElement as _, Styled as _, Window, div};
use serde_json::{Value, json};

/// Controls whose text must be JSON before the document takes it.
const JSON_CONTROLS: &[&str] = &["filters", "workflowInput", "eventJson"];

/// A label above a control.
fn labelled(label: impl Into<gpui_kit::SharedString>, control: AnyElement, cx: &Context<PageEditor>) -> AnyElement {
    v_flex()
        .w_full()
        .gap_1()
        .child(div().text_sm().text_color(cx.theme().muted_foreground).child(label.into()))
        .child(control)
        .into_any_element()
}

/// A group heading and its rows.
fn group(title: &'static str, rows: Vec<AnyElement>, cx: &Context<PageEditor>) -> AnyElement {
    v_flex()
        .w_full()
        .gap_3()
        .pt_3()
        .border_t_1()
        .border_color(cx.theme().border)
        .child(div().text_sm().font_weight(gpui_kit::FontWeight::SEMIBOLD).child(title))
        .children(rows)
        .into_any_element()
}

fn hint(text: &'static str, cx: &Context<PageEditor>) -> AnyElement {
    div().text_xs().text_color(cx.theme().muted_foreground).child(text).into_any_element()
}

impl PageEditor {
    /// The inspector for the current selection.
    pub(super) fn inspector(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let heading: String = if self.selected == PAGE {
            "Page".to_owned()
        } else if self.selected == CONTENT {
            view_kind_label(&fields::visualization(&self.doc)).to_owned()
        } else {
            component_label(pd::component_kind_of(&self.doc, &self.selected).as_deref().unwrap_or_default()).to_owned()
        };
        let body: AnyElement = if self.selected == PAGE {
            self.page_settings(cx)
        } else if self.selected == CONTENT {
            self.content_settings(cx)
        } else {
            self.component_settings(cx)
        };
        v_flex()
            .gap_3()
            .child(div().text_xs().text_color(cx.theme().muted_foreground).child("PROPERTIES"))
            .child(div().text_lg().font_weight(gpui_kit::FontWeight::SEMIBOLD).child(heading))
            .child(body)
    }

    /// A line, area or drop-down control by key, if the selection has it.
    fn control(&self, key: &str, label: &'static str, cx: &Context<Self>) -> Option<AnyElement> {
        if let Some(Held { state, .. }) = self.lines.get(&self.slot(key)) {
            return Some(labelled(label, Input::new(state).aria_label(label).into_any_element(), cx));
        }
        if let Some(Held { state, .. }) = self.areas.get(&self.slot(key)) {
            let mut column = v_flex().w_full().gap_1().child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(label),
            );
            column = column.child(
                div()
                    .font_family(cx.theme().mono_font_family.clone())
                    .child(Textarea::new(state).aria_label(label)),
            );
            if JSON_CONTROLS.contains(&key) && !is_json(&state.read(cx).value().to_string()) {
                column = column.child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().danger)
                        .child("Enter valid JSON. String values may contain jq expressions for the event context."),
                );
            }
            return Some(column.into_any_element());
        }
        if let Some(Held { state, .. }) = self.choices.get(&self.slot(key)) {
            return Some(labelled(label, Select::new(state).w_full().accessibility_label(label).into_any_element(), cx));
        }
        None
    }

    /// A switch that stores `pointer` when it differs from `default`.
    fn switch(
        &self, id: &'static str, label: &'static str, pointer: &'static str, default: bool, disabled: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let checked = self.doc.pointer(pointer).and_then(Value::as_bool).unwrap_or(default);
        h_flex()
            .w_full()
            .justify_between()
            .items_center()
            .child(div().text_sm().child(label))
            .child(
                Switch::new(id).checked(checked).disabled(disabled).accessibility_label(label).on_change(cx.listener(
                    move |this, value: &bool, window, cx| {
                        let next = set_sparse_setting(this.doc.clone(), pointer, json!(*value), json!(default));
                        this.apply(next, window, cx);
                    },
                )),
            )
            .into_any_element()
    }

    /// Makes the page public or private. The document says `public` or nothing.
    fn public_switch(&self, cx: &Context<Self>) -> AnyElement {
        let public = self.doc.get("visibility").and_then(Value::as_str) == Some("public");
        h_flex()
            .w_full()
            .justify_between()
            .items_center()
            .child(div().text_sm().child("Public"))
            .child(Switch::new("page-public").checked(public).accessibility_label("Public").on_change(cx.listener(
                |this, value: &bool, window, cx| {
                    let choice = json!(if *value { "public" } else { "private" });
                    let next = set_sparse_setting(this.doc.clone(), "/visibility", choice, json!("private"));
                    this.apply(next, window, cx);
                },
            )))
            .into_any_element()
    }

    fn page_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let source = self.doc.get("source").and_then(Value::as_str).unwrap_or_default().to_owned();
        let is_page = source == pd::PAGE_TYPE;
        let show_content = fields::show_content(&self.doc);
        let mut data = vec![];
        data.extend(self.control("source", "Source", cx).map(|control| {
            if self.is_stored() { div().child(control).into_any_element() } else { control }
        }));
        if show_content {
            data.extend(self.control("workflow", "Workflow", cx));
            data.push(hint(
                if fields::visualization(&self.doc) == "form" {
                    "Runs when the form is submitted."
                } else {
                    "Loads records for this page."
                },
                cx,
            ));
            data.extend(self.control("filters", "Filter conditions (JSON)", cx));
        } else {
            data.push(hint(
                if is_page {
                    "This page is independent of a content type."
                } else {
                    "The workflow list component supplies this page’s data."
                },
                cx,
            ));
        }
        data.push(self.switch(
            "page-show-content",
            "Show content data view",
            "/options/showContent",
            true,
            is_page,
            cx,
        ));

        let mut appearance = vec![
            self.switch("page-show-description", "Show description", "/options/showDescription", false, false, cx),
        ];
        appearance.extend(self.control("visualization", "Visualization", cx));
        appearance.extend(self.control("galleryTheme", "Theme", cx));
        appearance.extend(self.control("galleryCover", "Cover field", cx));
        appearance.extend(self.control("galleryColumns", "Cards per row", cx));

        let filter_count = self.doc.get("userFilters").and_then(Value::as_array).map_or(0, Vec::len);
        let mut user_filters: Vec<AnyElement> = Vec::new();
        for index in 0..filter_count {
            let key = format!("userFilter.{index}");
            let row = h_flex()
                .w_full()
                .gap_2()
                .items_center()
                .child(div().flex_1().min_w_0().children(self.control(&key, "Filter field", cx)))
                .child(
                    Button::new(("remove-user-filter", index))
                        .ghost()
                        .label("Remove")
                        .tooltip("Remove user filter")
                        .on_click(cx.listener(move |this, _, window, cx| this.remove_user_filter(index, window, cx))),
                );
            user_filters.push(row.into_any_element());
        }
        user_filters.push(
            Button::new("add-user-filter")
                .outline()
                .label("+ Add filter")
                .on_click(cx.listener(|this, _, window, cx| this.add_user_filter(window, cx)))
                .into_any_element(),
        );

        let mut actions = vec![
            self.switch("page-action-sort", "Sort", "/options/userActions/sort", true, false, cx),
            self.switch("page-action-search", "Search", "/options/userActions/search", true, false, cx),
            self.switch("page-action-filter", "Filter", "/options/userActions/filter", true, false, cx),
            self.switch("page-add-through-form", "Add record through form", "/options/addThroughForm", false, false, cx),
        ];
        actions.extend(self.control("createLabel", "Create button", cx));

        let mut workflow = vec![];
        workflow.extend(self.control("pageAction", "Page action", cx));
        workflow.push(hint("Components can run this workflow with their configured input.", cx));

        let advanced = vec![
            self.switch("page-allow-printing", "Allow printing", "/options/allowPrinting", false, false, cx),
            self.switch("page-allow-export", "Allow export to CSV", "/options/allowExport", false, false, cx),
            self.switch("page-allow-import", "Allow import from CSV", "/options/allowImport", false, false, cx),
            self.switch("page-default", "Default page", "/isDefault", false, false, cx),
        ];

        let access = vec![
            self.public_switch(cx),
            hint(
                if show_content {
                    "Anyone can open this page without signing in. Its entries show when a workflow loads them. Changing it still needs a sign-in."
                } else {
                    "Anyone can open this page without signing in. Changing it still needs a sign-in."
                },
                cx,
            ),
        ];

        v_flw_stack(vec![
            self.control("title", "Title", cx).unwrap_or_else(|| div().into_any_element()),
            group("Access", access, cx),
            group("Data", data, cx),
            group("Workflow", workflow, cx),
            group("Appearance", appearance, cx),
            group("User filters", user_filters, cx),
            group("User actions", actions, cx),
            group("Advanced", advanced, cx),
        ])
    }

    /// The data view's own settings: rows per page and which fields it shows.
    fn content_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let source = self.doc.get("source").and_then(Value::as_str).unwrap_or_default().to_owned();
        let content_fields = pd::content_type_fields(&self.content_types, &source);
        let mut rows = vec![];
        rows.extend(self.control("rows", "Rows per page", cx));
        rows.push(hint("Only changed values are saved to the page.", cx));
        let mut field_rows: Vec<AnyElement> = Vec::new();
        if content_fields.is_empty() {
            field_rows.push(hint("No fields in this content type.", cx));
        }
        for (index, field) in content_fields.iter().enumerate() {
            let name = pd::field_name(field).to_owned();
            let hidden = self.doc.pointer(&format!("/fields/{name}/visible")).and_then(Value::as_bool) == Some(false);
            let label = pd::field_label(&self.doc, field);
            field_rows.push(
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .child(div().text_sm().child(label))
                    .child(
                        Button::new(("field-visibility", index))
                            .outline()
                            .label(if hidden { "Show" } else { "Hide" })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let next = set_sparse_setting(
                                    this.doc.clone(),
                                    &format!("/fields/{name}/visible"),
                                    json!(hidden),
                                    json!(true),
                                );
                                this.apply(next, window, cx);
                            })),
                    )
                    .into_any_element(),
            );
        }
        v_flw_stack(vec![
            group("Records", rows, cx),
            group("Fields", field_rows, cx),
        ])
    }

    /// A catalog component: its controls, then where it sits and whether it can be removed.
    /// A switch for one property of the selected component, stored with the component.
    fn component_switch(
        &self, id: &'static str, label: &'static str, property: &'static str, cx: &Context<Self>,
    ) -> AnyElement {
        let checked = pd::component_property(&self.doc, &self.selected, property).as_bool().unwrap_or(false);
        h_flex()
            .w_full()
            .justify_between()
            .items_center()
            .child(div().text_sm().child(label))
            .child(Switch::new(id).checked(checked).accessibility_label(label).on_change(cx.listener(
                move |this, value: &bool, window, cx| {
                    let next = pd::set_component_property(this.doc.clone(), &this.selected.clone(), property, json!(*value));
                    this.apply(next, window, cx);
                },
            )))
            .into_any_element()
    }

    fn component_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let id = self.selected.clone();
        let mut rows: Vec<AnyElement> = fields::controls(&self.doc, &id)
            .into_iter()
            .filter_map(|control| match control.kind {
                Kind::Line | Kind::Area | Kind::Choice => self.control(&control.key, control.label, cx),
            })
            .collect();
        if pd::component_kind_of(&self.doc, &id).as_deref() == Some("list") {
            rows.push(self.component_switch("list-show-search", "Show search", "showSearch", cx));
        }
        if let Some(text) = component_hint(&self.doc, &id) {
            rows.push(hint(text, cx));
        }
        let order = pd::canvas_order(&self.doc);
        let position = order.iter().position(|item| item == &id).unwrap_or(0);
        let total = order.len();
        let mut actions = h_flex().gap_2().flex_wrap();
        if position > 0 {
            let target = position - 1;
            actions = actions.child(
                Button::new("move-element-up")
                    .outline()
                    .label("Move up")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let id = this.selected.clone();
                        this.move_element(&id, target, window, cx);
                    })),
            );
        }
        if position + 1 < total {
            let target = position + 1;
            actions = actions.child(
                Button::new("move-element-down")
                    .outline()
                    .label("Move down")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let id = this.selected.clone();
                        this.move_element(&id, target, window, cx);
                    })),
            );
        }
        actions = actions.child(
            Button::new("remove-element")
                .ghost()
                .label("Remove component")
                .on_click(cx.listener(|this, _, window, cx| this.remove_selected(window, cx))),
        );
        rows.push(actions.into_any_element());
        v_flw_stack(rows)
    }

    fn add_user_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let source = self.doc.get("source").and_then(Value::as_str).unwrap_or_default().to_owned();
        let first = pd::content_type_fields(&self.content_types, &source)
            .first()
            .map(|field| pd::field_name(field).to_owned())
            .unwrap_or_default();
        let mut next = self.doc.clone();
        let filters = next["userFilters"].as_array().cloned().unwrap_or_default();
        let mut filters = filters;
        filters.push(json!({ "type": "dropdown", "field": first }));
        next["userFilters"] = Value::Array(filters);
        self.apply(next, window, cx);
        cx.notify();
    }

    fn remove_user_filter(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let mut next = self.doc.clone();
        let mut filters = next.get("userFilters").and_then(Value::as_array).cloned().unwrap_or_default();
        if index < filters.len() {
            filters.remove(index);
        }
        if filters.is_empty() {
            if let Some(object) = next.as_object_mut() {
                object.remove("userFilters");
            }
        } else {
            next["userFilters"] = Value::Array(filters);
        }
        self.apply(next, window, cx);
        cx.notify();
    }
}

/// A component's note: how its data is loaded.
fn component_hint(doc: &Value, id: &str) -> Option<&'static str> {
    match pd::component_property(doc, id, "sourceMode").as_str() {
        Some("workflow") => Some("The list reads items from the selected workflow's output."),
        _ if pd::component_kind_of(doc, id).as_deref() == Some("list") => {
            Some("Edit the static list as a JSON array of strings or objects.")
        }
        _ if pd::component_kind_of(doc, id).as_deref() == Some("button") => {
            Some("Choose the workflow under Page properties. This button calls it with the JSON input above.")
        }
        _ => None,
    }
}

/// A column of elements with even gaps, skipping any that are not there.
fn v_flw_stack(children: Vec<AnyElement>) -> AnyElement {
    v_flex().w_full().gap_4().children(children).into_any_element()
}
