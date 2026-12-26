//! Installed plugins: see what each one provides, turn it on or off, remove it.

use crate::nav::{Navigate, Route};
use crate::{parts, plugin_menu};
use ferrisflow_client::plugin_contents::package_preview;
use ferrisflow_client::{Backend, Plugin, Remote};
use gpui_kit::assets::IconName;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::Disableable as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AppContext as _, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    Styled as _, Task, Window, div,
    component::{
        ActiveTheme as _, Sizable as _, WindowExt as _,
        button::{Button, ButtonVariants as _},
        dialog::DialogButtonProps,
        empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyTitle},
        form::Field,
        h_flex,
        input::{Input, InputState, Textarea, TextareaState},
        notification::NotificationType,
        scroll::ScrollableElement as _,
        skeleton::Skeleton,
        switch::Switch,
        v_flex,
    },
};
use serde_json::Value;
use std::rc::Rc;

pub mod content_type;
pub mod data_table;
pub mod detail;
pub mod list_settings;
pub mod novel;
pub mod view;
pub mod view_model;
pub mod workflow_list;

impl EventEmitter<Navigate> for Plugins {}

/// Shown before installing a plugin that is public from the start.
const PUBLIC_NOTE: &str = "It is public: anyone can view its pages without signing in.";

pub struct Plugins {
    backend: Rc<dyn Backend>,
    plugins: Remote<Vec<Plugin>>,
    /// The plugin being changed, so it can't be changed twice at once.
    busy: Option<String>,
    _load: Option<Task<()>>,
}

/// Where an imported plugin comes from: an HTTPS URL that serves a bundle, or a pasted package.
#[derive(Clone)]
enum PluginSource {
    Url(String),
    Package(Value),
}

/// Fills the package box from a chosen JSON file, or from a chosen plugin folder.
#[cfg(not(target_family = "wasm"))]
fn choose_package(target: Entity<TextareaState>, folder: bool, window: &mut Window, cx: &mut gpui_kit::App) {
    let picked = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
        files: !folder,
        directories: folder,
        multiple: false,
        prompt: None,
    });
    window
        .spawn(cx, async move |cx| {
            let Ok(Ok(Some(paths))) = picked.await else { return };
            let Some(path) = paths.first() else { return };
            let text = if folder {
                read_plugin_folder(path)
            } else {
                std::fs::read_to_string(path).map_err(|error| error.to_string())
            };
            cx.update(|window, cx| match text {
                Ok(text) => target.update(cx, |state, cx| state.set_value(text, window, cx)),
                Err(error) => window.push_notification((NotificationType::Error, format!("Couldn’t read that. {error}")), cx),
            })
            .ok();
        })
        .detach();
}

/// Packs a plugin folder into one package: its `plugin.json` is the manifest, and every other
/// file in the folder is bundled under its relative path. Hidden entries such as `.git` are left out.
#[cfg(not(target_family = "wasm"))]
fn read_plugin_folder(root: &std::path::Path) -> Result<String, String> {
    let manifest = std::fs::read_to_string(root.join("plugin.json"))
        .map_err(|_| "The folder has no plugin.json at its top level.".to_owned())?;
    let mut package = match serde_json::from_str::<Value>(&manifest) {
        Ok(Value::Object(map)) => map,
        _ => return Err("plugin.json must be a JSON object.".to_owned()),
    };
    let mut files = serde_json::Map::new();
    collect_plugin_files(root, root, &mut files)?;
    package.insert("files".to_owned(), Value::Object(files));
    serde_json::to_string(&package).map_err(|error| error.to_string())
}

#[cfg(not(target_family = "wasm"))]
fn collect_plugin_files(
    root: &std::path::Path, dir: &std::path::Path, files: &mut serde_json::Map<String, Value>,
) -> Result<(), String> {
    let entries = std::fs::read_dir(dir).map_err(|error| error.to_string())?;
    for entry in entries {
        let entry = entry.map_err(|error| error.to_string())?;
        if entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        let file_type = entry.file_type().map_err(|error| error.to_string())?;
        let path = entry.path();
        if file_type.is_dir() {
            collect_plugin_files(root, &path, files)?;
        } else if file_type.is_file() {
            if files.len() >= 100 {
                return Err("A plugin bundle may contain at most 100 files.".to_owned());
            }
            let relative = path.strip_prefix(root).map_err(|error| error.to_string())?;
            let key = relative.components().map(|part| part.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
            let text = std::fs::read_to_string(&path).map_err(|_| format!("{key} isn’t a text file."))?;
            files.insert(key, Value::String(text));
        }
    }
    Ok(())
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
        (count(manifest, "themes"), "theme"),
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
                // A plugin may bring designs, so the list of designs follows the plugins.
                plugin_menu::changed(this.backend.clone(), cx);
            })
            .ok();
        })
        .detach();
    }

    /// Ask for a plugin URL, or a pasted package, then install it. A URL wins when both are filled in.
    fn ask_to_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let url = cx.new(|cx| InputState::new(window, cx).placeholder("https://example.com/plugin.json"));
        let package = cx.new(|cx| TextareaState::new(window, cx).rows(10));
        let plugins = cx.entity();
        window.open_dialog(cx, move |dialog, _, _| {
            let (plugins, url, package) = (plugins.clone(), url.clone(), package.clone());
            #[allow(unused_mut)]
            let mut form = v_flex()
                .gap_3()
                .child(Field::new().label("Plugin URL").child(Input::new(&url).aria_label("Plugin URL")))
                .child(
                    Field::new()
                        .label("Or paste a package")
                        .child(Textarea::new(&package).aria_label("Plugin package JSON")),
                );
            #[cfg(not(target_family = "wasm"))]
            {
                let (file_target, folder_target) = (package.clone(), package.clone());
                form = form.child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("choose-plugin-file")
                                .outline()
                                .icon(IconName::File)
                                .label("Choose a file…")
                                .on_click(move |_, window, cx| choose_package(file_target.clone(), false, window, cx)),
                        )
                        .child(
                            Button::new("choose-plugin-folder")
                                .outline()
                                .icon(IconName::Folder)
                                .label("Choose a folder…")
                                .on_click(move |_, window, cx| choose_package(folder_target.clone(), true, window, cx)),
                        ),
                );
            }
            dialog
                .title("Import plugin")
                .w(gpui_kit::px(576.))
                .child(form)
                .button_props(DialogButtonProps::default().ok_text("Import"))
                .footer(parts::confirm_footer("Import"))
                .on_ok(move |_, window, cx| {
                    let link = url.read(cx).value().trim().to_owned();
                    let raw = package.read(cx).value().trim().to_owned();
                    let source = if !link.is_empty() {
                        PluginSource::Url(link)
                    } else if raw.is_empty() {
                        window.push_notification(
                            (NotificationType::Warning, "Enter a plugin URL or paste a package to import it."),
                            cx,
                        );
                        return false;
                    } else {
                        match serde_json::from_str::<Value>(&raw) {
                            Ok(value) if value.is_object() => PluginSource::Package(value),
                            _ => {
                                window.push_notification(
                                    (NotificationType::Error, "Couldn’t import. The pasted package must be a JSON object."),
                                    cx,
                                );
                                return false;
                            }
                        }
                    };
                    plugins.update(cx, |this, cx| this.preview(source, window, cx));
                    true
                })
        });
    }

    /// Reads what the package adds and asks before installing it, so nothing lands unseen.
    fn preview(&mut self, source: PluginSource, window: &mut Window, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        cx.spawn_in(window, async move |this, cx| {
            let package = match &source {
                PluginSource::Package(package) => Ok(package.clone()),
                PluginSource::Url(url) => match backend.fetch_workflow_url(url).await {
                    Ok(text) => serde_json::from_str::<Value>(&text)
                        .map_err(|_| "The address didn’t serve a JSON plugin package.".to_owned()),
                    Err(error) => Err(error.message().to_owned()),
                },
            };
            this.update_in(cx, |_, window, cx| {
                let preview = package.as_ref().ok().and_then(package_preview);
                let Some(preview) = preview else {
                    let reason = package.err().unwrap_or_else(|| "The package has no plugin name or id.".to_owned());
                    window.push_notification((NotificationType::Error, format!("Couldn’t import. {reason}")), cx);
                    return;
                };
                let view = cx.entity();
                let title = format!("Install “{}”{}?", preview.name, if preview.version.is_empty() {
                    String::new()
                } else {
                    format!(" v{}", preview.version)
                });
                let description = match preview.summary() {
                    Some(summary) => format!("It adds {summary}."),
                    None => "It adds no workflows, tables or pages of its own.".to_owned(),
                };
                let public = preview.public;
                window.open_alert_dialog(cx, move |alert, _, _| {
                    let (view, source) = (view.clone(), source.clone());
                    alert
                        .title(title.clone())
                        // Recorded so the end-to-end tests can read what the install would add.
                        .description(
                            v_flex().gap_2().child(div().child(description.clone()).test_text(description.clone())).when(
                                public,
                                |text| text.child(div().child(PUBLIC_NOTE).test_text(PUBLIC_NOTE)),
                            ),
                        )
                        .confirm()
                        .ok_text("Install")
                        .show_cancel(true)
                        .on_ok(move |_, window, cx| {
                            let source = source.clone();
                            view.update(cx, |this, cx| this.import(source, window, cx));
                            true
                        })
                });
            })
            .ok();
        })
        .detach();
    }

    fn import(&mut self, source: PluginSource, window: &mut Window, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        cx.spawn_in(window, async move |this, cx| {
            let installed = match source {
                PluginSource::Url(url) => backend.import_plugin_url(&url).await,
                PluginSource::Package(package) => backend.install_plugin(&package).await,
            };
            this.update_in(cx, |this, window, cx| match installed {
                Ok(plugin) => {
                    window.push_notification((NotificationType::Success, format!("Installed {}.", plugin.name)), cx);
                    this.reload(cx);
                    // A plugin may bring designs, so the list of designs follows the plugins.
                    plugin_menu::changed(this.backend.clone(), cx);
                    // The plugin's own screen lists everything it added, with links.
                    cx.emit(Navigate(Route::PluginDetail(plugin.uid.clone())));
                }
                Err(error) => window.push_notification(
                    (NotificationType::Error, format!("Couldn’t import. {}", error.message())),
                    cx,
                ),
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
                // A plugin may bring designs, so the list of designs follows the plugins.
                plugin_menu::changed(this.backend.clone(), cx);
            })
            .ok();
        })
        .detach();
    }

    fn render_row(&self, index: usize, plugin: &Plugin, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let (uid, open, for_delete) = (plugin.uid.clone(), plugin.uid.clone(), plugin.clone());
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
                        Button::new(("open-plugin", index))
                            .small()
                            .label("Open")
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(Navigate(Route::PluginDetail(open.clone())))
                            })),
                    )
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
                            .description(EmptyDescription::new().child("Import a plugin from a URL or a package.")),
                    )
                    .content(EmptyContent::new().child(
                        Button::new("import-first-plugin")
                            .label("Import plugin…")
                            .icon(IconName::Upload)
                            .on_click(cx.listener(|this, _, window, cx| this.ask_to_import(window, cx))),
                    ))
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
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("import-plugin")
                            .outline()
                            .icon(IconName::Upload)
                            .label("Import plugin…")
                            .on_click(cx.listener(|this, _, window, cx| this.ask_to_import(window, cx))),
                    )
                    .child(
                        Button::new("refresh-plugins")
                            .outline()
                            .icon(IconName::RefreshCw)
                            .label("Refresh")
                            .on_click(cx.listener(|this, _, _, cx| this.reload(cx))),
                    ),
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
            files: Value::Null,
            source_url: None,
            enabled: true,
            visibility: "private".into(),
        }
    }

    #[test]
    fn summarises_what_a_plugin_provides() {
        let manifest = serde_json::json!({ "views": [{}, {}], "menuItems": [{}] });
        assert_eq!(provides(&plugin(manifest)), "2 views · 1 menu item");
        assert_eq!(provides(&plugin(serde_json::json!({}))), "");
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
mod folder_tests {
    use super::read_plugin_folder;
    use serde_json::Value;

    #[test]
    fn a_folder_becomes_one_package_with_its_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join("plugin.json"), r#"{"id":"demo","name":"Demo","views":[{"$file":"views/list.json"}]}"#)
            .unwrap();
        std::fs::create_dir_all(root.join("views")).unwrap();
        std::fs::write(root.join("views/list.json"), "[]").unwrap();
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::write(root.join(".git/config"), "secret").unwrap();

        let package: Value = serde_json::from_str(&read_plugin_folder(root).unwrap()).unwrap();

        assert_eq!(package["id"], "demo");
        assert_eq!(package["name"], "Demo");
        assert_eq!(package["files"]["views/list.json"], "[]");
        assert!(package["files"].get(".git/config").is_none());
    }

    #[test]
    fn a_folder_without_a_manifest_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("readme.md"), "hi").unwrap();
        let error = read_plugin_folder(dir.path()).unwrap_err();
        assert!(error.contains("plugin.json"), "{error}");
    }
}
