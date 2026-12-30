//! Pages written as Rust. The files in `exported/` are what the exporter writes, and they are part of
//! this test, so a page that exports to code that does not compile fails the build.
//!
//! After a change to the exporter, run with `UPDATE_EXPORTED=1` to write them again.
#![allow(dead_code)]

#[path = "exported/everything.rs"]
mod everything;
#[path = "exported/summary.rs"]
mod summary;

use gpui_kit::test::{TestEventExt as _, TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    App, AppContext as _, Bounds, MouseButton, SharedString, Task, TestAppContext, Window, WindowBounds, WindowOptions, px, size,
};
use gpui_kit_json::{COMPONENTS, PageDocument, export};
use serde_json::json;
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

fn read(json: &str) -> PageDocument {
    PageDocument::from_json(serde_json::from_str(json).unwrap()).unwrap()
}

fn everything_page() -> PageDocument {
    read(include_str!("exported/everything.json"))
}

fn assert_exports_as(page: &PageDocument, name: &str, expected: &str) {
    let written = export::rust(page);
    if std::env::var_os("UPDATE_EXPORTED").is_some() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/exported").join(name);
        std::fs::write(path, &written).unwrap();
        return;
    }
    assert!(written == expected, "{name} is out of date; run with UPDATE_EXPORTED=1. It is now:\n{written}");
}

#[test]
fn a_page_with_state_exports_as_a_view() {
    assert_exports_as(&everything_page(), "everything.rs", include_str!("exported/everything.rs"));
}

#[test]
fn a_page_that_only_shows_things_exports_as_an_element() {
    assert_exports_as(&read(include_str!("exported/summary.json")), "summary.rs", include_str!("exported/summary.rs"));
}

#[test]
fn the_exported_page_uses_every_component() {
    let page = everything_page();
    let mut used = std::collections::HashSet::new();
    page.walk(&mut |node| {
        used.insert(node.kind.component());
    });
    let missing: Vec<&str> =
        COMPONENTS.iter().map(|spec| spec.name).filter(|name| !used.contains(name) && !["Slot", "Widget"].contains(name)).collect();
    assert!(missing.is_empty(), "add {missing:?} to exported/everything.json");
}

#[test]
fn text_from_a_page_cannot_become_code() {
    let page = PageDocument::from_json(json!({ "schemaVersion": 2, "id": "p", "name": "1; fn main() {}\n// x",
        "data": [{ "id": "x", "type": "static", "value": { "y": 1 } }], "root": {
        "id": "root", "component": "v_flex", "children": [
            { "id": "a\"b", "component": "text", "props": { "text": "\"); std::process::exit(1); (\"" } },
            { "id": "b", "component": "text", "props": { "text": "{{ data.x.y }} {braces} \" done" } },
        ],
    } }))
    .unwrap();
    let code = export::rust(&page);
    assert!(code.contains(r#".child("\"); std::process::exit(1); (\"")"#), "{code}");
    assert!(code.contains(r#"format!("{} {{braces}} \" done", self.x_y)"#), "{code}");
    assert!(code.starts_with("//! 1; fn main() {} // x, exported"), "{code}");
}

type Runs = Rc<RefCell<Vec<(String, Vec<(&'static str, SharedString)>)>>>;

#[derive(Default)]
struct Host {
    runs: Runs,
}

impl everything::EverythingHost for Host {
    fn run(
        &self, workflow: &str, input: Vec<(&'static str, SharedString)>, _: &mut Window, _: &mut App,
    ) -> Task<Result<(), SharedString>> {
        self.runs.borrow_mut().push((workflow.to_owned(), input));
        Task::ready(Ok(()))
    }

    fn refresh(&self, _: &[&str], _: &mut Window, _: &mut App) {}

    fn navigate(&self, _: SharedString, _: &mut Window, _: &mut App) {}
}

#[gpui_kit::test]
async fn an_exported_view_draws_and_runs_its_workflows(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let runs = Runs::default();
    let host = Rc::new(Host { runs: runs.clone() });
    // Tall enough to show the whole page.
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(Default::default(), size(px(1200.), px(5000.))))),
        ..WindowOptions::default()
    };
    let opened = cx.update(|cx| {
        gpui_kit::open_window(options, cx, move |window, cx| {
            cx.new(|cx| {
                let mut view = everything::Everything::new(host, window, cx);
                view.set_data(everything::EverythingData::default(), cx);
                view
            })
        })
    });
    let (handle, _) = opened.await.expect("open the window");
    let mut click = |label: &str| {
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            let at = window.find_by_label(label).bounds().center();
            window.pointer_move(at, None, cx);
            window.pointer_down(at, MouseButton::Left, cx);
            window.pointer_up(at, MouseButton::Left, cx);
        })
        .unwrap();
        cx.run_until_parked();
    };
    click("Send");
    click("Rows");
    click("Add book…");
    click("Cancel");
    let runs = runs.borrow();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].0, "shop/save");
    let sent = |name: &str| runs[0].1.iter().find(|(key, _)| *key == name).map(|(_, value)| value.to_string());
    assert_eq!(sent("age").as_deref(), Some("30"));
    assert_eq!(sent("kind").as_deref(), Some("b"), "a select sends its value, not its title");
    assert_eq!(sent("news").as_deref(), Some("true"));
}
