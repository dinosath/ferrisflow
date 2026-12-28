//! One content type of the content-types plugin: its fields, and a plugin package that carries it.

use super::view_model::table_rows;
use crate::{
    data_transfer::{self, Data},
    nav::{Navigate, Route},
    parts,
};
use ferrisflow_client::{Backend, transfer};
use gpui_kit::{
    ClipboardItem, Context, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    Styled as _, Task, Window, div,
    component::{
        ActiveTheme as _, WindowExt as _,
        button::{Button, ButtonVariants as _},
        empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle},
        h_flex,
        notification::NotificationType,
        scroll::ScrollableElement as _,
        skeleton::Skeleton,
        v_flex,
    },
};
use gpui_kit::assets::IconName;
use serde_json::{Value, json};
use std::rc::Rc;

enum State {
    Loading,
    Failed(SharedString),
    Ready(Value),
}

pub struct ContentTypeViewer {
    backend: Rc<dyn Backend>,
    uid: String,
    state: State,
    _load: Option<Task<()>>,
}

impl EventEmitter<Navigate> for ContentTypeViewer {}

impl ContentTypeViewer {
    pub fn new(backend: Rc<dyn Backend>, uid: String, cx: &mut Context<Self>) -> Self {
        let mut this = Self { backend, uid, state: State::Loading, _load: None };
        this.load(cx);
        this
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.state = State::Loading;
        let (backend, uid) = (self.backend.clone(), self.uid.clone());
        self._load = Some(cx.spawn(async move |this, cx| {
            let result = backend
                .api_get("/api/content-type-registry")
                .await
                .map_err(|error| error.message().to_owned())
                .and_then(|response| find_content_type(&response, &uid));
            this.update(cx, |this, cx| {
                this.state = match result {
                    Ok(content_type) => State::Ready(content_type),
                    Err(message) => State::Failed(message.into()),
                };
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Copy a plugin package that carries this content type, so it can be installed elsewhere.
    fn export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let State::Ready(content_type) = &self.state else { return };
        let package = export_package(content_type, &self.uid);
        let text = serde_json::to_string_pretty(&package).unwrap_or_default();
        let file = transfer::file_name(&self.uid, "plugin.json");
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        window.push_notification((NotificationType::Success, format!("Copied {file} to the clipboard.")), cx);
    }
}

impl Render for ContentTypeViewer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let radius = cx.theme().radius;
        let mut actions = h_flex().gap_2().flex_wrap().child(
            Button::new("back-to-data-tables")
                .ghost()
                .icon(IconName::ArrowLeft)
                .label("Data tables")
                .on_click(cx.listener(|_, _, _, cx| cx.emit(Navigate(Route::DataTables)))),
        );
        let (title, body) = match &self.state {
            State::Loading => {
                ("Content type".to_owned(), v_flex().gap_2().children((0..4usize).map(|_| Skeleton::new().h_10().w_full())).into_any_element())
            }
            State::Failed(message) => (
                "Content type".to_owned(),
                parts::load_error("content-type-error", message.clone(), cx.listener(|this, _, _, cx| this.load(cx)))
                    .into_any_element(),
            ),
            State::Ready(content_type) => {
                let entries = Data::Table {
                    table: self.uid.clone(),
                    name: content_type["display_name"].as_str().unwrap_or(&self.uid).to_owned(),
                };
                let target = entries.clone();
                actions = actions
                    .child(
                        Button::new("import-entries")
                            .outline()
                            .icon(IconName::Upload)
                            .label("Import entries…")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                data_transfer::open_import(this.backend.clone(), target.clone(), window, cx);
                            })),
                    )
                    .child(data_transfer::export_button("Export entries", self.backend.clone(), entries))
                    .child(
                        Button::new("export-content-type")
                            .outline()
                            .label("Export type plugin")
                            .on_click(cx.listener(|this, _, window, cx| this.export(window, cx))),
                    );
                let fields = content_type["schema"]["fields"].as_array().cloned().unwrap_or_default();
                let list = if fields.is_empty() {
                    Empty::new()
                        .header(
                            EmptyHeader::new()
                                .title(EmptyTitle::new().child("No fields yet"))
                                .description(EmptyDescription::new().child("This content type has no fields.")),
                        )
                        .into_any_element()
                } else {
                    v_flex()
                        .gap_2()
                        .children(fields.iter().map(|field| {
                            let name = field["name"].as_str().unwrap_or_default().to_owned();
                            let label = field["label"].as_str().unwrap_or(&name).to_owned();
                            let required = field["required"].as_bool().unwrap_or(false);
                            let relation = field["relation"].as_str().or_else(|| field["target"].as_str());
                            h_flex()
                                .id(SharedString::from(format!("content-field-{name}")))
                                .gap_4()
                                .px_4()
                                .py_3()
                                .items_center()
                                .border_1()
                                .border_color(border)
                                .rounded(radius)
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                        .child(if required { format!("{label} *") } else { label }),
                                )
                                .child(div().text_color(muted).child(name))
                                .child(div().w_48().flex_none().child(field_label(
                                    field["type"].as_str().unwrap_or("text"),
                                    relation,
                                )))
                        }))
                        .into_any_element()
                };
                let heading = content_type["display_name"].as_str().unwrap_or(&self.uid).to_owned();
                (
                    heading,
                    v_flex()
                        .gap_3()
                        .child(div().text_color(muted).child(format!("Content type {}", self.uid)))
                        .child(list)
                        .into_any_element(),
                )
            }
        };
        v_flex()
            .size_full()
            .child(parts::page_header(title, actions, cx))
            .child(v_flex().id("content-type-body").flex_1().min_h_0().overflow_y_scrollbar().p_6().child(body))
    }
}

/// The content type with `uid`, from what the registry answered.
pub fn find_content_type(response: &Value, uid: &str) -> Result<Value, String> {
    table_rows(response)?
        .into_iter()
        .find(|item| item["uid"].as_str() == Some(uid))
        .ok_or_else(|| format!("There is no content type “{uid}”."))
}

/// A plugin package whose only content is `content_type`.
pub fn export_package(content_type: &Value, uid: &str) -> Value {
    let name = content_type["display_name"].as_str().unwrap_or(uid);
    let id: String = uid
        .chars()
        .map(|character| if character.is_ascii_alphanumeric() || matches!(character, '-' | '_') { character } else { '-' })
        .collect();
    json!({
        "manifest": {
            "schemaVersion": 1,
            "id": format!("export.{}", id.trim_matches('-').to_lowercase()),
            "name": name,
            "version": "1.0.0",
            "description": format!("Content type definition for {name}."),
            "database": { "contentTypes": [content_type] },
            "workflows": [], "menuItems": [], "views": [], "pages": [],
        },
        "files": {},
    })
}

/// How a field's type reads in the list.
pub fn field_label(kind: &str, relation: Option<&str>) -> String {
    match kind {
        "relation" => format!("Relation{}", relation.map(|target| format!(" to {target}")).unwrap_or_default()),
        "richtext" => "Rich text".to_owned(),
        "media" => "Media".to_owned(),
        other => {
            let mut characters = other.chars();
            characters
                .next()
                .map(|first| first.to_uppercase().collect::<String>() + characters.as_str())
                .unwrap_or_default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_a_type_in_the_registry_answer() {
        let answer = json!({ "success": true, "output": [{ "uid": "article", "display_name": "Article" }] });
        assert_eq!(find_content_type(&answer, "article").unwrap()["display_name"], "Article");
        assert!(find_content_type(&answer, "missing").unwrap_err().contains("missing"));
    }

    #[test]
    fn exports_a_package_for_one_type() {
        let content_type = json!({ "uid": "My Type!", "display_name": "My type", "schema": { "fields": [] } });
        let package = export_package(&content_type, "My Type!");
        assert_eq!(package["manifest"]["id"], "export.my-type");
        assert_eq!(package["manifest"]["database"]["contentTypes"][0]["uid"], "My Type!");
        assert_eq!(package["files"], json!({}));
    }

    #[test]
    fn field_types_read_as_words() {
        assert_eq!(field_label("relation", Some("author")), "Relation to author");
        assert_eq!(field_label("richtext", None), "Rich text");
        assert_eq!(field_label("string", None), "String");
        assert_eq!(field_label("", None), "");
    }
}
