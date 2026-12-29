//! One record of a plugin, as a view of type `record` declares it: its heading, picture, facts and
//! text, and a list that belongs to it. The list comes from a field of the record or from a REST
//! path, and an item with a body opens in a reader.

use super::{
    view::LoadedView,
    view_model::{mapped_value, table_rows, value_at},
};
use crate::{
    data_transfer::{self, Data},
    images,
    nav::{Navigate, Route},
    parts, visitor,
};
use ferrisflow_client::{Backend, transfer};
use gpui_kit::assets::IconName;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AppContext as _, ClipboardItem, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, StyledImage as _, Styled as _,
    Subscription, Task, Window, div,
    component::{
        ActiveTheme as _, WindowExt as _,
        button::{Button, ButtonVariants as _},
        empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle},
        h_flex,
        input::{Input, InputEvent, InputState},
        notification::NotificationType,
        scroll::ScrollableElement as _,
        skeleton::Skeleton,
        text::TextView,
        v_flex,
    },
};
use serde_json::{Value, json};
use std::rc::Rc;

struct Loaded {
    record: Value,
    items: Vec<Value>,
}

enum State {
    Loading,
    Failed(SharedString),
    Ready(Loaded),
}

pub struct RecordView {
    backend: Rc<dyn Backend>,
    name: String,
    config: Value,
    source: String,
    id: String,
    state: State,
    search: Entity<InputState>,
    newest_first: bool,
    _load: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<Navigate> for RecordView {}

impl RecordView {
    pub fn new(
        backend: Rc<dyn Backend>, loaded: LoadedView, id: String, window: &mut Window, cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        let subscription = cx.subscribe_in(&search, window, |_, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        let mut this = Self {
            backend,
            name: loaded.view["name"].as_str().unwrap_or("Record").to_owned(),
            source: loaded.view["dataSource"]["api"]["path"].as_str().unwrap_or_default().to_owned(),
            config: loaded.view["config"].clone(),
            id,
            state: State::Loading,
            search,
            newest_first: true,
            _load: None,
            _subscriptions: vec![subscription],
        };
        this.load(cx);
        this
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.state = State::Loading;
        let (backend, config, id) = (self.backend.clone(), self.config.clone(), self.id.clone());
        let (path, name) = (self.source.replace("{id}", &self.id), self.name.clone());
        self._load = Some(cx.spawn(async move |this, cx| {
            let message = |error: ferrisflow_client::BackendError| error.message().to_owned();
            let result = async {
                let response = backend.api_get(&path).await.map_err(message)?;
                let record = pick_record(&response, config["key"].as_str(), &id, &name)?;
                let list = &config["list"];
                let items = match list["source"].as_str() {
                    Some(source) => matching(table_rows(&backend.api_get(source).await.map_err(message)?)?, list, &record),
                    None => list["items"]
                        .as_str()
                        .and_then(|path| value_at(&record, path))
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default(),
                };
                Ok::<_, String>(Loaded { record, items })
            }
            .await;
            this.update(cx, |this, cx| {
                this.state = match result {
                    Ok(loaded) => State::Ready(loaded),
                    Err(message) => State::Failed(message.into()),
                };
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn copy(&mut self, file: String, document: &Value, window: &mut Window, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(serde_json::to_string_pretty(document).unwrap_or_default()));
        window.push_notification((NotificationType::Success, format!("Copied {file} to the clipboard.")), cx);
    }

    fn read(&mut self, item: &Value, window: &mut Window, cx: &mut Context<Self>) {
        let list = &self.config["list"];
        let title = list["heading"]
            .as_str()
            .map(|path| mapped_value(item, path))
            .filter(|title| !title.is_empty())
            .or_else(|| list["label"].as_str().and_then(|template| fill(template, item, &[], None)))
            .unwrap_or_else(|| self.name.clone());
        let body = SharedString::from(mapped_value(item, list["body"].as_str().unwrap_or_default()));
        window.open_dialog(cx, move |dialog, _, _| {
            dialog.title(title.clone()).w(gpui_kit::px(720.)).child(
                div()
                    .id("reader")
                    .max_h(gpui_kit::px(520.))
                    .overflow_y_scrollbar()
                    .child(TextView::html("reader-body", body.clone())),
            )
        });
    }

    /// The record's picture, or a block with its first letter when it has none or it cannot load.
    fn picture(&self, source: &str, title: &str, cx: &Context<Self>) -> impl IntoElement + use<> {
        let frame = div()
            .w(gpui_kit::px(132.))
            .h(gpui_kit::px(188.))
            .flex_none()
            .rounded_md()
            .overflow_hidden()
            .bg(cx.theme().muted);
        match images::picture(source, self.backend.as_ref()) {
            Some(picture) => frame.child(picture.size_full().object_fit(gpui_kit::ObjectFit::Cover)),
            None => frame
                .flex()
                .items_center()
                .justify_center()
                .text_3xl()
                .text_color(cx.theme().muted_foreground)
                .child(initial(title)),
        }
    }

    /// The header's buttons for a loaded record.
    fn actions(&self, loaded: &Loaded, title: &str, cx: &mut Context<Self>) -> Vec<gpui_kit::AnyElement> {
        let mut actions = Vec::new();
        let visiting = visitor::is_visiting(cx);
        if let Some(table) = self.config["entriesTable"].as_str().filter(|_| !visiting) {
            let entries = Data::Table { table: mapped_value(&loaded.record, table), name: title.to_owned() };
            let target = entries.clone();
            actions.push(
                Button::new("import-entries")
                    .outline()
                    .icon(IconName::Upload)
                    .label("Import entries…")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        data_transfer::open_import(this.backend.clone(), target.clone(), window, cx);
                    }))
                    .into_any_element(),
            );
            actions.push(
                data_transfer::export_button("Export entries", self.backend.clone(), entries).into_any_element(),
            );
        }
        if self.config["exportPlugin"].as_str() == Some("content-type") && !visiting {
            let content_type = loaded.record.clone();
            actions.push(
                Button::new("export-content-type")
                    .outline()
                    .label("Export type plugin")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let uid = mapped_value(&content_type, "uid");
                        let file = transfer::file_name(&uid, "plugin.json");
                        this.copy(file, &content_type_package(&content_type, &uid), window, cx);
                    }))
                    .into_any_element(),
            );
        }
        if self.config["exportRecord"] == true {
            let document = json!({
                "format": "ferrisflow.record-export", "version": 1,
                "record": loaded.record, "items": loaded.items,
            });
            let file = transfer::file_name(title, "json");
            actions.push(
                Button::new("export-record")
                    .outline()
                    .label("Export")
                    .on_click(cx.listener(move |this, _, window, cx| this.copy(file.clone(), &document, window, cx)))
                    .into_any_element(),
            );
        }
        let list = &self.config["list"];
        if list["body"].is_string() {
            let ordered = sorted(&loaded.items, list["order"].as_str(), false);
            for (key, id, item) in
                [("latest", "latest-item", ordered.last()), ("first", "first-item", ordered.first())]
            {
                if let (Some(label), Some(item)) = (list[key].as_str(), item.cloned()) {
                    actions.push(
                        Button::new(id)
                            .when(key == "latest", |button| button.outline())
                            .label(label.to_owned())
                            .on_click(cx.listener(move |this, _, window, cx| this.read(&item, window, cx)))
                            .into_any_element(),
                    );
                }
            }
        }
        actions
    }

    fn render_list(&self, items: &[Value], cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let (border, radius) = (cx.theme().border, cx.theme().radius);
        let list = &self.config["list"];
        let searchable = list["search"] == true;
        let order = list["order"].as_str();
        let needle = if searchable { self.search.read(cx).value().to_string() } else { String::new() };
        let shown = visible(items, list, &needle, order.is_some() && self.newest_first);
        let readable = list["body"].is_string();
        let rows = shown.iter().enumerate().map(|(position, item)| {
            let label = list["label"].as_str().and_then(|template| fill(template, item, &[], None)).unwrap_or_default();
            let detail = list["detail"].as_str().and_then(|template| fill(template, item, &[], None));
            let key = item.get("id").or_else(|| item.get("name")).map_or_else(|| position.to_string(), Value::to_string);
            let target = item.clone();
            let line = v_flex()
                .id(SharedString::from(format!("record-item-{key}")))
                .gap_1()
                .px_3()
                .py_2()
                .border_1()
                .border_color(border)
                .rounded(radius)
                .child(div().font_weight(gpui_kit::FontWeight::SEMIBOLD).child(label.clone()).test_text(label))
                .when_some(detail, |line, detail| {
                    line.child(div().text_sm().text_color(muted).child(detail.clone()).test_text(detail))
                });
            if readable {
                line.w_40()
                    .cursor_pointer()
                    .hover(|style| style.bg(cx.theme().accent))
                    .on_click(cx.listener(move |this, _, window, cx| this.read(&target, window, cx)))
                    .into_any_element()
            } else {
                line.into_any_element()
            }
        });
        let rows: Vec<_> = rows.collect();
        let count = format!("Showing {} of {}", shown.len(), items.len());
        v_flex()
            .gap_3()
            .when(searchable, |column| {
                column.child(
                    h_flex()
                        .gap_3()
                        .items_center()
                        .child(div().w_72().child(Input::new(&self.search).prefix(IconName::Search).cleanable(true)))
                        .when(order.is_some(), |bar| {
                            bar.child(
                                Button::new("sort-items")
                                    .outline()
                                    .label(if self.newest_first { "Newest first" } else { "Oldest first" })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.newest_first = !this.newest_first;
                                        cx.notify();
                                    })),
                            )
                        })
                        .child(div().flex_1())
                        .child(div().text_sm().text_color(muted).child(count)),
                )
            })
            .child(if rows.is_empty() {
                let description = match list["empty"].as_str() {
                    Some(empty) if needle.is_empty() => empty.to_owned(),
                    _ if needle.is_empty() => "There is nothing here yet.".to_owned(),
                    _ => "Try another search, or clear it.".to_owned(),
                };
                Empty::new()
                    .header(
                        EmptyHeader::new()
                            .title(EmptyTitle::new().child("Nothing to show"))
                            .description(EmptyDescription::new().child(description)),
                    )
                    .into_any_element()
            } else if readable {
                h_flex().flex_wrap().gap_2().children(rows).into_any_element()
            } else {
                v_flex().gap_2().children(rows).into_any_element()
            })
    }
}

impl Render for RecordView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let back = self.config["back"]["path"].as_str().and_then(Route::from_path);
        let mut actions = h_flex().gap_2().flex_wrap().when_some(back, |row, route| {
            row.child(
                Button::new("back-from-record")
                    .ghost()
                    .icon(IconName::ArrowLeft)
                    .label(self.config["back"]["label"].as_str().unwrap_or("Back").to_owned())
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(Navigate(route.clone())))),
            )
        });
        let (title, body) = match &self.state {
            State::Loading => (
                self.name.clone(),
                v_flex().gap_2().children((0..4usize).map(|_| Skeleton::new().h_8().w_full())).into_any_element(),
            ),
            State::Failed(message) => (
                self.name.clone(),
                parts::load_error("record-error", message.clone(), cx.listener(|this, _, _, cx| this.load(cx)))
                    .into_any_element(),
            ),
            State::Ready(loaded) => {
                let (record, items) = (loaded.record.clone(), loaded.items.clone());
                let order = self.config["list"]["order"].as_str();
                let filled = |template: &str| fill(template, &record, &items, order);
                let text = |key: &str| {
                    self.config[key].as_str().map(|path| mapped_value(&record, path)).filter(|text| !text.trim().is_empty())
                };
                let title = text("title").unwrap_or_else(|| self.name.clone());
                for action in self.actions(loaded, &title, cx) {
                    actions = actions.child(action);
                }
                let subtitle = self.config["subtitle"].as_str().and_then(filled);
                let facts = self.config["facts"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|fact| filled(fact.as_str()?))
                    .collect::<Vec<_>>()
                    .join(" · ");
                let picture = self.config["image"]
                    .is_string()
                    .then(|| self.picture(&text("image").unwrap_or_default(), &title, cx));
                let about = text("text");
                let heading = self.config["list"]["title"].as_str().map(str::to_owned);
                let has_list = self.config["list"].is_object();
                let column = v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_4()
                    .when_some(subtitle, |column, line| {
                        column.child(div().text_color(muted).child(line.clone()).test_text(line))
                    })
                    .when(!facts.is_empty(), |column| {
                        column.child(div().text_color(muted).child(facts.clone()).test_text(facts.clone()))
                    })
                    .when_some(about, |column, html| column.child(TextView::html("record-text", html)))
                    .when_some(heading, |column, heading| {
                        column.child(div().font_weight(gpui_kit::FontWeight::SEMIBOLD).child(heading))
                    })
                    .when(has_list, |column| column.child(self.render_list(&items, cx)));
                let body = h_flex().items_start().gap_6().children(picture).child(column).into_any_element();
                (title, body)
            }
        };
        v_flex()
            .size_full()
            .child(parts::page_header(title, actions, cx))
            .child(v_flex().id("record-body").flex_1().min_h_0().overflow_y_scrollbar().p_6().child(body))
    }
}

/// The record a data source answered: the object itself or its `output`. With a `key`, the source
/// lists records, and the one whose `key` is `id` is taken.
pub fn pick_record(response: &Value, key: Option<&str>, id: &str, name: &str) -> Result<Value, String> {
    let missing = || format!("There is no {} “{id}”.", name.to_lowercase());
    if let Some(key) = key {
        return table_rows(response)?.into_iter().find(|row| mapped_value(row, key) == id).ok_or_else(missing);
    }
    if response.get("success") == Some(&Value::Bool(false)) {
        let reason = response.get("error").and_then(Value::as_str).unwrap_or("it didn’t say why");
        return Err(format!("The workflow behind this screen failed: {reason}"));
    }
    let record = response.get("output").unwrap_or(response);
    match record.as_object() {
        Some(fields) if !fields.is_empty() => Ok(record.clone()),
        _ => Err(missing()),
    }
}

/// The items that belong to `record`: those whose `match.field` holds what the record holds in
/// `match.equals`. Without a `match`, all of them.
pub fn matching(items: Vec<Value>, list: &Value, record: &Value) -> Vec<Value> {
    let (Some(field), Some(equals)) = (list["match"]["field"].as_str(), list["match"]["equals"].as_str()) else {
        return items;
    };
    let wanted = mapped_value(record, equals);
    if wanted.is_empty() {
        return Vec::new();
    }
    items.into_iter().filter(|item| mapped_value(item, field) == wanted).collect()
}

/// `items` by the number at `order`, or as they came when there is none.
pub fn sorted(items: &[Value], order: Option<&str>, newest_first: bool) -> Vec<Value> {
    let mut items = items.to_vec();
    if let Some(order) = order {
        let number = |item: &Value| value_at(item, order).and_then(Value::as_f64).unwrap_or(0.);
        items.sort_by(|a, b| number(a).total_cmp(&number(b)));
    }
    if newest_first {
        items.reverse();
    }
    items
}

/// The items whose label or heading holds `search`, in order.
pub fn visible(items: &[Value], list: &Value, search: &str, newest_first: bool) -> Vec<Value> {
    let needle = search.trim().to_lowercase();
    let mut shown = sorted(items, list["order"].as_str(), newest_first);
    shown.retain(|item| {
        let label = list["label"].as_str().and_then(|template| fill(template, item, &[], None)).unwrap_or_default();
        let heading = list["heading"].as_str().map(|path| mapped_value(item, path)).unwrap_or_default();
        format!("{label}\n{heading}").to_lowercase().contains(&needle)
    });
    shown
}

/// A template such as `Updated {latest.downloaded_at|day}` filled from `record`. `{count}` is the
/// number of items, `first.` and `latest.` read the first and last of them in `order`, and `|day`
/// cuts a timestamp to its day. `None` when a value it names is empty, so the line is left out.
pub fn fill(template: &str, record: &Value, items: &[Value], order: Option<&str>) -> Option<String> {
    let mut filled = String::new();
    let mut rest = template;
    while let Some((before, after)) = rest.split_once('{') {
        let (name, after) = after.split_once('}')?;
        let (path, day) = match name.strip_suffix("|day") {
            Some(path) => (path, true),
            None => (name, false),
        };
        let ordered = || sorted(items, order, false);
        let value = if path == "count" {
            items.len().to_string()
        } else if let Some(path) = path.strip_prefix("first.") {
            ordered().first().map(|item| mapped_value(item, path)).unwrap_or_default()
        } else if let Some(path) = path.strip_prefix("latest.") {
            ordered().last().map(|item| mapped_value(item, path)).unwrap_or_default()
        } else {
            mapped_value(record, path)
        };
        if value.is_empty() {
            return None;
        }
        filled.push_str(before);
        filled.push_str(if day { value.split('T').next().unwrap_or(&value) } else { &value });
        rest = after;
    }
    filled.push_str(rest);
    Some(filled)
}

/// The letter a picture block shows when a record has no picture.
pub fn initial(title: &str) -> String {
    title.trim().chars().next().map_or_else(|| "?".to_owned(), |letter| letter.to_uppercase().collect())
}

/// A plugin package whose only content is `content_type`.
pub fn content_type_package(content_type: &Value, uid: &str) -> Value {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_is_the_answer_or_the_listed_item_with_its_key() {
        let book = json!({ "title": "Dune" });
        assert_eq!(pick_record(&book, None, "1", "Book").unwrap(), book);
        assert_eq!(pick_record(&json!({ "output": book }), None, "1", "Book").unwrap(), book);
        assert_eq!(pick_record(&json!({ "output": null }), None, "9", "Book").unwrap_err(), "There is no book “9”.");
        let failed = pick_record(&json!({ "success": false, "error": "boom" }), None, "9", "Book").unwrap_err();
        assert!(failed.contains("boom"), "{failed}");
        let listed = json!({ "output": [{ "uid": "article", "display_name": "Article" }] });
        assert_eq!(pick_record(&listed, Some("uid"), "article", "Type").unwrap()["display_name"], "Article");
        assert!(pick_record(&listed, Some("uid"), "missing", "Type").unwrap_err().contains("missing"));
    }

    #[test]
    fn items_belong_to_their_record_sort_and_search() {
        let items = vec![
            json!({ "number": 2, "title": "The storm", "book": "a" }),
            json!({ "number": 1.0, "title": "Arrival", "book": "a" }),
            json!({ "number": 10, "title": "Elsewhere", "book": "b" }),
        ];
        let list = json!({ "match": { "field": "book", "equals": "source" }, "order": "number", "label": "Chapter {number}", "heading": "title" });
        let mine = matching(items.clone(), &list, &json!({ "source": "a" }));
        assert_eq!(mine.len(), 2);
        assert!(matching(items, &list, &json!({})).is_empty());
        let titles = |rows: Vec<Value>| rows.iter().map(|row| mapped_value(row, "title")).collect::<Vec<_>>();
        assert_eq!(titles(visible(&mine, &list, "", false)), ["Arrival", "The storm"]);
        assert_eq!(titles(visible(&mine, &list, "", true)), ["The storm", "Arrival"]);
        assert_eq!(titles(visible(&mine, &list, "STORM", true)), ["The storm"]);
        assert_eq!(titles(visible(&mine, &list, "chapter 1", true)), ["Arrival"]);
    }

    #[test]
    fn templates_fill_or_are_left_out() {
        let record = json!({ "site": "x.com", "author": "" });
        let items = vec![json!({ "n": 2, "at": "2026-12-16T13:00:00" }), json!({ "n": 1, "at": "2026-12-01T00:00:00" })];
        let fill = |template: &str| super::fill(template, &record, &items, Some("n"));
        assert_eq!(fill("{site}").as_deref(), Some("x.com"));
        assert_eq!(fill("{count} chapters").as_deref(), Some("2 chapters"));
        assert_eq!(fill("Updated {latest.at|day}").as_deref(), Some("Updated 2026-12-16"));
        assert_eq!(fill("{first.n}").as_deref(), Some("1"));
        assert_eq!(fill("By {author}"), None);
    }

    #[test]
    fn a_picture_block_shows_the_first_letter_of_the_title() {
        assert_eq!(initial("  dune"), "D");
        assert_eq!(initial("Émile"), "É");
        assert_eq!(initial(""), "?");
    }

    #[test]
    fn an_exported_type_is_a_plugin_of_its_own() {
        let package = content_type_package(&json!({ "uid": "My Type!", "display_name": "Mine" }), "My Type!");
        assert_eq!(package["manifest"]["id"], "export.my-type");
        assert_eq!(package["manifest"]["database"]["contentTypes"][0]["uid"], "My Type!");
    }
}
