//! Pages: the pages and data views defined for each content type.
//!
//! Standalone pages can be created, edited and removed here. Data views belong to
//! their content type: they can be edited but not removed from this list.

use crate::nav::{Navigate, Route};
use crate::parts;
use ferrisflow_client::page_preview::{PreviewShape, preview_shape};
use ferrisflow_client::tables::source_label;
use ferrisflow_client::{Backend, ContentView, MenuItem, Remote};
use gpui_kit::assets::IconName;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::{Disableable as _, WindowExt as _, button::{ButtonVariant, ButtonVariants as _}, notification::NotificationType};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, Entity, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _, Render, Styled as _,
    SharedString, Task, Window, div,
    component::{
        ActiveTheme as _,
        button::Button,
        empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle},
        h_flex,
        scroll::ScrollableElement as _,
        skeleton::Skeleton,
        v_flex,
    },
};
use std::rc::Rc;

/// Pages are standalone views; they belong to this content type.
const PAGE_TYPE: &str = "core.page";

pub struct Pages {
    backend: Rc<dyn Backend>,
    views: Remote<Vec<ContentView>>,
    /// Pages that enabled plugins add, listed above the pages the app has.
    plugin_pages: Vec<MenuItem>,
    _load: Option<Task<()>>,
}

impl EventEmitter<Navigate> for Pages {}

/// The name a view type is shown under, e.g. "grid" → "Grid".
fn kind_label(view_type: &str) -> String {
    let mut chars = view_type.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => "Unknown".to_owned(),
    }
}

impl Pages {
    pub fn new(backend: Rc<dyn Backend>, cx: &mut Context<Self>) -> Self {
        let mut this = Self { backend, views: Remote::default(), plugin_pages: Vec::new(), _load: None };
        this.reload(cx);
        this
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let revision = self.views.begin();
        let backend = self.backend.clone();
        self._load = Some(cx.spawn(async move |this, cx| {
            let result = backend.content_views().await;
            // A failed read keeps the plugin pages as they were: they are a convenience, not the list.
            let mut plugin_pages = backend.plugin_menu_items().await.unwrap_or_default();
            plugin_pages.sort_by_key(|item| item.position);
            this.update(cx, |this, cx| {
                this.plugin_pages = plugin_pages;
                this.views.finish(revision, result);
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn delete(&mut self, view: &ContentView, window: &mut Window, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        let (source, id) = (view.source.clone(), view.id.clone());
        cx.spawn_in(window, async move |this, cx| {
            let result = backend.delete_content_view(&source, &id).await;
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

    fn confirm_delete(&mut self, view: &ContentView, window: &mut Window, cx: &mut Context<Self>) {
        let entity: Entity<Self> = cx.entity();
        let view = view.clone();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let (entity, view) = (entity.clone(), view.clone());
            alert
                .title(format!("Remove “{}”?", view.name))
                .description("Visitors can no longer open this page. The content it shows is not affected.")
                .confirm()
                .ok_text("Remove")
                .ok_variant(ButtonVariant::Danger)
                .show_cancel(true)
                .on_ok(move |_, window, cx| {
                    let view = view.clone();
                    entity.update(cx, |this, cx| this.delete(&view, window, cx));
                    true
                })
        });
    }

    fn render_card(&self, index: usize, view: &ContentView, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let is_page = view.source == PAGE_TYPE;
        let (record_id, for_delete) = (view.record_id, view.clone());
        v_flex()
            .id(("page", index))
            .min_w_0()
            .border_1()
            .border_color(cx.theme().border)
            .rounded_lg()
            .overflow_hidden()
            .child(preview(preview_shape(&view.view_type), cx))
            .child(
                h_flex()
                    .w_full()
                    .gap_4()
                    .p_4()
                    .justify_between()
                    .child(
                        v_flex()
                            .gap_1()
                            .min_w_0()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(
                                        div()
                                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                            .truncate()
                                            .child(view.name.clone()),
                                    )
                                    .when(view.is_default, |row| {
                                        row.child(div().text_sm().text_color(muted).child("Default"))
                                    }),
                            )
                            .child({
                                let line = format!("{} · {}", kind_label(&view.view_type), source_label(&view.source));
                                div().text_sm().text_color(muted).child(line.clone()).test_text(line)
                            }),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .when_some(record_id.filter(|_| is_page), |row, record_id| {
                                row.child(
                                    Button::new(("open-page", index))
                                        .ghost()
                                        .icon(IconName::Eye)
                                        .tooltip(format!("Open {}", view.name))
                                        .on_click(cx.listener(move |_, _, _, cx| {
                                            cx.emit(Navigate(Route::Page(record_id, Vec::new())));
                                        })),
                                )
                            })
                            .child(
                                Button::new(("edit-page", index))
                                    .ghost()
                                    .icon(IconName::SquarePen)
                                    .tooltip(format!("Edit {}", view.name))
                                    .disabled(record_id.is_none())
                                    .on_click(cx.listener(move |_, _, _, cx| {
                                        if let Some(record_id) = record_id {
                                            cx.emit(Navigate(Route::PageEdit(record_id)));
                                        }
                                    })),
                            )
                            .when(is_page, |actions| {
                                actions.child(
                                    Button::new(("remove-page", index))
                                        .ghost()
                                        .icon(IconName::Trash)
                                        .tooltip(format!("Remove {}", view.name))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.confirm_delete(&for_delete, window, cx)
                                        })),
                                )
                            }),
                    ),
            )
    }
}

/// A small outline of a page's view type, drawn from theme colours. It shows the shape of the
/// page, not its data, so the gallery loads without reading any rows.
fn preview(shape: PreviewShape, cx: &mut Context<Pages>) -> impl IntoElement {
    let bar = cx.theme().border;
    let accent = cx.theme().primary;
    let surface = cx.theme().muted;
    let frame = div().w_full().h_24().p_3().bg(surface);
    match shape {
        PreviewShape::Rows => frame.child(v_flex().gap_2().children((0..3).map(|row| {
            div().h_2().rounded_sm().bg(if row == 0 { accent } else { bar }).w_full()
        }))),
        PreviewShape::Tiles => frame.child(h_flex().gap_1().flex_wrap().children((0..4).map(|_| {
            div().size_8().rounded_sm().bg(bar)
        }))),
        PreviewShape::Lanes => frame.child(h_flex().gap_2().children((0..3).map(|lane| {
            v_flex().gap_1().flex_1().children((0..2).map(move |card| {
                let fill = if lane == 0 && card == 0 { accent } else { bar };
                div().h_4().rounded_sm().bg(fill)
            }))
        }))),
        PreviewShape::Days => frame.child(div().w_full().grid().grid_cols(7).gap_1().children((0..7).map(|_| {
            div().h_8().rounded_sm().bg(bar)
        }))),
        PreviewShape::Fields => frame.child(v_flex().gap_2().children((0..3).map(|_| {
            h_flex().gap_2().children([div().w_16().h_2().rounded_sm().bg(bar), div().flex_1().h_2().rounded_sm().bg(accent)])
        }))),
    }
}

impl Render for Pages {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = if self.views.is_first_load() {
            v_flex().gap_2().children((0..3usize).map(|_| Skeleton::new().h_16().w_full())).into_any_element()
        } else if let Some(views) = self.views.value() {
            if views.is_empty() {
                Empty::new()
                    .header(
                        EmptyHeader::new()
                            .title(EmptyTitle::new().child("No pages yet"))
                            .description(EmptyDescription::new().child(
                                "Pages and data views you define for content types appear here.",
                            )),
                    )
                    .into_any_element()
            } else {
                let mut grid = div().w_full().grid().grid_cols(2).gap_3();
                for (index, view) in views.iter().enumerate() {
                    grid = grid.child(self.render_card(index, view, cx));
                }
                grid.into_any_element()
            }
        } else {
            parts::load_error(
                "pages-error",
                self.views.error().unwrap_or_default().to_owned().into(),
                cx.listener(|this, _, _, cx| this.reload(cx)),
            )
            .into_any_element()
        };
        let mut plugin_row = h_flex().gap_2().flex_wrap();
        for item in &self.plugin_pages {
            let Some(route) = Route::from_path(&item.path) else { continue };
            let id = SharedString::from(format!("plugin-page-{}-{}", item.plugin_uid, item.path));
            plugin_row = plugin_row.child(
                Button::new(id)
                    .outline()
                    .icon(IconName::Plug)
                    .label(item.label.clone())
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(Navigate(route.clone())))),
            );
        }
        let plugin_section = (!self.plugin_pages.is_empty()).then(|| {
            v_flex()
                .gap_2()
                .pb_4()
                .child(div().font_weight(gpui_kit::FontWeight::SEMIBOLD).child("Your pages"))
                .child(plugin_row)
        });
        v_flex()
            .size_full()
            .child(parts::page_header(
                "Pages",
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("refresh-pages")
                            .outline()
                            .icon(IconName::RefreshCw)
                            .label("Refresh")
                            .on_click(cx.listener(|this, _, _, cx| this.reload(cx))),
                    )
                    .child(
                        Button::new("new-page")
                            .primary()
                            .icon(IconName::Plus)
                            .label("New page")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(Navigate(Route::PageNew)))),
                    ),
                cx,
            ))
            .child(
                v_flex()
                    .id("pages-body")
                    .flex_1()
                    .min_h_0()
                    .p_6()
                    .overflow_y_scrollbar()
                    .children(plugin_section)
                    .child(body),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn view_types_read_as_titles() {
        assert_eq!(kind_label("grid"), "Grid");
        assert_eq!(kind_label("kanban"), "Kanban");
        assert_eq!(kind_label(""), "Unknown");
    }
}
