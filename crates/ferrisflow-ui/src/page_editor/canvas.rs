//! The canvas: the page's elements in order, each one as it will look to visitors.

use super::fields::{self, CONTENT, PAGE};
use super::{DragChip, DraggedElement, Mode, PageEditor};
use crate::images;
use ferrisflow_client::page_document::{self as pd, component_label, component_property, view_kind_label};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle},
    input::Input,
    h_flex,
    text::TextView,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use serde_json::Value;

impl PageEditor {
    /// The whole canvas: the add button, then the elements, or an empty state.
    pub(super) fn canvas(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let editable = self.mode == Mode::Build;
        let order = pd::canvas_order(&self.doc);
        let mut column = v_flex().w_full().gap_3();
        if editable {
            let grid_label = if self.show_grid { "Hide grid" } else { "Show grid" };
            column = column.child(
                h_flex()
                    .justify_between()
                    .child(
                        Button::new("page-properties")
                            .outline()
                            .label("Page properties")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.select(PAGE.to_owned(), window, cx)
                            })),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("page-toggle-grid")
                                    .outline()
                                    .label(grid_label)
                                    .on_click(cx.listener(|this, _, _, cx| this.toggle_grid(cx))),
                            )
                            .child(
                                Button::new("page-add-element")
                                    .primary()
                                    .icon(IconName::Plus)
                                    .label("Add…")
                                    .on_click(cx.listener(|this, _, window, cx| this.open_add_dialog(window, cx))),
                            ),
                    ),
            );
        }
        if editable && self.show_grid {
            // The grid is an outline of the canvas's column, so the page's bounds show while building.
            column = column.p_2().border_1().border_dashed().border_color(cx.theme().border).rounded_md();
        }
        if order.is_empty() {
            return column.child(
                Empty::new().header(
                    EmptyHeader::new()
                        .title(EmptyTitle::new().child("Nothing on this page yet"))
                        .description(EmptyDescription::new().child(if self.viewing {
                            "Whatever is added to it appears here."
                        } else {
                            "Add a component to start building."
                        })),
                ),
            );
        }
        let total = order.len();
        for (index, id) in order.iter().enumerate() {
            column = column.child(self.element(index, total, id, editable, cx));
        }
        column
    }

    /// One canvas element. Building, it selects on click and moves when dragged onto another.
    fn element(
        &self, index: usize, total: usize, id: &str, editable: bool, cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let selected = editable && self.selected == id;
        let is_content = id == CONTENT;
        let label: String = if is_content {
            view_kind_label(&fields::visualization(&self.doc)).to_owned()
        } else {
            component_label(pd::component_kind_of(&self.doc, id).as_deref().unwrap_or_default()).to_owned()
        };
        let element = div()
            .id(SharedString::from(format!("page-element-{id}")))
            .w_full()
            .p_3()
            .rounded_md()
            .when(!self.viewing, |element| {
                element.border_1().border_color(if selected { cx.theme().primary } else { cx.theme().background })
            })
            .when(editable, |element| {
                let (click_id, drop_id) = (id.to_owned(), id.to_owned());
                let entity = cx.entity();
                element
                    .on_click(cx.listener(move |this, _, window, cx| this.select(click_id.clone(), window, cx)))
                    .on_drag(DraggedElement(id.to_owned()), |dragged, _, _, cx| {
                        cx.new(|_| DragChip(dragged.0.clone()))
                    })
                    .on_drop(move |dragged: &DraggedElement, window, cx| {
                        if dragged.0 != drop_id {
                            let target = index;
                            entity.update(cx, |this, cx| {
                                this.move_element(&dragged.0, target, window, cx);
                            });
                        }
                    })
            })
            .child(if editable {
                // The handle is the visible way to take hold of an element; it names the element.
                h_flex()
                    .justify_between()
                    .items_center()
                    .pb_1()
                    .child(if selected {
                        h_flex()
                            .gap_2()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(label.clone())
                            .child(format!("{}/{}", index + 1, total))
                            .into_any_element()
                    } else {
                        div().into_any_element()
                    })
                    .child(
                        Button::new(SharedString::from(format!("drag-{id}")))
                            .ghost()
                            .icon(IconName::GripVertical)
                            .tooltip(format!("Drag {label}")),
                    )
                    .into_any_element()
            } else if selected {
                h_flex()
                    .gap_2()
                    .pb_1()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(label)
                    .child(format!("{}/{}", index + 1, total))
                    .into_any_element()
            } else {
                div().into_any_element()
            })
            .child(if is_content {
                self.content_preview(cx)
            } else {
                self.component_preview(id, editable, cx)
            });
        element
    }

    fn open_add_dialog(&mut self, window: &mut gpui_kit::Window, cx: &mut Context<Self>) {
        let editor = cx.entity();
        window.open_dialog(cx, move |dialog, _, _| {
            let editor = editor.clone();
            let mut options = gpui_kit::component::v_flex().gap_2();
            for spec in pd::COMPONENTS {
                let editor = editor.clone();
                let kind = spec.kind;
                options = options.child(
                    Button::new(SharedString::from(format!("add-{kind}")))
                        .outline()
                        .w_full()
                        .justify_start()
                        .label(format!("{} · {}", spec.label, spec.description))
                        .on_click(move |_, window, cx| {
                            editor.update(cx, |this, cx| this.add_element(kind, window, cx));
                            window.close_dialog(cx);
                        }),
                );
            }
            dialog.title("Add component").w(px(420.)).child(options)
        });
    }

    /// The live content a data view shows: its table, form, board, gallery or calendar.
    pub(super) fn content_preview(&self, cx: &mut Context<Self>) -> AnyElement {
        super::view_preview::render(self, cx)
    }

    /// A catalog component as it will look to visitors.
    fn component_preview(&self, id: &str, editable: bool, cx: &mut Context<Self>) -> AnyElement {
        let kind = pd::component_kind_of(&self.doc, id).unwrap_or_default();
        let text = |key: &str| -> String {
            match component_property(&self.doc, id, key) {
                Value::String(text) => text,
                _ => String::new(),
            }
        };
        match kind.as_str() {
            "heading" => div()
                .text_2xl()
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .child(text("text"))
                .into_any_element(),
            "text" => div().child(text("text")).into_any_element(),
            "html" => TextView::html(SharedString::from(format!("page-html-{id}")), text("html")).into_any_element(),
            "divider" => div().h(px(1.)).w_full().bg(cx.theme().border).into_any_element(),
            "spacer" => {
                let height = component_property(&self.doc, id, "height").as_u64().unwrap_or(24);
                div().h(px(height as f32)).into_any_element()
            }
            "image" => {
                let src = text("src");
                let caption = text("caption");
                let alt = text("alt");
                let figure = v_flex().gap_1().w_full();
                let picture = if let Some(picture) = images::picture(&src, self.backend.as_ref()) {
                    picture.w_full().max_h(px(360.)).into_any_element()
                } else {
                    div()
                        .p_6()
                        .rounded_md()
                        .bg(cx.theme().muted)
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(if alt.is_empty() && self.viewing {
                            "Image".to_owned()
                        } else if alt.is_empty() {
                            "Choose an image URL in Properties".to_owned()
                        } else {
                            format!("Image: {alt}")
                        })
                        .into_any_element()
                };
                figure
                    .child(picture)
                    .when(!caption.is_empty(), |figure| {
                        figure.child(div().text_sm().text_color(cx.theme().muted_foreground).child(caption))
                    })
                    .into_any_element()
            }
            "list" => self.list_preview(id, cx),
            "button" => self.button_preview(id, editable, cx),
            _ => div().into_any_element(),
        }
    }

    fn list_preview(&self, id: &str, cx: &mut Context<Self>) -> AnyElement {
        let title = match component_property(&self.doc, id, "title") {
            Value::String(text) => text,
            _ => String::new(),
        };
        let item_label = match component_property(&self.doc, id, "itemLabel") {
            Value::String(text) => text,
            _ => "name".to_owned(),
        };
        let workflow_mode = component_property(&self.doc, id, "sourceMode").as_str() == Some("workflow");
        let show_search = component_property(&self.doc, id, "showSearch").as_bool().unwrap_or(false);
        let muted = cx.theme().muted_foreground;
        let rows: Result<Vec<Value>, String> = if workflow_mode {
            match self.lists.get(id) {
                _ if !self.is_stored() => Ok(Vec::new()),
                Some(list) if list.value().is_some() => Ok(list.value().cloned().unwrap_or_default()),
                Some(list) => match list.error() {
                    Some(message) => Err(message.to_owned()),
                    None => Ok(Vec::new()),
                },
                None => Ok(Vec::new()),
            }
        } else {
            match component_property(&self.doc, id, "itemsJson") {
                Value::String(text) => pd::static_items(&text),
                _ => Ok(Vec::new()),
            }
        };
        let search = self.list_searches.get(id).filter(|_| show_search).map(|held| held.state.clone());
        let query = search.as_ref().map(|state| state.read(cx).value().to_string()).unwrap_or_default();
        let rows = rows.map(|rows| pd::filter_items(rows, &item_label, &query));
        let mut section = v_flex().gap_2().w_full().child(div().font_weight(gpui_kit::FontWeight::SEMIBOLD).child(title));
        if let Some(search) = search {
            section = section.child(Input::new(&search).aria_label("Search list"));
        }
        if workflow_mode && !self.is_stored() {
            return section
                .child(div().text_sm().text_color(muted).child("Save this page to preview the workflow-backed list."))
                .into_any_element();
        }
        match rows {
            Err(message) => section.child(div().text_sm().text_color(cx.theme().danger).child(message)),
            Ok(rows) if rows.is_empty() => section.child(div().text_sm().text_color(muted).child(if workflow_mode {
                "The workflow returned no items."
            } else {
                if self.viewing { "No list items." } else { "No list items. Add items in Properties." }
            })),
            Ok(rows) => section.children(rows.iter().map(|item| {
                div()
                    .py_1()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(pd::list_item_text(item, &item_label))
            })),
        }
        .into_any_element()
    }

    fn button_preview(&self, id: &str, editable: bool, cx: &mut Context<Self>) -> AnyElement {
        let label = match component_property(&self.doc, id, "label") {
            Value::String(text) => text,
            _ => String::new(),
        };
        let quiet = component_property(&self.doc, id, "variant").as_str() == Some("quiet");
        let action = component_property(&self.doc, id, "action").as_str().unwrap_or("none").to_owned();
        let href = component_property(&self.doc, id, "href").as_str().unwrap_or_default().to_owned();
        let event_json = match component_property(&self.doc, id, "eventJson") {
            Value::String(text) => text,
            _ => "{}".to_owned(),
        };
        let button_id = SharedString::from(format!("page-button-{id}"));
        let base = Button::new(button_id).label(label);
        let base = if quiet { base.outline() } else { base.primary() };
        match action.as_str() {
            "workflow" => {
                let workflow_set = self.doc.pointer("/workflows/pageAction/workflow").is_some();
                let enabled = !editable && !self.viewing && self.is_stored() && workflow_set && !self.action.running;
                let entity: Entity<Self> = cx.entity();
                let column = v_flex().gap_2().items_start().child(base.disabled(!enabled).on_click(
                    move |_, _, cx| {
                        let event = event_json.clone();
                        entity.update(cx, |this, cx| this.run_page_action(&event, cx));
                    },
                ));
                let column = if self.viewing {
                    column.child(div().text_xs().text_color(cx.theme().muted_foreground).child("Sign in to use this."))
                } else if !workflow_set {
                    column.child(div().text_xs().text_color(cx.theme().muted_foreground).child(
                        "Choose a page workflow in Page properties to enable this action.",
                    ))
                } else {
                    column
                };
                let column = match (&self.action.output, &self.action.error) {
                    (_, Some(message)) => column.child(div().text_sm().text_color(cx.theme().danger).child(message.clone())),
                    (Some(output), None) => column.child(
                        div()
                            .p_3()
                            .rounded_md()
                            .bg(cx.theme().muted)
                            .font_family(cx.theme().mono_font_family.clone())
                            .text_xs()
                            .child(output.clone()),
                    ),
                    _ => column,
                };
                column.into_any_element()
            }
            "link" if !href.is_empty() => {
                let link = href.clone();
                let enabled = !editable;
                base.disabled(!enabled)
                    .on_click(move |_, _, cx| cx.open_url(&link))
                    .into_any_element()
            }
            _ => base.disabled(true).into_any_element(),
        }
    }
}
