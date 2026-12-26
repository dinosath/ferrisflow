//! A novel of the novels plugin: its details and chapters, with a reader for each chapter.

use super::view_model::table_rows;
use crate::images;
use gpui_kit::StyledImage as _;
use crate::{
    nav::{Navigate, Route},
    parts,
};
use ferrisflow_client::{Backend, transfer};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AppContext as _, ClipboardItem, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window,
    div,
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

const NOVELS_PAGE: (&str, &str) = ("local.novels", "local_novels_novel");

struct Loaded {
    novel: Value,
    chapters: Vec<Value>,
}

enum State {
    Loading,
    Failed(SharedString),
    Ready(Loaded),
}

pub struct NovelViewer {
    backend: Rc<dyn Backend>,
    id: String,
    state: State,
    search: Entity<InputState>,
    newest_first: bool,
    bookmarked: bool,
    _load: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<Navigate> for NovelViewer {}

impl NovelViewer {
    pub fn new(backend: Rc<dyn Backend>, id: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search by chapter number or title"));
        let subscription = cx.subscribe_in(&search, window, |_, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        let mut this = Self {
            backend,
            id,
            state: State::Loading,
            search,
            newest_first: true,
            bookmarked: false,
            _load: None,
            _subscriptions: vec![subscription],
        };
        this.load(cx);
        this
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.state = State::Loading;
        let (backend, id) = (self.backend.clone(), self.id.clone());
        self._load = Some(cx.spawn(async move |this, cx| {
            let result = async {
                let message = |error: ferrisflow_client::BackendError| error.message().to_owned();
                let novel = novel_of(&backend.api_get(&format!("/api/collections/local_novels_novel/{id}")).await.map_err(message)?, &id)?;
                let source = novel["source"].as_str().unwrap_or_default().to_owned();
                let chapters = chapters_of(&backend.api_get("/api/collections/local_novels_chapter").await.map_err(message)?, &source)?;
                Ok::<_, String>(Loaded { novel, chapters })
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

    /// Copy the novel and its chapters as one document.
    fn export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let State::Ready(loaded) = &self.state else { return };
        let document = json!({
            "format": "ferrisflow.novel-export", "version": 1,
            "novel": loaded.novel, "chapters": loaded.chapters,
        });
        let title = loaded.novel["title"].as_str().unwrap_or("novel");
        let file = transfer::file_name(title, "novel.json");
        cx.write_to_clipboard(ClipboardItem::new_string(serde_json::to_string_pretty(&document).unwrap_or_default()));
        window.push_notification((NotificationType::Success, format!("Copied {file} to the clipboard.")), cx);
    }

    fn read(&mut self, chapter: &Value, window: &mut Window, cx: &mut Context<Self>) {
        let title = chapter["title"].as_str().filter(|title| !title.is_empty()).map_or_else(
            || format!("Chapter {}", chapter_number(chapter)),
            str::to_owned,
        );
        let body = SharedString::from(chapter["body"].as_str().unwrap_or_default().to_owned());
        window.open_dialog(cx, move |dialog, _, _| {
            dialog.title(title.clone()).w(gpui_kit::px(720.)).child(
                div()
                    .id("chapter-text")
                    .max_h(gpui_kit::px(520.))
                    .overflow_y_scrollbar()
                    .child(TextView::html("chapter-body", body.clone())),
            )
        });
    }

    /// The novel's cover, or a block with its first letter when it has none or it cannot load.
    fn cover(&self, novel: &Value, title: &str, cx: &Context<Self>) -> impl IntoElement + use<> {
        let source = novel["cover"].as_str().unwrap_or_default();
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
                .child(cover_initial(title)),
        }
    }

    fn render_chapters(&self, chapters: &[Value], cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let (border, radius) = (cx.theme().border, cx.theme().radius);
        let needle = self.search.read(cx).value().to_string();
        let shown = visible_chapters(chapters, &needle, self.newest_first);
        v_flex()
            .gap_3()
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(div().w_72().child(Input::new(&self.search).prefix(IconName::Search).cleanable(true)))
                    .child(
                        Button::new("sort-chapters")
                            .outline()
                            .label(if self.newest_first { "Newest first" } else { "Oldest first" })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.newest_first = !this.newest_first;
                                cx.notify();
                            })),
                    )
                    .child(div().flex_1())
                    .child(div().text_sm().text_color(muted).child(format!("Showing {} of {} chapters", shown.len(), chapters.len()))),
            )
            .child(if shown.is_empty() {
                Empty::new()
                    .header(
                        EmptyHeader::new()
                            .title(EmptyTitle::new().child("No matching chapters"))
                            .description(EmptyDescription::new().child("Try another number, or clear the search.")),
                    )
                    .into_any_element()
            } else {
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .children(shown.into_iter().map(|chapter| {
                        let number = chapter_number(&chapter);
                        let day = chapter["downloaded_at"].as_str().map(day_of).unwrap_or_default();
                        let target = chapter.clone();
                        v_flex()
                            .id(("novel-chapter", number as usize))
                            .w_40()
                            .gap_1()
                            .px_3()
                            .py_2()
                            .border_1()
                            .border_color(border)
                            .rounded(radius)
                            .cursor_pointer()
                            .hover(|style| style.bg(cx.theme().accent))
                            .on_click(cx.listener(move |this, _, window, cx| this.read(&target, window, cx)))
                            .child(div().font_weight(gpui_kit::FontWeight::SEMIBOLD).child(format!("Chapter {number}")))
                            .when(!day.is_empty(), |card| card.child(div().text_sm().text_color(muted).child(day)))
                    }))
                    .into_any_element()
            })
    }
}

impl Render for NovelViewer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let mut actions = h_flex().gap_2().child(
            Button::new("back-to-novels")
                .ghost()
                .icon(IconName::ArrowLeft)
                .label("Novels")
                .on_click(cx.listener(|_, _, _, cx| {
                    cx.emit(Navigate(Route::PluginPage(NOVELS_PAGE.0.to_owned(), NOVELS_PAGE.1.to_owned())))
                })),
        );
        let (title, body) = match &self.state {
            State::Loading => (
                "Novel".to_owned(),
                v_flex().gap_2().children((0..4usize).map(|_| Skeleton::new().h_8().w_full())).into_any_element(),
            ),
            State::Failed(message) => (
                "Novel".to_owned(),
                parts::load_error("novel-error", message.clone(), cx.listener(|this, _, _, cx| this.load(cx)))
                    .into_any_element(),
            ),
            State::Ready(loaded) => {
                let novel = &loaded.novel;
                let chapters = loaded.chapters.clone();
                let first = chapters.iter().min_by_key(|chapter| chapter_number(chapter)).cloned();
                let latest = chapters.iter().max_by_key(|chapter| chapter_number(chapter)).cloned();
                let updated = latest.as_ref().and_then(|chapter| chapter["downloaded_at"].as_str()).map(day_of);
                let author = novel["author"].as_str().filter(|text| !text.is_empty()).map(str::to_owned);
                let synopsis = novel["synopsis"].as_str().filter(|text| !text.trim().is_empty()).map(str::to_owned);
                let site = novel["source_site"].as_str().unwrap_or("Web novel").to_owned();
                actions = actions
                    .child(
                        Button::new("export-novel")
                            .outline()
                            .label("Export")
                            .on_click(cx.listener(|this, _, window, cx| this.export(window, cx))),
                    )
                    .child(
                        Button::new("bookmark-novel")
                            .outline()
                            .label(if self.bookmarked { "Bookmarked" } else { "Bookmark" })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.bookmarked = !this.bookmarked;
                                cx.notify();
                            })),
                    );
                if let Some(chapter) = latest {
                    actions = actions.child(
                        Button::new("latest-chapter")
                            .outline()
                            .label("Latest chapter")
                            .on_click(cx.listener(move |this, _, window, cx| this.read(&chapter, window, cx))),
                    );
                }
                if let Some(chapter) = first {
                    actions = actions.child(
                        Button::new("start-reading")
                            .label("Start reading")
                            .on_click(cx.listener(move |this, _, window, cx| this.read(&chapter, window, cx))),
                    );
                }
                let heading = novel["title"].as_str().unwrap_or("Untitled novel").to_owned();
                let details = [Some(site), Some(format!("{} chapters", chapters.len())), updated.map(|day| format!("Updated {day}")), author.map(|name| format!("Translated by {name}"))]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(" · ");
                let cover = self.cover(novel, &heading, cx);
                (
                    heading,
                    h_flex()
                        .items_start()
                        .gap_6()
                        .child(cover)
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_4()
                                .child(div().text_color(muted).child(details))
                                .when_some(synopsis, |column, text| column.child(div().child(text)))
                                .child(div().font_weight(gpui_kit::FontWeight::SEMIBOLD).child("Chapters"))
                                .child(self.render_chapters(&chapters, cx)),
                        )
                        .into_any_element(),
                )
            }
        };
        v_flex()
            .size_full()
            .child(parts::page_header(title, actions, cx))
            .child(v_flex().id("novel-body").flex_1().min_h_0().overflow_y_scrollbar().p_6().child(body))
    }
}

/// A chapter's number, which the source may give as a whole number or a float.
pub fn chapter_number(chapter: &Value) -> i64 {
    chapter["number"].as_i64().or_else(|| chapter["number"].as_f64().map(|number| number as i64)).unwrap_or(0)
}

/// The day part of a timestamp.
pub fn day_of(value: &str) -> String {
    value.split('T').next().unwrap_or(value).to_owned()
}

/// The novel an answer holds. The answer is the record itself or wraps it as `output`.
pub fn novel_of(response: &Value, id: &str) -> Result<Value, String> {
    if response.get("success") == Some(&Value::Bool(false)) {
        let reason = response.get("error").and_then(Value::as_str).unwrap_or("it didn’t say why");
        return Err(format!("The workflow behind this novel failed: {reason}"));
    }
    let novel = response.get("output").unwrap_or(response);
    if novel.is_object() && novel["source"].as_str().is_some() {
        Ok(novel.clone())
    } else {
        Err(format!("There is no novel “{id}”."))
    }
}

/// The chapters that belong to the novel with `source`.
pub fn chapters_of(response: &Value, source: &str) -> Result<Vec<Value>, String> {
    Ok(table_rows(response)?.into_iter().filter(|chapter| chapter["novel_source"].as_str() == Some(source)).collect())
}

/// Chapters that match `search` (a number or part of a title), in reading order or newest first.
pub fn visible_chapters(chapters: &[Value], search: &str, newest_first: bool) -> Vec<Value> {
    let needle = search.trim().to_lowercase();
    let mut shown: Vec<Value> = chapters
        .iter()
        .filter(|chapter| {
            needle.is_empty()
                || chapter_number(chapter).to_string().contains(&needle)
                || chapter["title"].as_str().is_some_and(|title| title.to_lowercase().contains(&needle))
        })
        .cloned()
        .collect();
    shown.sort_by_key(chapter_number);
    if newest_first {
        shown.reverse();
    }
    shown
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chapters() -> Vec<Value> {
        vec![
            json!({ "number": 2, "title": "The storm", "novel_source": "a" }),
            json!({ "number": 1.0, "title": "Arrival", "novel_source": "a" }),
            json!({ "number": 10, "title": "Elsewhere", "novel_source": "b" }),
        ]
    }

    #[test]
    fn chapters_belong_to_their_source_and_sort() {
        let answer = json!({ "output": chapters() });
        let mine = chapters_of(&answer, "a").unwrap();
        assert_eq!(mine.len(), 2);
        let numbers = |rows: Vec<Value>| rows.iter().map(chapter_number).collect::<Vec<_>>();
        assert_eq!(numbers(visible_chapters(&mine, "", false)), [1, 2]);
        assert_eq!(numbers(visible_chapters(&mine, "", true)), [2, 1]);
        assert_eq!(numbers(visible_chapters(&mine, "STORM", true)), [2]);
        assert_eq!(numbers(visible_chapters(&mine, "1", true)), [1]);
    }

    #[test]
    fn a_novel_needs_a_source() {
        let record = json!({ "title": "Dune", "source": "https://x" });
        assert_eq!(novel_of(&record, "1").unwrap()["title"], "Dune");
        assert_eq!(novel_of(&json!({ "output": record }), "1").unwrap()["title"], "Dune");
        assert!(novel_of(&json!({ "title": "No source" }), "9").unwrap_err().contains("9"));
        assert!(novel_of(&json!({ "success": false, "error": "boom" }), "9").unwrap_err().contains("boom"));
    }

    #[test]
    fn days_are_cut_from_timestamps() {
        assert_eq!(day_of("2026-12-16T13:00:00"), "2026-12-16");
        assert_eq!(day_of(""), "");
    }
}

/// The letter a cover block shows when a novel has no cover picture.
pub fn cover_initial(title: &str) -> String {
    title
        .trim()
        .chars()
        .next()
        .map_or_else(|| "?".to_owned(), |letter| letter.to_uppercase().collect())
}

#[cfg(test)]
mod cover_tests {
    use super::cover_initial;

    #[test]
    fn a_cover_block_shows_the_first_letter_of_the_title() {
        assert_eq!(cover_initial("  dune"), "D");
        assert_eq!(cover_initial("Émile"), "É");
        assert_eq!(cover_initial(""), "?");
    }
}
