//! A plugin's data table draws long, crawled values as tidy rows, on every backend: the offline
//! database, and a real server on SQLite or PostgreSQL.

use crate::{harness::Ui, visitor::Server};
use ferrisflow_client::Backend;
use ferrisflow_local::LocalStore;
use gpui_kit::test::{TestEventExt as _, TestQueryExt as _};
use gpui_kit::{Bounds, Pixels, PlatformInput, ScrollDelta, ScrollEvent, TestAppContext, point, px};
use serde_json::json;
use std::rc::Rc;

const HEADERS: [&str; 9] = [
    "Title", "Author", "Synopsis", "Cover", "Source", "Source site", "Last chapter", "Auto update",
    "Last checked at",
];
const SYNOPSIS: &str = "Ada and the engine";

/// Install the Library fixture and save one book whose values are far wider than a column.
async fn add_a_long_book(backend: &dyn Backend) {
    let package = serde_json::from_str(include_str!("../../../ferrisflow-server/tests/fixtures/library.plugin.json")).unwrap();
    backend.install_plugin(&package).await.unwrap();
    let book = json!({
        "title": "A Very Long Story About Nothing In Particular That Goes On And On",
        "author": "AuthorWithAVeryLongNameThatHasNoSpacesAtAllAnywhere",
        "synopsis": format!("&lt;p&gt;&lt;strong&gt;{SYNOPSIS}&lt;/strong&gt;&lt;/p&gt;\n&lt;p&gt;{}&lt;/p&gt;", "More of it. ".repeat(40)),
        "cover": format!("https://books.example.com/covers/{}.jpg", "a".repeat(120)),
        "source": "https://books.example.com/series/a-very-long-story-about-nothing-in-particular",
        "source_site": "books.example.com",
        "last_chapter": 5,
        "auto_update": true,
        "checked_at": "2026-12-29T09:50:21.123456789+00:00",
    });
    let saved = backend.api_call("POST", "/api/collections/library_book", Some(&book)).await.unwrap();
    assert_eq!(saved["success"], true, "{saved}");
}

/// Where each piece of text was drawn in the last frame.
fn texts(ui: &mut Ui) -> Vec<(String, Bounds<Pixels>)> {
    ui.settle();
    ui.with(|window, _| {
        gpui_kit::base::test_support::texts(window).iter().map(|text| (text.text().to_owned(), text.bounds())).collect()
    })
}

fn assert_the_table_is_tidy(ui: &mut Ui) {
    ui.wait_until("the Books entry", |ui| ui.has_role(gpui_kit::Role::TreeItem, "Books"));
    ui.click_role(gpui_kit::Role::TreeItem, "Books");
    ui.wait_until("the rows", |ui| ui.shows_text("books.example.com"));
    ui.settle();
    ui.assert_no_load_error("Books");

    let drawn = texts(ui);
    let headers: Vec<Bounds<Pixels>> = HEADERS
        .iter()
        .map(|header| drawn.iter().find(|(text, _)| text == header).unwrap_or_else(|| panic!("no header {header:?}: {drawn:?}")).1)
        .collect();
    let synopsis = drawn.iter().find(|(text, _)| text.starts_with(SYNOPSIS)).unwrap_or_else(|| {
        panic!("the synopsis should be drawn without its markup: {drawn:?}")
    });
    assert!(synopsis.0.ends_with('…') && synopsis.0.chars().count() <= 81, "{:?}", synopsis.0);
    assert!(!drawn.iter().any(|(text, _)| text.contains("&lt;") || text.contains("<p>")), "{drawn:?}");

    let mut row: Vec<_> = drawn
        .iter()
        .filter(|(_, bounds)| (bounds.center().y - synopsis.1.center().y).abs() < px(8.))
        .collect();
    row.sort_by(|a, b| a.1.left().partial_cmp(&b.1.left()).unwrap());
    assert!(row.len() >= HEADERS.len(), "every column has a value on the one row: {row:?}");
    for (column, ((text, cell), header)) in row.iter().zip(&headers).enumerate() {
        assert!(cell.size.height < px(30.), "{text:?} should be one line: {cell:?}");
        assert!(cell.left() >= header.left() - px(1.), "{text:?} starts before its column: {cell:?} {header:?}");
        // The next column starts where this one, and its padding, ends.
        if let Some(next) = headers.get(column + 1) {
            assert!(header.right() <= next.left(), "headers overlap: {header:?} {next:?}");
            assert!(cell.right() <= next.left(), "{text:?} runs into the next column: {cell:?} {next:?}");
        }
    }

    // The row's buttons sit side by side after the last column.
    let buttons = ui.with(|window, _| {
        ["Read…", "Edit…", "Delete…"]
            .map(|label| window.find_all_by_label(label).last().map(|element| element.bounds()).expect(label))
    });
    let last_column = headers[HEADERS.len() - 1];
    assert!(buttons[0].left() >= last_column.right(), "the buttons cover the last column: {buttons:?}");
    for pair in buttons.windows(2) {
        assert!(pair[0].right() <= pair[1].left(), "the buttons overlap: {buttons:?}");
    }

    // The table is wider than the window, so it scrolls sideways to the buttons.
    assert!(!ui.has("Delete…"), "nine columns and three buttons should not fit in 1300 pixels");
    ui.with(|window, cx| {
        let at = point(px(700.), synopsis.1.center().y);
        window.pointer_move(at, None, cx);
        window.dispatch_event(
            PlatformInput::Scroll(ScrollEvent {
                position: at,
                delta: ScrollDelta::Pixels(point(px(-5000.), px(0.))),
                ..Default::default()
            }),
            cx,
        );
    });
    ui.wait_for_label("Delete…");
}

/// The same flow against a server, signed in as the one account it has.
async fn on_a_server(cx: &mut TestAppContext, server: &'static Server) {
    let backend = server.backend();
    server.block_on(async {
        backend.sign_in("editor", crate::visitor::PASSWORD).await.unwrap();
        add_a_long_book(backend.as_ref()).await;
    });
    server.enter();
    let mut ui = Ui::open(cx, 1300., backend).await;
    assert_the_table_is_tidy(&mut ui);
}

#[gpui_kit::test]
async fn long_values_stay_in_their_columns_on_the_offline_database(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let store = LocalStore::open(dir.path()).unwrap();
    let backend: Rc<dyn Backend> = store.backend();
    tokio::runtime::Runtime::new().unwrap().block_on(add_a_long_book(backend.as_ref()));
    // GPUI may still use the store after this body returns.
    std::mem::forget((store, dir));
    let mut ui = Ui::open(cx, 1300., backend).await;
    assert_the_table_is_tidy(&mut ui);
}

#[gpui_kit::test]
async fn long_values_stay_in_their_columns_on_a_server_with_sqlite(cx: &mut TestAppContext) {
    on_a_server(cx, Server::start()).await;
}

#[gpui_kit::test]
#[ignore = "starts containers"]
async fn long_values_stay_in_their_columns_on_a_server_with_postgresql(cx: &mut TestAppContext) {
    on_a_server(cx, Server::start_on_postgres()).await;
}

#[gpui_kit::test]
async fn a_row_opens_its_record_with_the_list_that_belongs_to_it(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let store = LocalStore::open(dir.path()).unwrap();
    let backend: Rc<dyn Backend> = store.backend();
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        add_a_long_book(backend.as_ref()).await;
        for (number, book) in [(1, "a-very-long-story-about-nothing-in-particular"), (2, "another")] {
            let chapter = json!({
                "book_source": format!("https://books.example.com/series/{book}"),
                "number": number, "title": format!("Part {number}"), "body": "<p>Words.</p>",
            });
            let saved = backend.api_call("POST", "/api/collections/library_chapter", Some(&chapter)).await.unwrap();
            assert_eq!(saved["success"], true, "{saved}");
        }
    });
    std::mem::forget((store, dir));
    let mut ui = Ui::open(cx, 1300., backend).await;
    ui.wait_until("the Books entry", |ui| ui.has_role(gpui_kit::Role::TreeItem, "Books"));
    ui.click_role(gpui_kit::Role::TreeItem, "Books");
    ui.click("A Very Long Story About Nothing In Particular That Goes On And On");

    ui.wait_for_text("books.example.com · 1 chapters · By AuthorWithAVeryLongNameThatHasNoSpacesAtAllAnywhere");
    assert!(ui.shows_text("Chapter 1"));
    assert!(!ui.shows_text("Chapter 2"), "another book's chapter is not listed");
    assert!(ui.has("Export") && ui.has("Start reading") && ui.has("Latest chapter"));
    ui.click("Start reading");
    ui.wait_for_text("Words.");
    ui.press("escape");
    ui.click("Books");
    ui.wait_until("the table again", |ui| ui.shows_text("Last chapter"));
}
