//! Installed plugins: see what each one provides, turn it on or off, remove it.

use crate::parts;
use ferrisflow_client::{Backend, Plugin, Remote};
use gpui_kit::assets::IconName;
use gpui_kit::component::Disableable as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _, Render, Styled as _, Task, Window, div,
    component::{
        ActiveTheme as _, WindowExt as _,
        button::{Button, ButtonVariants as _},
        empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle},
        h_flex,
        notification::NotificationType,
        scroll::ScrollableElement as _,
        skeleton::Skeleton,
        switch::Switch,
        v_flex,
    },
};
use serde_json::Value;
use std::rc::Rc;

pub struct Plugins {
    backend: Rc<dyn Backend>,
    plugins: Remote<Vec<Plugin>>,
    /// The plugin being changed, so it can't be changed twice at once.
    busy: Option<String>,
    _load: Option<Task<()>>,
}

/// How many entries the manifest lists under `key`.
fn count(manifest: &Value, key: &str) -> usize {
    manifest[key].as_array().map_or(0, Vec::len)
}

/// "2 views · 1 menu item", or nothing when the plugin adds none.
fn provides(plugin: &Plugin) -> String {
    let manifest = &plugin.manifest;
    let menu = count(manifest, "menuItems") + count(manifest, "menu_items");
    let parts: Vec<String> = [
        (count(manifest, "views"), "view"),
        (count(manifest, "pages"), "page"),
        (menu, "menu item"),
    ]
    .into_iter()
    .filter(|(number, _)| *number > 0)
    .map(|(number, noun)| format!("{number} {noun}{}", if number == 1 { "" } else { "s" }))
    .collect();
    parts.join(" · ")
}

impl Plugins {
    pub fn new(backend: Rc<dyn Backend>, cx: &mut Context<Self>) -> Self {
        let mut this = Self { backend, plugins: Remote::default(), busy: None, _load: None };
        this.reload(cx);
        this
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let revision = self.plugins.begin();
        let backend = self.backend.clone();
        self._load = Some(cx.spawn(async move |this, cx| {
            let result = backend.plugins().await;
            this.update(cx, |this, cx| {
                this.plugins.finish(revision, result);
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn set_enabled(&mut self, uid: String, enabled: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        self.busy = Some(uid.clone());
        cx.notify();
        let backend = self.backend.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = backend.set_plugin_enabled(&uid, enabled).await;
            this.update_in(cx, |this, window, cx| {
                this.busy = None;
                if let Err(error) = result {
                    window.push_notification((NotificationType::Error, error.message().to_owned()), cx);
                }
                this.reload(cx);
            })
            .ok();
        })
        .detach();
    }

    fn confirm_delete(&mut self, plugin: &Plugin, window: &mut Window, cx: &mut Context<Self>) {
        let (uid, name) = (plugin.uid.clone(), plugin.name.clone());
        let view = cx.entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let (view, uid) = (view.clone(), uid.clone());
            alert
                .title(format!("Remove “{name}”?"))
                .description("Its pages, views and workflows stop being available. You can install it again later.")
                .confirm()
                .ok_text("Remove")
                .show_cancel(true)
                .on_ok(move |_, window, cx| {
                    let uid = uid.clone();
                    view.update(cx, |this, cx| this.delete(uid, window, cx));
                    true
                })
        });
    }

    fn delete(&mut self, uid: String, window: &mut Window, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = backend.delete_plugin(&uid).await;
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

    fn render_row(&self, index: usize, plugin: &Plugin, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let (uid, for_delete) = (plugin.uid.clone(), plugin.clone());
        let busy = self.busy.as_deref() == Some(plugin.uid.as_str());
        let builtin = plugin.is_builtin();
        h_flex()
            .id(("plugin", index))
            .w_full()
            .gap_4()
            .p_4()
            .justify_between()
            .border_1()
            .border_color(cx.theme().border)
            .rounded_lg()
            .child(
                v_flex()
                    .gap_1()
                    .min_w_0()
                    .child(
                        h_flex()
                            .gap_2()
                            .child(div().font_weight(gpui_kit::FontWeight::SEMIBOLD).child(plugin.name.clone()))
                            .child(div().text_sm().text_color(muted).child(format!("v{}", plugin.version)))
                            .when(builtin, |row| row.child(div().text_sm().text_color(muted).child("Built in"))),
                    )
                    .when_some(plugin.description.clone().filter(|text| !text.is_empty()), |column, text| {
                        column.child(div().text_color(muted).child(text))
                    })
                    .when(!provides(plugin).is_empty(), |column| {
                        column.child(div().text_sm().text_color(muted).child(provides(plugin)))
                    }),
            )
            .child(
                h_flex()
                    .gap_3()
                    .child(
                        Switch::new(("plugin-enabled", index))
                            .checked(plugin.enabled)
                            .disabled(busy || (builtin && plugin.enabled))
                            .tooltip(if builtin { "Built-in plugins stay on" } else { "Turn this plugin on or off" })
                            .on_change(cx.listener(move |this, checked, window, cx| {
                                this.set_enabled(uid.clone(), *checked, window, cx)
                            })),
                    )
                    .when(!builtin, |row| {
                        row.child(
                            Button::new(("remove-plugin", index))
                                .ghost()
                                .icon(IconName::Trash)
                                .tooltip(format!("Remove {}", plugin.name))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.confirm_delete(&for_delete, window, cx)
                                })),
                        )
                    }),
            )
    }
}

impl Render for Plugins {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = if self.plugins.is_first_load() {
            v_flex().gap_2().children((0..3usize).map(|_| Skeleton::new().h_16().w_full())).into_any_element()
        } else if let Some(plugins) = self.plugins.value() {
            if plugins.is_empty() {
                Empty::new()
                    .header(
                        EmptyHeader::new()
                            .title(EmptyTitle::new().child("No plugins installed"))
                            .description(EmptyDescription::new().child("Installed plugins appear here.")),
                    )
                    .into_any_element()
            } else {
                let mut rows = v_flex().gap_3();
                for (index, plugin) in plugins.iter().enumerate() {
                    rows = rows.child(self.render_row(index, plugin, cx));
                }
                rows.into_any_element()
            }
        } else {
            parts::load_error(
                "plugins-error",
                self.plugins.error().unwrap_or_default().to_owned().into(),
                cx.listener(|this, _, _, cx| this.reload(cx)),
            )
            .into_any_element()
        };
        v_flex()
            .size_full()
            .child(parts::page_header(
                "Plugins",
                Button::new("refresh-plugins")
                    .outline()
                    .icon(IconName::RefreshCw)
                    .label("Refresh")
                    .on_click(cx.listener(|this, _, _, cx| this.reload(cx))),
                cx,
            ))
            .child(v_flex().id("plugins-body").flex_1().min_h_0().p_6().overflow_y_scrollbar().child(body))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plugin(manifest: Value) -> Plugin {
        Plugin {
            uid: "p".into(),
            name: "P".into(),
            version: "1".into(),
            description: None,
            manifest,
            source_url: None,
            enabled: true,
        }
    }

    #[test]
    fn summarises_what_a_plugin_provides() {
        let manifest = serde_json::json!({ "views": [{}, {}], "menuItems": [{}] });
        assert_eq!(provides(&plugin(manifest)), "2 views · 1 menu item");
        assert_eq!(provides(&plugin(serde_json::json!({}))), "");
    }
}
