use super::*;
use ferrisflow_client::HttpBackend;
use gpui_kit::test::{TestEventExt as _, TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{AnyWindowHandle, Bounds, EntityId, MouseButton, TestAppContext, WindowBounds, WindowOptions, px, size};
use serde_json::json;
use std::cell::Cell;

struct Builder<'a> {
    cx: &'a mut TestAppContext,
    window: AnyWindowHandle,
    view: Entity<PageBuilder>,
}

fn sample() -> PageDocument {
    PageDocument::from_json(json!({
        "schemaVersion": 2, "id": "p", "name": "Books", "source": "core.page",
        "root": { "id": "root", "component": "v_flex", "children": [
            { "id": "title", "component": "heading", "props": { "text": "Welcome" } },
            { "id": "form", "component": "Form", "children": [
                { "id": "author", "component": "Input", "props": { "name": "author", "label": "Written by" } },
                { "id": "pages", "component": "Input", "props": { "name": "pages", "label": "Length" } },
            ] },
        ] },
    }))
    .unwrap()
}

impl<'a> Builder<'a> {
    async fn open(cx: &'a mut TestAppContext) -> Self {
        cx.update(crate::init);
        // An address nothing can be sent to: the editor works without what it could offer to choose from.
        let backend: Rc<dyn Backend> = Rc::new(HttpBackend::new("nowhere"));
        let made: Rc<Cell<Option<Entity<PageBuilder>>>> = Rc::default();
        let bounds = WindowBounds::Windowed(Bounds::new(Default::default(), size(px(1300.), px(900.))));
        let options = WindowOptions { window_bounds: Some(bounds), ..Default::default() };
        let (window, _) = cx
            .update(|cx| {
                let made = made.clone();
                gpui_kit::open_window(options, cx, move |window, cx| {
                    let resources = cx.new(|cx| Resources::new(backend.clone(), cx));
                    let view = cx.new(|cx| PageBuilder::new(backend, sample(), None, resources, window, cx));
                    made.set(Some(view.clone()));
                    view
                })
            })
            .await
            .unwrap();
        let view = made.take().unwrap();
        let mut this = Self { cx, window, view };
        this.settle();
        this
    }

    fn edit(&mut self, edit: impl FnOnce(&mut PageDocument)) {
        let view = self.view.clone();
        self.with(|_, cx| {
            let store = view.read(cx).store.clone();
            let edited = store.update(cx, |store, cx| store.edit(cx, |page, _| Ok::<_, ()>(edit(page))));
            edited.unwrap();
        });
        // A changed data source waits a moment before it loads.
        self.cx.executor().advance_clock(Duration::from_secs(1));
        self.settle();
    }

    /// Gives the page on the canvas the output of the workflow behind one of its data sources.
    fn answer(&mut self, source: &str, output: Value) {
        let view = self.view.clone();
        self.with(|_, cx| {
            let page = view.read(cx).canvas.read(cx).page().clone();
            let data = page.read(cx).data().clone();
            data.update(cx, |data, cx| data.answer(source, Ok(output), cx));
        });
        self.settle();
    }

    fn with<R>(&mut self, run: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        self.cx.update_window(self.window, |_, window, cx| run(window, cx)).unwrap()
    }

    fn settle(&mut self) {
        self.cx.run_until_parked();
        self.with(|window, cx| window.render_frame(cx));
        self.cx.run_until_parked();
    }

    fn click(&mut self, label: &str) {
        self.with(|window, cx| {
            let target = window.find_all_by_label(label).into_iter().find(|element| element.visible());
            let target = target.unwrap_or_else(|| panic!("nothing is labelled {label:?}"));
            let at = target.bounds().center();
            window.pointer_move(at, None, cx);
            window.pointer_down(at, MouseButton::Left, cx);
            window.pointer_up(at, MouseButton::Left, cx);
        });
        self.settle();
    }

    fn press(&mut self, keys: &str) {
        for key in keys.split(' ') {
            self.with(|window, cx| window.press(key, cx));
        }
        self.settle();
    }

    fn type_text(&mut self, text: &str) {
        self.with(|window, cx| window.input(text, cx));
        self.settle();
    }

    fn page(&mut self) -> std::sync::Arc<PageDocument> {
        let view = self.view.clone();
        self.with(|_, cx| view.read(cx).store.read(cx).page().clone())
    }

    fn children(&mut self, id: &str) -> Vec<String> {
        self.page().node(&id.into()).unwrap().children.iter().map(|child| child.id.to_string()).collect()
    }

    fn text(&mut self, id: &str) -> String {
        self.page().node(&id.into()).unwrap().kind.props_json()["text"].as_str().unwrap_or_default().to_owned()
    }

    fn select(&mut self, id: &str) {
        let view = self.view.clone();
        let subject = Subject::Node(id.into());
        self.with(|_, cx| view.read(cx).store.clone().update(cx, |store, cx| store.select(subject, cx)));
        self.settle();
    }

    fn selected(&mut self) -> Subject {
        let view = self.view.clone();
        self.with(|_, cx| view.read(cx).store.read(cx).selected().clone())
    }

    /// The control an input on the page is drawn with.
    fn control(&mut self, id: &str) -> EntityId {
        let view = self.view.clone();
        let canvas = self.with(|_, cx| view.read(cx).canvas.clone());
        self.with(|_, cx| canvas.read(cx).page().read(cx).input_of(id).unwrap().entity_id())
    }

    /// The control of a setting in the inspector.
    fn setting(&mut self, id: &str, key: &str) -> EntityId {
        let view = self.view.clone();
        let subject = Subject::Node(id.into());
        self.with(|_, cx| view.read(cx).inspector.read(cx).control(&subject, key).unwrap())
    }

    /// Counts how often a panel asks to be drawn again.
    fn watch<T: 'static>(&mut self, panel: impl FnOnce(&PageBuilder) -> Entity<T>) -> Rc<Cell<usize>> {
        let count = Rc::new(Cell::new(0));
        let (seen, view) = (count.clone(), self.view.clone());
        self.with(|_, cx| {
            let panel = panel(view.read(cx));
            cx.observe(&panel, move |_, _| seen.set(seen.get() + 1)).detach();
        });
        count
    }
}

#[gpui_kit::test]
async fn typing_a_setting_changes_the_page_and_keeps_every_other_control(cx: &mut TestAppContext) {
    let mut ui = Builder::open(cx).await;
    ui.select("author");
    let label = ui.setting("author", "/props/label");
    let controls = (ui.control("author"), ui.control("pages"));
    ui.select("title");
    let text = ui.setting("title", "/props/text");

    ui.click("Text");
    ui.press("ctrl-a");
    ui.type_text("Hello");

    assert_eq!(ui.text("title"), "Hello");
    ui.with(|window, _| assert!(window.find_all_by_label("Hello on the canvas").len() == 1));
    assert_eq!(ui.setting("title", "/props/text"), text, "the field being typed in is the same one");
    assert_eq!((ui.control("author"), ui.control("pages")), controls, "the page's inputs are the same ones");
    ui.select("author");
    assert_eq!(ui.setting("author", "/props/label"), label, "the settings of another node are kept");
}

#[gpui_kit::test]
async fn typing_a_setting_the_layers_do_not_show_leaves_them_alone(cx: &mut TestAppContext) {
    let mut ui = Builder::open(cx).await;
    ui.select("author");
    let layers = ui.watch(|builder| builder.navigator.clone());
    let page = ui.watch(|builder| builder.canvas.clone());
    ui.click("Placeholder");
    let before = layers.get();
    ui.type_text("Name");
    assert_eq!(ui.page().node(&"author".into()).unwrap().kind.props_json()["placeholder"], "Name");
    assert_eq!(layers.get(), before, "the layers have nothing new to show");
    assert_eq!(page.get(), 0, "the canvas around the page has nothing new to show");
}

#[gpui_kit::test]
async fn undo_takes_back_a_word_and_redo_brings_it_again(cx: &mut TestAppContext) {
    let mut ui = Builder::open(cx).await;
    ui.select("title");
    ui.click("Text");
    ui.type_text(" back");
    assert_eq!(ui.text("title"), "Welcome back");
    ui.click("Undo");
    assert_eq!(ui.text("title"), "Welcome", "letters typed together are one step");
    ui.with(|window, _| assert_eq!(window.find_by_label("Text").value(), Some("Welcome"), "the field follows"));
    ui.click("Redo");
    assert_eq!(ui.text("title"), "Welcome back");
}

#[gpui_kit::test]
async fn the_keyboard_edits_the_selected_component(cx: &mut TestAppContext) {
    let mut ui = Builder::open(cx).await;
    ui.click("Welcome on the canvas");
    assert_eq!(ui.selected(), Subject::Node("title".into()));

    ui.press("ctrl-d");
    assert_eq!(ui.children("root"), ["title", "heading-1", "form"]);
    ui.press("alt-down");
    assert_eq!(ui.children("root"), ["title", "form", "heading-1"]);
    ui.press("delete");
    assert_eq!(ui.children("root"), ["title", "form"]);
    ui.press("ctrl-z ctrl-z ctrl-z");
    assert_eq!(ui.children("root"), ["title", "form"]);
    assert_eq!(ui.selected(), Subject::Node("title".into()), "undo goes back to what was selected");
    ui.press("ctrl-shift-z");
    assert_eq!(ui.children("root"), ["title", "heading-1", "form"]);

    ui.press("ctrl-c");
    ui.select("form");
    ui.press("ctrl-v");
    assert_eq!(ui.children("form"), ["author", "pages", "heading-2"], "a form takes it inside");
}

#[gpui_kit::test]
async fn delete_in_a_field_only_deletes_text(cx: &mut TestAppContext) {
    let mut ui = Builder::open(cx).await;
    ui.select("title");
    ui.click("Text");
    ui.press("ctrl-a");
    ui.press("delete");
    ui.press("delete");
    ui.press("backspace");
    assert_eq!(ui.children("root"), ["title", "form"]);
    assert_eq!(ui.text("title"), "");
}

#[gpui_kit::test]
async fn the_arrow_keys_walk_the_layers(cx: &mut TestAppContext) {
    let mut ui = Builder::open(cx).await;
    ui.click("Welcome");
    assert_eq!(ui.selected(), Subject::Node("title".into()));
    ui.press("down");
    assert_eq!(ui.selected(), Subject::Node("form".into()));
    // Left closes the form, so the next one down is not inside it.
    ui.press("left");
    ui.with(|window, _| assert!(window.find_all_by_label("author").is_empty()));
    ui.press("right down");
    assert_eq!(ui.selected(), Subject::Node("author".into()));
}

#[gpui_kit::test]
async fn a_look_is_copied_without_its_component(cx: &mut TestAppContext) {
    let mut ui = Builder::open(cx).await;
    let view = ui.view.clone();
    ui.with(|_, cx| {
        view.read(cx).store.clone().update(cx, |store, cx| {
            let red = |node: &mut gpui_kit_json::Node| node.style.color = gpui_kit_json::ColorRole::from_name("danger");
            store.edit(cx, |page, _| page.edit_node(&"title".into(), red).ok_or(())).unwrap();
            store.copy(&"title".into(), true, cx);
            store.paste(&"form".into(), cx);
        });
    });
    let page = ui.page();
    assert_eq!(page.node(&"form".into()).unwrap().style, page.node(&"title".into()).unwrap().style);
    assert_eq!(ui.children("root"), ["title", "form"]);
}

#[gpui_kit::test]
async fn a_component_is_dragged_into_another_and_back_out(cx: &mut TestAppContext) {
    let mut ui = Builder::open(cx).await;
    let drag = |ui: &mut Builder, from: &str, to: &str, share: f32| {
        ui.with(|window, cx| {
            let bounds = |label: &str| window.find_all_by_label(label).into_iter().find(|e| e.visible()).unwrap().bounds();
            let (from, to) = (bounds(from), bounds(to));
            let end = gpui_kit::point(to.center().x, to.top() + to.size.height * share);
            window.drag(from.center(), end, cx);
        });
        ui.settle();
    };
    // On the canvas, over the middle of the first input, which holds nothing: before or after it.
    drag(&mut ui, "Welcome on the canvas", "author on the canvas", 0.9);
    assert_eq!(ui.children("form"), ["author", "title", "pages"]);
    // In the layers, above the form.
    drag(&mut ui, "Welcome", "Form", 0.1);
    assert_eq!(ui.children("root"), ["title", "form"]);
    drag(&mut ui, "Form", "author", 0.5);
    assert_eq!(ui.children("root"), ["title", "form"], "nothing goes into itself");
}

#[gpui_kit::test]
async fn json_that_is_not_a_page_changes_nothing_and_is_not_thrown_away(cx: &mut TestAppContext) {
    let mut ui = Builder::open(cx).await;
    ui.click("JSON");
    ui.click("Page document");
    ui.press("ctrl-a");
    ui.type_text("{\"schemaVersion\": 2");
    ui.click("Build");
    let mode = |ui: &mut Builder| {
        let view = ui.view.clone();
        ui.with(|_, cx| view.read(cx).mode)
    };
    assert_eq!(mode(&mut ui), Mode::Json, "leaving would lose what was written");
    assert_eq!(ui.children("root"), ["title", "form"]);
    ui.type_text(", \"id\": \"p\", \"name\": \"B\", \"root\": { \"id\": \"root\", \"component\": \"v_flex\" } }");
    ui.click("Build");
    assert_eq!(mode(&mut ui), Mode::Build);
    assert!(ui.children("root").is_empty());
}

#[gpui_kit::test]
async fn hidden_layers_and_new_components_can_be_undone(cx: &mut TestAppContext) {
    let mut ui = Builder::open(cx).await;
    ui.click("Hide Welcome");
    assert!(ui.page().node(&"title".into()).unwrap().hidden);
    ui.click("Components");
    ui.click("Find a component");
    ui.type_text("divid");
    ui.click("Divider");
    assert_eq!(ui.children("root").len(), 3);
    ui.click("Undo");
    ui.click("Undo");
    assert_eq!(*ui.page(), sample());
}

fn with_books(page: &mut PageDocument) {
    let sources = json!([
        { "id": "books", "type": "workflow", "workflow": { "namespace": "anyone", "name": "whatever" }, "select": "rows" },
        { "id": "other", "type": "workflow", "workflow": { "namespace": "anyone", "name": "else" } },
    ]);
    page.data = serde_json::from_value(sources).unwrap();
    let table = json!({ "id": "table", "component": "DataTable", "props": { "rows": "{{ data.books }}" } });
    let table = std::sync::Arc::new(gpui_kit_json::Node::from_json(table).unwrap());
    page.edit_node(&"root".into(), |root| root.children.push(table));
}

#[gpui_kit::test]
async fn columns_offer_the_fields_a_workflow_returned(cx: &mut TestAppContext) {
    let mut ui = Builder::open(cx).await;
    ui.edit(with_books);
    ui.select("table");
    ui.answer("books", json!({ "rows": [{ "title": "Dune", "stats": { "pages": 412 } }] }));
    let columns = |ui: &mut Builder| ui.page().node(&"table".into()).unwrap().kind.props_json()["columns"].clone();
    ui.click("Add column");
    assert_eq!(columns(&mut ui), json!([{ "field": "title", "label": "Title" }]));
    ui.click("Choose field");
    ui.click("Stats pages");
    assert_eq!(columns(&mut ui)[0]["field"], "stats.pages");
}

/// Working the settings out writes the selection as JSON, which a large page should not pay for on
/// every edit.
#[gpui_kit::test]
async fn the_settings_rest_while_something_else_changes(cx: &mut TestAppContext) {
    let mut ui = Builder::open(cx).await;
    ui.edit(with_books);
    ui.select("table");
    let drawn = ui.watch(|builder| builder.inspector.clone());
    ui.edit(|page| {
        page.edit_node(&"author".into(), |node| node.name = "Writer".into());
    });
    ui.answer("other", json!([{ "x": 1 }]));
    let view = ui.view.clone();
    ui.with(|_, cx| view.read(cx).store.clone().update(cx, |store, cx| store.undo(cx)));
    ui.settle();
    assert_eq!(drawn.get(), 0, "nothing about the table changed");

    ui.answer("books", json!({ "rows": [{ "title": "Dune" }] }));
    assert_eq!(drawn.get(), 1, "its fields did");
    ui.edit(|page| {
        page.edit_node(&"table".into(), |node| node.name = "Shelf".into());
    });
    assert_eq!(drawn.get(), 2);
    ui.with(|window, _| assert_eq!(window.find_by_label("Name in Layers").value(), Some("Shelf")));
}

/// The panels at the sides hold text, so they widen with it and keep the share someone gave them.
#[gpui_kit::test]
async fn the_side_panels_grow_with_the_text(cx: &mut TestAppContext) {
    let mut ui = Builder::open(cx).await;
    let widths = |ui: &mut Builder| {
        let view = ui.view.clone();
        ui.with(|_, cx| view.read(cx).sides.state.read(cx).sizes().iter().map(|size| f32::from(*size)).collect::<Vec<_>>())
    };
    let before = widths(&mut ui);
    assert_eq!((before[0], before[2]), (240., 300.));
    let view = ui.view.clone();
    ui.with(|window, cx| {
        let state = view.read(cx).sides.state.clone();
        state.update(cx, |state, cx| state.resize_panel(0, px(280.), window, cx));
    });
    ui.settle();
    let dragged = widths(&mut ui);
    ui.with(|window, cx| {
        gpui_kit::component::Theme::global_mut(cx).font_size = px(20.);
        window.refresh();
    });
    ui.settle();
    let zoomed = widths(&mut ui);
    assert!((zoomed[0] - dragged[0] * 1.25).abs() < 1., "{dragged:?} became {zoomed:?}");
    assert!((zoomed[2] - dragged[2] * 1.25).abs() < 1., "{dragged:?} became {zoomed:?}");
}
