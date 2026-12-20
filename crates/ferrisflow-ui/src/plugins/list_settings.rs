//! The settings dialog of a plugin's workflow list: which controls it offers, how it sorts and
//! which columns it shows.

use super::view_model::{ListField, ListView, PAGE_SIZES};
use crate::parts::{self, ChoiceState};
use gpui_kit::assets::IconName;
use gpui_kit::component::Disableable as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Window, div,
    component::{
        ActiveTheme as _, Sizable as _,
        button::{Button, ButtonVariants as _},
        form::Field,
        h_flex,
        input::{Input, InputState},
        scroll::ScrollableElement as _,
        select::Select,
        switch::Switch,
        v_flex,
    },
};

/// A column being edited. Its label is a text field; the rest is plain state.
struct FieldRow {
    name: String,
    label: Entity<InputState>,
    sortable: bool,
}

pub struct ListSettings {
    config: ListView,
    fields: Vec<FieldRow>,
    page_size: ChoiceState,
    sort: ChoiceState,
    order: ChoiceState,
}

impl ListSettings {
    pub fn new(config: ListView, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let sizes: Vec<String> = PAGE_SIZES.iter().map(usize::to_string).collect();
        let size_items: Vec<(&str, &str)> = sizes.iter().map(|size| (size.as_str(), size.as_str())).collect();
        let page_size = parts::choice_state(&size_items, &config.page_size.to_string(), window, cx);
        let sort = parts::choice_state(
            &[("name", "Workflow"), ("description", "Description"), ("active", "Status")],
            &config.sort,
            window,
            cx,
        );
        let order = parts::choice_state(
            &[("asc", "Ascending"), ("desc", "Descending")],
            if config.descending { "desc" } else { "asc" },
            window,
            cx,
        );
        let fields = config
            .fields
            .iter()
            .map(|field| {
                let label = field.label.clone();
                FieldRow {
                    name: field.name.clone(),
                    label: cx.new(|cx| {
                        let mut state = InputState::new(window, cx).placeholder("Column title");
                        state.set_value(label, window, cx);
                        state
                    }),
                    sortable: field.sortable,
                }
            })
            .collect();
        Self { config, fields, page_size, sort, order }
    }

    /// The list as it is now set up.
    pub fn collect(&self, cx: &App) -> ListView {
        let chosen = |state: &ChoiceState| state.read(cx).selected_value().map(|value| value.to_string()).unwrap_or_default();
        ListView {
            search: self.config.search,
            filters: self.config.filters,
            bulk: self.config.bulk,
            page_size: chosen(&self.page_size).parse().unwrap_or(self.config.page_size),
            sort: chosen(&self.sort),
            descending: chosen(&self.order) == "desc",
            fields: self
                .fields
                .iter()
                .map(|field| {
                    let label = field.label.read(cx).value().trim().to_owned();
                    ListField {
                        name: field.name.clone(),
                        label: if label.is_empty() { field.name.clone() } else { label },
                        sortable: field.sortable,
                    }
                })
                .collect(),
        }
    }

    fn move_field(&mut self, index: usize, by: isize, cx: &mut Context<Self>) {
        let target = index.checked_add_signed(by).filter(|target| *target < self.fields.len());
        if let Some(target) = target {
            self.fields.swap(index, target);
            cx.notify();
        }
    }

    fn add_status(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let label = cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder("Column title");
            state.set_value("Status", window, cx);
            state
        });
        self.fields.push(FieldRow { name: "active".to_owned(), label, sortable: true });
        cx.notify();
    }

    fn render_field(&self, index: usize, field: &FieldRow, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let id = |kind: &str| SharedString::from(format!("{kind}-{}", field.name));
        let last = self.fields.len().saturating_sub(1);
        h_flex()
            .id(id("list-field"))
            .gap_2()
            .items_center()
            .child(div().w_24().flex_none().text_color(cx.theme().muted_foreground).child(field.name.clone()))
            .child(div().flex_1().min_w_0().child(Input::new(&field.label).small().aria_label("Column title")))
            .child(
                Switch::new(id("list-field-sortable"))
                    .label("Sortable")
                    .checked(field.sortable)
                    .on_change(cx.listener(move |this, checked, _, cx| {
                        if let Some(field) = this.fields.get_mut(index) {
                            field.sortable = *checked;
                            cx.notify();
                        }
                    })),
            )
            .child(
                Button::new(id("list-field-up"))
                    .ghost()
                    .small()
                    .icon(IconName::ArrowUp)
                    .tooltip("Move up")
                    .disabled(index == 0)
                    .on_click(cx.listener(move |this, _, _, cx| this.move_field(index, -1, cx))),
            )
            .child(
                Button::new(id("list-field-down"))
                    .ghost()
                    .small()
                    .icon(IconName::ArrowDown)
                    .tooltip("Move down")
                    .disabled(index == last)
                    .on_click(cx.listener(move |this, _, _, cx| this.move_field(index, 1, cx))),
            )
            .child(
                Button::new(id("list-field-remove"))
                    .ghost()
                    .small()
                    .icon(IconName::Trash)
                    .tooltip("Remove column")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if index < this.fields.len() {
                            this.fields.remove(index);
                            cx.notify();
                        }
                    })),
            )
    }
}

impl Render for ListSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let toggle = |id: &'static str, label: &'static str, checked: bool, apply: fn(&mut ListView, bool), cx: &mut Context<Self>| {
            Switch::new(id).label(label).checked(checked).on_change(cx.listener(move |this, value, _, cx| {
                apply(&mut this.config, *value);
                cx.notify();
            }))
        };
        let can_add_status = !self.fields.iter().any(|field| field.name == "active");
        let rows: Vec<_> = self
            .fields
            .iter()
            .enumerate()
            .map(|(index, field)| self.render_field(index, field, cx))
            .collect();
        v_flex()
            .id("list-settings")
            .max_h(gpui_kit::px(480.))
            .overflow_y_scrollbar()
            .gap_4()
            .child(
                v_flex()
                    .gap_2()
                    .child(div().font_weight(gpui_kit::FontWeight::SEMIBOLD).child("Controls"))
                    .child(toggle("setting-search", "Search", self.config.search, |view, value| view.search = value, cx))
                    .child(toggle("setting-filters", "Status filter", self.config.filters, |view, value| view.filters = value, cx))
                    .child(toggle(
                        "setting-bulk",
                        "Row selection",
                        self.config.bulk,
                        |view, value| view.bulk = value,
                        cx,
                    )),
            )
            .child(
                h_flex()
                    .gap_3()
                    .child(div().flex_1().child(Field::new().label("Rows per page").child(Select::new(&self.page_size))))
                    .child(div().flex_1().child(Field::new().label("Sort by").child(Select::new(&self.sort))))
                    .child(div().flex_1().child(Field::new().label("Order").child(Select::new(&self.order)))),
            )
            .child(
                v_flex()
                    .gap_2()
                    .child(div().font_weight(gpui_kit::FontWeight::SEMIBOLD).child("Columns"))
                    .children(rows)
                    .when_some(can_add_status.then_some(()), |column, _| {
                        column.child(
                            h_flex().child(
                                Button::new("add-status-column")
                                    .outline()
                                    .small()
                                    .icon(IconName::Plus)
                                    .label("Add status column")
                                    .on_click(cx.listener(|this, _, window, cx| this.add_status(window, cx))),
                            ),
                        )
                    }),
            )
    }
}

