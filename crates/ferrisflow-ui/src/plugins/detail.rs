//! One installed plugin: what it provides, export, a new version, enable or remove.

use crate::{
    nav::{Navigate, Route},
    parts, plugin_menu,
};
use ferrisflow_client::{Backend, ListQuery, Plugin, Remote, plugin_contents, transfer};
use gpui_kit::assets::IconName;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AppContext as _, ClipboardItem, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Styled as _, Window, div,
    component::{
        ActiveTheme as _, Disableable as _, WindowExt as _,
        alert::Alert,
        button::{Button, ButtonVariant, ButtonVariants as _},
        dialog::DialogButtonProps,
        form::Field,
        h_flex,
        input::{Textarea, TextareaState},
        notification::NotificationType,
        scroll::ScrollableElement as _,
        spinner::Spinner,
        v_flex,
    },
};
use serde_json::{Value, json};
use std::rc::Rc;

/// The parts of a manifest that the screen counts and lists, with their labels.
const KINDS: [(&str, &str); 7] = [
    ("Database schemas", "databases"),
    ("Workflows", "workflows"),
    ("Pages", "pages"),
    ("Widgets", "widgets"),
    ("Themes", "themes"),
    ("Menu items", "menuItems"),
    ("Views", "views"),
];

pub struct PluginDetail {
    backend: Rc<dyn Backend>,
    uid: String,
    plugin: Remote<Plugin>,
    manifest: Entity<TextareaState>,
    /// The workflows this plugin installed, named as the screen lists them.
    installed: Vec<Value>,
    /// A change is in flight; the actions wait for it.
    busy: bool,
}

impl EventEmitter<Navigate> for PluginDetail {}

impl PluginDetail {
    pub fn new(backend: Rc<dyn Backend>, uid: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let manifest = cx.new(|cx| TextareaState::new(window, cx).rows(20));
        let mut this = Self { backend, uid, plugin: Remote::default(), manifest, installed: Vec::new(), busy: false };
        this.load(window, cx);
        this
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let revision = self.plugin.begin();
        let (backend, uid) = (self.backend.clone(), self.uid.clone());
        cx.spawn_in(window, async move |this, cx| {
            let result = backend.plugin(&uid).await;
            // The workflows a plugin installs are not in its manifest; they are found among the installed ones.
            let workflows = backend
                .list_workflows(&ListQuery { page_size: 500, ..ListQuery::default() })
                .await
                .map(|page| page.items)
                .unwrap_or_default();
            this.update_in(cx, |this, window, cx| {
                if let Ok(plugin) = &result {
                    let text = serde_json::to_string_pretty(&plugin.manifest).unwrap_or_default();
                    this.manifest.update(cx, |state, cx| state.set_value(text, window, cx));
                    this.installed = plugin_contents::workflows_of(&this.uid, &workflows);
                }
                this.plugin.finish(revision, result);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn set_enabled(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(plugin) = self.plugin.value() else { return };
        if self.busy || (plugin.is_builtin() && plugin.enabled) {
            return;
        }
        let enabled = !plugin.enabled;
        self.busy = true;
        cx.notify();
        let (backend, uid) = (self.backend.clone(), self.uid.clone());
        cx.spawn_in(window, async move |this, cx| {
            let result = backend.set_plugin_enabled(&uid, enabled).await;
            this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match result {
                    Ok(_) => {
                        plugin_menu::changed(this.backend.clone(), cx);
                        this.load(window, cx)
                    }
                    Err(error) => window.push_notification(
                        (NotificationType::Error, format!("Couldn’t update. {}", error.message())),
                        cx,
                    ),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Asks before changing who can view the plugin, because it takes effect for everyone at once.
    fn confirm_access(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(plugin) = self.plugin.value() else { return };
        if plugin.is_builtin() {
            return;
        }
        let (name, public) = (plugin.name.clone(), !plugin.is_public());
        let detail = cx.entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let detail = detail.clone();
            let (title, description, action) = if public {
                (
                    format!("Make “{name}” public?"),
                    "Anyone who can reach this server can view its pages and their data without signing in. Changing them still needs a sign-in.",
                    "Make public",
                )
            } else {
                (
                    format!("Make “{name}” private?"),
                    "Only people who are signed in can view its pages and their data.",
                    "Make private",
                )
            };
            // Publishing exposes content, so Enter must not do it either.
            let variant = if public { ButtonVariant::Danger } else { ButtonVariant::Primary };
            alert.title(title).description(description).confirm().ok_text(action).ok_variant(variant).show_cancel(true).on_ok(
                move |_, window, cx| {
                    detail.update(cx, |detail, cx| detail.set_public(public, window, cx));
                    true
                },
            )
        });
    }

    fn set_public(&mut self, public: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        cx.notify();
        let (backend, uid) = (self.backend.clone(), self.uid.clone());
        cx.spawn_in(window, async move |this, cx| {
            let result = backend.set_plugin_public(&uid, public).await;
            this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match result {
                    Ok(_) => this.load(window, cx),
                    Err(error) => window.push_notification(
                        (NotificationType::Error, format!("Couldn’t update. {}", error.message())),
                        cx,
                    ),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Copy the package (manifest and bundle files) to the clipboard, as the list's export does.
    fn export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(plugin) = self.plugin.value() else { return };
        let text = serde_json::to_string_pretty(&package(plugin, plugin.manifest.clone())).unwrap_or_default();
        let file = transfer::file_name(&plugin.uid, "plugin.json");
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        window.push_notification((NotificationType::Success, format!("Copied {file} to the clipboard.")), cx);
    }

    /// Edit the package with the version already bumped, then install it as the new version.
    fn ask_for_version(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(plugin) = self.plugin.value() else { return };
        if plugin.is_builtin() {
            return;
        }
        let mut manifest = plugin.manifest.clone();
        set_version(&mut manifest, &version_next(&plugin.version));
        let text = cx.new(|cx| TextareaState::new(window, cx).rows(18));
        let initial = serde_json::to_string_pretty(&package(plugin, manifest)).unwrap_or_default();
        text.update(cx, |state, cx| state.set_value(initial, window, cx));
        let detail = cx.entity();
        let title = format!("New version of {}", plugin.name);
        let muted = cx.theme().muted_foreground;
        window.open_dialog(cx, move |dialog, _, _| {
            let (detail, text) = (detail.clone(), text.clone());
            dialog
                .title(title.clone())
                .w(gpui_kit::px(576.))
                .child(
                    v_flex()
                        .gap_2()
                        .child(div().text_sm().text_color(muted).child("The version is bumped. Edit the package, then update."))
                        .child(Field::new().label("Package").child(Textarea::new(&text).aria_label("Plugin package JSON"))),
                )
                .button_props(DialogButtonProps::default().ok_text("Update"))
                .footer(parts::confirm_footer("Update"))
                .on_ok(move |_, window, cx| {
                    let raw = text.read(cx).value().to_string();
                    match serde_json::from_str::<Value>(&raw) {
                        Ok(package) if package.is_object() => {
                            detail.update(cx, |this, cx| this.update_version(package, window, cx));
                            true
                        }
                        _ => {
                            window.push_notification(
                                (NotificationType::Error, "Couldn’t update. The package must be a JSON object."),
                                cx,
                            );
                            false
                        }
                    }
                })
        });
    }

    fn update_version(&mut self, package: Value, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        cx.notify();
        let (backend, uid) = (self.backend.clone(), self.uid.clone());
        cx.spawn_in(window, async move |this, cx| {
            let result = backend.update_plugin(&uid, &package).await;
            this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match result {
                    Ok(plugin) => {
                        plugin_menu::changed(this.backend.clone(), cx);
                        window.push_notification((NotificationType::Success, format!("Updated to v{}.", plugin.version)), cx);
                        // Shown at once: until the reload answers, another new version would
                        // otherwise start from the replaced one.
                        let revision = this.plugin.begin();
                        this.plugin.finish(revision, Ok(plugin));
                        this.load(window, cx);
                    }
                    Err(error) => window.push_notification(
                        (NotificationType::Error, format!("Couldn’t update. {}", error.message())),
                        cx,
                    ),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn confirm_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(plugin) = self.plugin.value() else { return };
        if plugin.is_builtin() {
            return;
        }
        let name = plugin.name.clone();
        let detail = cx.entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let detail = detail.clone();
            alert
                .title(format!("Remove “{name}”?"))
                .description("Its pages, views and workflows stop being available. You can install it again later.")
                .confirm()
                .ok_text("Remove")
                .ok_variant(ButtonVariant::Danger)
                .show_cancel(true)
                .on_ok(move |_, window, cx| {
                    detail.update(cx, |detail, cx| detail.delete(window, cx));
                    true
                })
        });
    }

    fn delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        cx.notify();
        let (backend, uid) = (self.backend.clone(), self.uid.clone());
        cx.spawn_in(window, async move |this, cx| {
            let result = backend.delete_plugin(&uid).await;
            this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match result {
                    Ok(()) => {
                        plugin_menu::changed(this.backend.clone(), cx);
                        cx.emit(Navigate(Route::Plugins))
                    }
                    Err(error) => window.push_notification(
                        (NotificationType::Error, format!("Couldn’t remove. {}", error.message())),
                        cx,
                    ),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn render_plugin(&self, plugin: &Plugin, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let radius = cx.theme().radius;
        let row = |label: &'static str, value: String| {
            // Recorded for the end-to-end tests, which read each count as text such as "Workflows: 5".
            let recorded = format!("{label}: {value}");
            h_flex()
                .justify_between()
                .gap_4()
                .child(div().text_color(muted).child(label))
                .child(value)
                .test_text(recorded)
        };
        let status = match (plugin.enabled, plugin.is_builtin()) {
            (true, true) => "Enabled · built in",
            (true, false) => "Enabled",
            (false, _) => "Disabled",
        };
        let source = plugin.source_url.clone().unwrap_or_else(|| "Installed from a package".to_owned());

        let mut provides = v_flex().flex_1().min_w_0().gap_2().p_4().rounded(radius).border_1().border_color(border);
        provides = provides.child(div().font_weight(gpui_kit::FontWeight::SEMIBOLD).child("Provides"));
        let mut counts = Vec::new();
        for (label, kind) in KINDS {
            let items = if kind == "workflows" { self.installed.clone() } else { resources(&plugin.manifest, kind) };
            counts.push((items.len(), label));
            let mut section = v_flex().gap_1().child(row(label, items.len().to_string()));
            for item in &items {
                section = section.child(div().text_sm().text_color(muted).child(resource_label(item)));
            }
            provides = provides.child(section);
        }
        let adds = adds_sentence(&counts);
        let header = div().text_color(muted).child(adds.clone()).test_text(adds);

        let warnings = warnings(&plugin.manifest);
        let dependencies = dependencies(&plugin.manifest);
        let files = bundle_files(&plugin.files);

        v_flex()
            .gap_6()
            .child(header)
            .when_some(plugin.description.clone().filter(|text| !text.is_empty()), |column, text| {
                column.child(div().text_color(muted).child(text))
            })
            .children(
                warnings
                    .into_iter()
                    .enumerate()
                    .map(|(index, warning)| Alert::warning(("plugin-warning", index), warning)),
            )
            .child(
                h_flex()
                    .gap_6()
                    .items_start()
                    .child(
                        v_flex()
                            .w_80()
                            .gap_2()
                            .p_4()
                            .rounded(radius)
                            .border_1()
                            .border_color(border)
                            .child(div().font_weight(gpui_kit::FontWeight::SEMIBOLD).child("Plugin"))
                            .child(row("Plugin ID", plugin.uid.clone()))
                            .child(row("Version", format!("v{}", plugin.version)))
                            .child(row("Status", status.to_owned()))
                            .child(row("Can view", if plugin.is_public() { "Anyone" } else { "Signed-in people" }.to_owned()))
                            .child(row("Source", source)),
                    )
                    .child(provides),
            )
            .when(!dependencies.is_empty(), |column| {
                column.child(
                    v_flex()
                        .gap_2()
                        .child(div().font_weight(gpui_kit::FontWeight::SEMIBOLD).child("Depends on"))
                        .children(dependencies.into_iter().map(|name| div().text_sm().child(name))),
                )
            })
            .when(!files.is_empty(), |column| {
                column.child(
                    v_flex()
                        .gap_2()
                        .child(div().font_weight(gpui_kit::FontWeight::SEMIBOLD).child("Bundle files"))
                        .children(files.into_iter().map(|path| div().text_sm().text_color(muted).child(path))),
                )
            })
            .child(
                v_flex()
                    .gap_2()
                    .child(div().font_weight(gpui_kit::FontWeight::SEMIBOLD).child("Manifest"))
                    .child(Textarea::new(&self.manifest).readonly(true).aria_label("Plugin manifest")),
            )
    }
}

impl Render for PluginDetail {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let back = Button::new("back-to-plugins")
            .ghost()
            .icon(IconName::ArrowLeft)
            .label("Plugins")
            .on_click(cx.listener(|_, _, _, cx| cx.emit(Navigate(Route::Plugins))));
        let (title, actions) = match self.plugin.value() {
            Some(plugin) => {
                let builtin = plugin.is_builtin();
                let busy = self.busy;
                (
                    plugin.name.clone(),
                    h_flex()
                        .gap_2()
                        .child(back)
                        .child(
                            Button::new("export-plugin")
                                .outline()
                                .label("Export")
                                .on_click(cx.listener(|this, _, window, cx| this.export(window, cx))),
                        )
                        .child(
                            Button::new("new-plugin-version")
                                .outline()
                                .label("New version…")
                                .disabled(busy || builtin)
                                .on_click(cx.listener(|this, _, window, cx| this.ask_for_version(window, cx))),
                        )
                        .child(
                            Button::new("plugin-access")
                                .outline()
                                .label(if plugin.is_public() { "Make private…" } else { "Make public…" })
                                .disabled(busy || builtin)
                                .on_click(cx.listener(|this, _, window, cx| this.confirm_access(window, cx))),
                        )
                        .child(
                            Button::new("toggle-plugin")
                                .outline()
                                .label(if plugin.enabled { "Disable" } else { "Enable" })
                                .disabled(busy || (builtin && plugin.enabled))
                                .on_click(cx.listener(|this, _, window, cx| this.set_enabled(window, cx))),
                        )
                        .child(
                            Button::new("delete-plugin")
                                .outline()
                                .icon(IconName::Trash)
                                .label("Delete…")
                                .disabled(busy || builtin)
                                .on_click(cx.listener(|this, _, window, cx| this.confirm_delete(window, cx))),
                        ),
                )
            }
            None => ("Plugin".to_owned(), h_flex().child(back)),
        };
        let body = if self.plugin.is_first_load() {
            v_flex().child(Spinner::new()).into_any_element()
        } else if let (Some(message), None) = (self.plugin.error(), self.plugin.value()) {
            parts::load_error(
                "plugin-detail-error",
                message.to_owned().into(),
                cx.listener(|this, _, window, cx| this.load(window, cx)),
            )
            .into_any_element()
        } else if let Some(plugin) = self.plugin.value() {
            self.render_plugin(plugin, cx).into_any_element()
        } else {
            div().into_any_element()
        };
        v_flex()
            .size_full()
            .child(parts::page_header(title, actions, cx))
            .child(v_flex().id("plugin-detail-body").flex_1().min_h_0().overflow_y_scrollbar().p_6().child(body))
    }
}

/// The package as exported and as a new version: the manifest and its bundle files.
/// The plugin's contents in one sentence: "This plugin adds 53 workflows, 2 tables and 1 page."
/// Groups with nothing in them are left out.
fn adds_sentence(counts: &[(usize, &str)]) -> String {
    let parts: Vec<String> = counts
        .iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, label)| {
            let word = label.to_lowercase();
            let word = if *count == 1 { word.strip_suffix('s').unwrap_or(&word).to_owned() } else { word };
            format!("{count} {word}")
        })
        .collect();
    match parts.as_slice() {
        [] => "This plugin adds nothing yet.".to_owned(),
        [only] => format!("This plugin adds {only}."),
        [init @ .., last] => format!("This plugin adds {} and {last}.", init.join(", ")),
    }
}

fn package(plugin: &Plugin, manifest: Value) -> Value {
    let files = if plugin.files.is_null() { json!({}) } else { plugin.files.clone() };
    json!({ "manifest": manifest, "files": files })
}

/// The entries a manifest declares under `kind`. Content types are found by `plugin_contents`.
fn resources(manifest: &Value, kind: &str) -> Vec<Value> {
    if kind == "databases" {
        return plugin_contents::database_schemas(manifest);
    }
    let list = match kind {
        "menuItems" => manifest.get("menuItems").or_else(|| manifest.get("menu_items")),
        _ => manifest.get(kind),
    };
    list.and_then(Value::as_array).cloned().unwrap_or_default()
}

/// A readable name for one manifest entry.
fn resource_label(value: &Value) -> String {
    ["name", "label", "title", "id", "uid"]
        .iter()
        .find_map(|key| value.get(*key).and_then(Value::as_str))
        .unwrap_or("Unnamed")
        .to_owned()
}

/// A dependency is either a bare id or an object with an id and a version.
fn reference_label(reference: &Value) -> String {
    match reference {
        Value::String(id) => id.clone(),
        Value::Object(object) => {
            let id = ["id", "uid", "name"].iter().find_map(|key| object.get(*key).and_then(Value::as_str));
            let version = object.get("version").and_then(Value::as_str);
            match (id, version) {
                (Some(id), Some(version)) => format!("{id} ({version})"),
                (Some(id), None) => id.to_owned(),
                (None, Some(version)) => version.to_owned(),
                (None, None) => reference.to_string(),
            }
        }
        other => other.to_string(),
    }
}

fn dependencies(manifest: &Value) -> Vec<String> {
    manifest
        .get("plugins")
        .or_else(|| manifest.get("requires"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(reference_label)
        .collect()
}

fn warnings(manifest: &Value) -> Vec<String> {
    manifest
        .get("importWarnings")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

fn bundle_files(files: &Value) -> Vec<String> {
    files.as_object().into_iter().flat_map(|object| object.keys().cloned()).collect()
}

/// Write `version` where the manifest keeps it: under `plugin` when it has that section, else at the top.
fn set_version(manifest: &mut Value, version: &str) {
    let section = if manifest.get("plugin").is_some_and(Value::is_object) { &mut manifest["plugin"] } else { manifest };
    if let Some(object) = section.as_object_mut() {
        object.insert("version".to_owned(), Value::String(version.to_owned()));
    }
}

/// Bump the patch number: `1.2.3` becomes `1.2.4`. A version without three parts gets `.1` appended.
fn version_next(version: &str) -> String {
    let parts: Vec<&str> = version.split('.').collect();
    if let [major, minor, patch] = parts.as_slice() {
        if let Ok(patch) = patch.parse::<u64>() {
            return format!("{major}.{minor}.{}", patch.saturating_add(1));
        }
    }
    format!("{version}.1")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_version_goes_where_the_manifest_keeps_it() {
        let mut nested = json!({ "plugin": { "id": "a", "version": "1.0.0" } });
        set_version(&mut nested, "1.0.1");
        assert_eq!(nested, json!({ "plugin": { "id": "a", "version": "1.0.1" } }));
        let mut flat = json!({ "id": "a", "version": "1.0.0" });
        set_version(&mut flat, "1.0.1");
        assert_eq!(flat["version"], "1.0.1");
    }

    #[test]
    fn bumps_the_patch_version() {
        assert_eq!(version_next("1.2.3"), "1.2.4");
        assert_eq!(version_next("2"), "2.1");
        assert_eq!(version_next("1.2.x"), "1.2.x.1");
    }

    #[test]
    fn content_types_live_under_database() {
        let manifest = json!({
            "database": { "content_types": [{ "name": "Book" }, { "name": "Loan" }] },
            "menu_items": [{ "label": "Books" }],
        });
        assert_eq!(resources(&manifest, "databases").len(), 2);
        assert_eq!(resource_label(&resources(&manifest, "menuItems")[0]), "Books");
        assert!(resources(&manifest, "views").is_empty());
    }

    #[test]
    fn dependencies_read_bare_ids_and_versioned_objects() {
        let manifest = json!({ "requires": ["core.forms", { "id": "core.pages", "version": "1.0.0" }] });
        assert_eq!(dependencies(&manifest), vec!["core.forms", "core.pages (1.0.0)"]);
    }

    #[test]
    fn the_summary_names_only_the_groups_a_plugin_has() {
        use super::adds_sentence;
        assert_eq!(
            adds_sentence(&[(53, "Workflows"), (2, "Database schemas"), (1, "Pages"), (0, "Menu items")]),
            "This plugin adds 53 workflows, 2 database schemas and 1 page."
        );
        assert_eq!(adds_sentence(&[(1, "Menu items")]), "This plugin adds 1 menu item.");
        assert_eq!(adds_sentence(&[(0, "Pages")]), "This plugin adds nothing yet.");
    }

    #[test]
    fn lists_warnings_and_bundle_files() {
        let manifest = json!({ "importWarnings": ["Dropped one view.", 3] });
        assert_eq!(warnings(&manifest), vec!["Dropped one view."]);
        assert_eq!(bundle_files(&json!({ "a.json": "{}", "b.json": "{}" })), vec!["a.json", "b.json"]);
    }
}
