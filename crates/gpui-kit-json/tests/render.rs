//! Pages in a headless window, with a host that answers when a test tells it to.
#![cfg(feature = "render")]

use futures_channel::oneshot;
use gpui_kit::component::{WindowExt as _, input::InputState};
use gpui_kit::test::{TestEventExt as _, TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Bounds, Entity, ImageSource, MouseButton, Role, TestAppContext, Window, WindowBounds,
    WindowOptions, div, prelude::*, px, size,
};
use gpui_kit_json::render::{PageHost, PageView, SourceContext};
use gpui_kit_json::{DataSourceSpec, Node, PageDocument, Place, WorkflowRef};
use serde_json::{Map, Value, json};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

type Answer = Result<Value, String>;
type Pending = futures_util::future::LocalBoxFuture<'static, Answer>;

#[derive(Default)]
struct Host {
    /// Loads by source and its input, in order.
    loads: RefCell<Vec<(String, Value)>>,
    waiting_loads: RefCell<HashMap<String, oneshot::Sender<Answer>>>,
    runs: RefCell<Vec<(String, Value)>>,
    waiting_run: RefCell<Option<oneshot::Sender<Answer>>>,
    went_to: RefCell<Vec<String>>,
    visitor: Cell<bool>,
}

fn pending(receiver: oneshot::Receiver<Answer>) -> Pending {
    Box::pin(async move { receiver.await.unwrap_or_else(|_| Err("gone".into())) })
}

struct Shared(Rc<Host>);

impl PageHost for Shared {
    fn load(&self, source: &DataSourceSpec, input: Value, _: SourceContext) -> Pending {
        let (sender, receiver) = oneshot::channel();
        self.0.loads.borrow_mut().push((source.id.to_string(), input));
        self.0.waiting_loads.borrow_mut().insert(source.id.to_string(), sender);
        pending(receiver)
    }

    fn run(&self, workflow: &WorkflowRef, input: Value) -> Pending {
        let (sender, receiver) = oneshot::channel();
        self.0.runs.borrow_mut().push((workflow.name.to_string(), input));
        *self.0.waiting_run.borrow_mut() = Some(sender);
        pending(receiver)
    }

    fn navigate(&self, to: &str, _: &mut Window, _: &mut App) {
        self.0.went_to.borrow_mut().push(to.to_owned());
    }

    fn can_run(&self) -> bool {
        !self.0.visitor.get()
    }

    fn picture(&self, _: &str) -> Option<ImageSource> {
        None
    }
}

struct Frame(Entity<PageView>);

impl Render for Frame {
    fn render(&mut self, _: &mut Window, _: &mut gpui_kit::Context<Self>) -> impl IntoElement {
        div().size_full().child(self.0.clone())
    }
}

struct Ui<'a> {
    cx: &'a mut TestAppContext,
    window: AnyWindowHandle,
    page: Entity<PageView>,
    host: Rc<Host>,
}

impl<'a> Ui<'a> {
    async fn open(cx: &'a mut TestAppContext, page: Value) -> Ui<'a> {
        Self::open_as(cx, page, json!({}), Host::default(), 1000.).await
    }

    async fn open_as(cx: &'a mut TestAppContext, page: Value, params: Value, host: Host, width: f32) -> Ui<'a> {
        cx.update(gpui_kit::init);
        let host = Rc::new(host);
        let page = Arc::new(PageDocument::from_json(page).expect("a valid page"));
        assert_eq!(page.issues(), []);
        let params: Map<String, Value> = params.as_object().cloned().unwrap();
        let view: Rc<RefCell<Option<Entity<PageView>>>> = Rc::default();
        let (window, _) = cx
            .update(|cx| {
                let (host, view) = (host.clone(), view.clone());
                gpui_kit::open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                            Default::default(),
                            size(px(width), px(900.)),
                        ))),
                        ..Default::default()
                    },
                    cx,
                    move |window, cx| {
                        let page = cx.new(|cx| PageView::new(Rc::new(Shared(host)), page, params, window, cx));
                        *view.borrow_mut() = Some(page.clone());
                        cx.new(|_| Frame(page))
                    },
                )
            })
            .await
            .expect("open the window");
        let page = view.borrow().clone().unwrap();
        let mut ui = Ui { cx, window: window.into(), page, host };
        ui.settle();
        ui
    }

    fn with<R>(&mut self, run: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        self.cx.update_window(self.window, |_, window, cx| run(window, cx)).unwrap()
    }

    fn settle(&mut self) {
        for _ in 0..3 {
            self.cx.run_until_parked();
            self.with(|window, cx| window.render_frame(cx));
        }
    }

    fn answer(&mut self, source: &str, answer: Answer) {
        let sender = self.host.waiting_loads.borrow_mut().remove(source).expect("the source is loading");
        sender.send(answer).ok();
        self.settle();
    }

    fn finish_run(&mut self, answer: Answer) {
        self.host.waiting_run.borrow_mut().take().expect("a workflow is running").send(answer).ok();
        self.settle();
    }

    fn texts(&mut self) -> Vec<String> {
        self.with(|window, _| {
            gpui_kit::base::test_support::texts(window)
                .iter()
                .filter(|text| text.visible())
                .map(|text| text.text().to_owned())
                .collect()
        })
    }

    #[track_caller]
    fn assert_shows(&mut self, text: &str) {
        let texts = self.texts();
        assert!(texts.iter().any(|shown| shown == text), "no {text:?} in {texts:?}");
    }

    #[track_caller]
    fn assert_hides(&mut self, text: &str) {
        let texts = self.texts();
        assert!(!texts.iter().any(|shown| shown == text), "{text:?} is in {texts:?}");
    }


    fn click_label(&mut self, label: &str) {
        self.with(|window, cx| {
            let found = window.find_all_by_label(label).into_iter().rfind(|element| element.visible());
            let at = found.unwrap_or_else(|| panic!("no {label:?}")).bounds().center();
            window.pointer_move(at, None, cx);
            window.pointer_down(at, MouseButton::Left, cx);
            window.pointer_up(at, MouseButton::Left, cx);
        });
        self.settle();
    }

    fn is_disabled(&mut self, label: &str) -> bool {
        self.with(|window, _| window.find_by_label(label).disabled() == Some(true))
    }

    fn input(&mut self, id: &str) -> Entity<InputState> {
        self.page.read_with(self.cx, |page, _| page.input_of(id)).expect("the input is kept")
    }

    fn type_into(&mut self, id: &str, text: &str) {
        let input = self.input(id);
        self.with(|window, cx| {
            input.update(cx, |input, cx| input.focus(window, cx));
            window.render_frame(cx);
            window.input(text, cx);
        });
        self.settle();
    }

    /// Changes the page as an editor would.
    fn edit(&mut self, change: impl FnOnce(&mut PageDocument)) {
        let mut page = self.page.read_with(self.cx, |page, _| (**page.page()).clone());
        change(&mut page);
        let view = self.page.clone();
        self.with(|window, cx| view.update(cx, |view, cx| view.set_page(Arc::new(page), window, cx)));
        self.settle();
    }

    fn runs(&self) -> Vec<(String, Value)> {
        self.host.runs.borrow().clone()
    }

    fn loads(&self) -> usize {
        self.host.loads.borrow().len()
    }
}

fn page(data: Value, children: Value) -> Value {
    json!({
        "schemaVersion": 2, "id": "p", "name": "Test", "data": data,
        "root": { "id": "root", "component": "v_flex", "props": {}, "children": children }
    })
}

fn sales() -> Value {
    json!([{ "id": "sales", "type": "workflow", "workflow": { "namespace": "shop", "name": "list-sales" } }])
}

fn table() -> Value {
    json!({
        "id": "table", "component": "DataTable",
        "props": {
            "title": "Sales", "rows": "{{ data.sales }}", "searchable": true, "empty": "No sales yet.",
            "columns": [
                { "field": "month", "label": "Month", "sortable": true },
                { "field": "total", "label": "Total", "format": "number", "sortable": true }
            ],
            "toolbar": [{ "label": "Import", "onClick": {
                "type": "workflow", "workflow": { "namespace": "shop", "name": "import" },
                "input": { "from": "file" }, "then": [{ "type": "refresh", "sources": ["sales"] }]
            } }],
            "rowActions": [{ "label": "Remove", "onClick": {
                "type": "workflow", "workflow": { "namespace": "shop", "name": "remove" },
                "input": { "month": "{{ item.month }}" }
            } }]
        }
    })
}

fn months() -> Value {
    json!([{ "month": "January", "total": 20 }, { "month": "February", "total": 5 }, { "month": "March", "total": 12 }])
}

#[gpui_kit::test]
async fn tables_and_charts_show_that_they_load_fail_are_empty_or_have_rows(cx: &mut TestAppContext) {
    let chart = json!({
        "id": "chart", "component": "BarChart",
        "props": { "title": "By month", "rows": "{{ data.sales }}", "x": "month", "empty": "Nothing to chart.",
            "series": [{ "field": "total", "label": "Total" }] }
    });
    let mut ui = Ui::open(cx, page(sales(), json!([table(), chart]))).await;
    ui.assert_shows("Sales");
    ui.assert_hides("January");
    ui.assert_hides("No sales yet.");
    assert_eq!(ui.loads(), 1, "both read one source, which loads once");

    ui.answer("sales", Ok(json!({ "items": [] })));
    ui.assert_shows("No sales yet.");
    ui.assert_shows("Nothing to chart.");

    let view = ui.page.clone();
    ui.with(|_, cx| view.update(cx, |view, cx| view.refresh(cx)));
    ui.answer("sales", Ok(json!({ "items": months() })));
    ui.assert_shows("January");
    ui.assert_shows("20");
    ui.assert_hides("Nothing to chart.");

    ui.with(|_, cx| view.update(cx, |view, cx| view.refresh(cx)));
    ui.settle();
    ui.assert_shows("January");
    ui.answer("sales", Err("The shop is closed".into()));
    ui.assert_shows("January");
    let told = ui.with(|window, cx| window.notifications(cx).len());
    assert_eq!(told, 1, "the old rows stay, and someone hears that they are old");
}

#[gpui_kit::test]
async fn data_that_never_loaded_says_why(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, page(sales(), json!([table()]))).await;
    ui.answer("sales", Err("The shop is closed".into()));
    ui.assert_shows("The shop is closed");
    ui.assert_hides("No sales yet.");
    ui.click_label("Try again");
    ui.answer("sales", Ok(months()));
    ui.assert_shows("January");
    ui.assert_hides("The shop is closed");
}

#[gpui_kit::test]
async fn slow_sources_do_not_hold_up_the_others(cx: &mut TestAppContext) {
    let sources = json!([
        { "id": "slow", "type": "workflow", "workflow": { "namespace": "shop", "name": "slow" } },
        { "id": "quick", "type": "workflow", "workflow": { "namespace": "shop", "name": "quick" } }
    ]);
    let texts = json!([
        { "id": "a", "component": "text", "props": { "text": "Slow: {{ data.slow.total }}" } },
        { "id": "b", "component": "text", "props": { "text": "Quick: {{ data.quick.total }}" } }
    ]);
    let mut ui = Ui::open(cx, page(sources, texts)).await;
    assert_eq!(ui.loads(), 2);
    ui.answer("quick", Ok(json!({ "total": 3 })));
    ui.assert_shows("Quick: 3");
    ui.answer("slow", Ok(json!({ "total": 4 })));
    ui.assert_shows("Slow: 4");
}

#[gpui_kit::test]
async fn searching_a_table_keeps_only_the_matching_rows(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, page(sales(), json!([table()]))).await;
    ui.answer("sales", Ok(months()));
    ui.click_label("Search Sales");
    ui.with(|window, cx| window.input("febr", cx));
    ui.settle();
    ui.assert_shows("February");
    ui.assert_hides("January");
    ui.click_label("Remove February");
    assert_eq!(ui.runs(), [("remove".to_owned(), json!({ "month": "February" }))]);
}

#[gpui_kit::test]
async fn bulk_actions_send_the_selected_rows_once(cx: &mut TestAppContext) {
    let mut content = page(sales(), json!([table()]));
    let workflow = |name: &str| json!({ "namespace": "shop", "name": name });
    content["root"]["children"][0]["props"]["rowKey"] = json!("month");
    content["root"]["children"][0]["props"]["bulkActions"] = json!([
        { "label": "Archive", "onClick": { "type": "workflow", "workflow": workflow("archive") } },
        { "label": "Email", "onClick": { "type": "workflow", "workflow": workflow("email"),
            "confirm": "Email {{ item.count }} months?", "input": { "months": "{{ item.rows }}", "by": "me" } } }
    ]);
    let mut ui = Ui::open(cx, content).await;
    ui.answer("sales", Ok(months()));
    ui.click_label("Select January");
    ui.click_label("Select March");
    ui.assert_shows("2 selected");
    let rows = json!([{ "month": "January", "total": 20 }, { "month": "March", "total": 12 }]);
    ui.click_label("Archive");
    assert_eq!(ui.runs(), [("archive".to_owned(), json!({ "rows": rows }))]);
    assert!(ui.is_disabled("Archive"), "it is running");
    ui.finish_run(Ok(Value::Null));
    ui.click_label("Email");
    ui.click_label("Continue");
    assert_eq!(ui.runs()[1], ("email".to_owned(), json!({ "months": rows, "by": "me" })));
}

#[gpui_kit::test]
async fn long_tables_and_repeaters_draw_only_the_rows_in_view(cx: &mut TestAppContext) {
    let rows: Vec<Value> = (0..5000).map(|n| json!({ "month": format!("Row {n}"), "total": n })).collect();
    let cards = json!({
        "id": "cards", "component": "Repeater", "props": { "rows": "{{ data.sales }}" },
        "children": [{ "id": "name", "component": "text", "props": { "text": "Card {{ item.month }}" } }]
    });
    let mut ui = Ui::open(cx, page(sales(), json!([table(), cards]))).await;
    ui.answer("sales", Ok(Value::Array(rows)));
    let texts = ui.with(|window, _| gpui_kit::base::test_support::texts(window).len());
    ui.assert_shows("Row 0");
    ui.assert_shows("Card Row 0");
    assert!(texts < 500, "{texts} texts were drawn");
}

fn form(then: Value) -> Value {
    json!({
        "id": "form", "component": "Form",
        "props": { "submit": "Add sale", "onSubmit": {
            "type": "workflow", "workflow": { "namespace": "shop", "name": "add-sale" },
            "input": { "sale": { "month": "{{ form.month }}", "total": "{{ form.total }}" }, "by": "{{ params.who }}" },
            "then": then
        } },
        "children": [
            { "id": "month_field", "component": "Field", "props": { "label": "Month" },
              "children": [{ "id": "month", "component": "Input", "props": { "name": "month", "required": true } }] },
            { "id": "total", "component": "NumberInput", "props": { "name": "total", "label": "Total", "default": 3 } }
        ]
    })
}

#[gpui_kit::test]
async fn submitting_a_form_runs_its_workflow_and_refreshes_the_table(cx: &mut TestAppContext) {
    let then = json!([
        { "type": "refresh", "sources": ["sales"] },
        { "type": "notify", "message": "Added {{ result.month }}", "tone": "success" },
        { "type": "resetForm" }
    ]);
    let content = page(sales(), json!([form(then), table()]));
    let mut ui = Ui::open_as(cx, content, json!({ "who": "Ada" }), Host::default(), 1000.).await;
    ui.answer("sales", Ok(months()));

    ui.click_label("Add sale");
    assert_eq!(ui.runs(), [], "a required field is empty");
    ui.assert_shows("This is required.");

    ui.type_into("month", "April");
    ui.click_label("Add sale");
    let sent = json!({ "sale": { "month": "April", "total": 3 }, "by": "Ada" });
    assert_eq!(ui.runs(), [("add-sale".to_owned(), sent)]);
    assert!(ui.is_disabled("Add sale"), "it cannot be sent twice");
    assert_eq!(ui.loads(), 1);

    ui.finish_run(Ok(json!({ "month": "April" })));
    assert!(!ui.is_disabled("Add sale"));
    assert_eq!(ui.loads(), 2, "the table's data loads again");
    let month = ui.input("month");
    assert_eq!(month.read_with(ui.cx, |input, _| input.value()), "", "the form is empty again");
    ui.answer("sales", Ok(json!([{ "month": "April", "total": 3 }])));
    ui.assert_shows("April");
}

#[gpui_kit::test]
async fn a_failed_run_keeps_the_form_and_does_not_refresh(cx: &mut TestAppContext) {
    let content = page(sales(), json!([form(json!([{ "type": "refresh" }, { "type": "resetForm" }]))]));
    let mut ui = Ui::open_as(cx, content, json!({ "who": "Ada" }), Host::default(), 1000.).await;
    ui.type_into("month", "April");
    ui.click_label("Add sale");
    ui.finish_run(Err("Out of stock".into()));
    let month = ui.input("month");
    assert_eq!(month.read_with(ui.cx, |input, _| input.value()), "April");
    assert_eq!(ui.loads(), 1);
    assert!(!ui.is_disabled("Add sale"));
}

#[gpui_kit::test]
async fn visitors_cannot_run_workflows(cx: &mut TestAppContext) {
    let host = Host { visitor: Cell::new(true), ..Default::default() };
    let button = json!({ "id": "go", "component": "Button", "props": { "label": "Restock", "onClick": {
        "type": "workflow", "workflow": { "namespace": "shop", "name": "restock" } } } });
    let link = json!({ "id": "link", "component": "Button", "props": { "label": "About", "onClick": {
        "type": "navigate", "to": "/pages/about" } } });
    let mut ui =
        Ui::open_as(cx, page(sales(), json!([button, link, form(json!([])), table()])), json!({}), host, 1000.).await;
    ui.answer("sales", Ok(months()));
    for label in ["Restock", "Add sale", "Import"] {
        assert!(ui.is_disabled(label), "{label} is off");
        ui.click_label(label);
    }
    let labels: Vec<String> = ui.with(|window, _| window.elements().into_iter().filter_map(|e| e.label().map(str::to_owned)).collect());
    assert!(!labels.iter().any(|label| label.starts_with("Remove")), "rows offer nothing that would be refused");
    ui.type_into("month", "April");
    ui.with(|window, cx| window.press("enter", cx));
    ui.settle();
    assert_eq!(ui.runs(), []);
    ui.assert_shows("Sign in to use this.");
    ui.click_label("About");
    assert_eq!(*ui.host.went_to.borrow(), ["/pages/about"]);
}

#[gpui_kit::test]
async fn editing_a_node_keeps_the_controls_of_the_others(cx: &mut TestAppContext) {
    let title = json!({ "id": "title", "component": "heading", "props": { "text": "Before" } });
    let content = page(sales(), json!([title, form(json!([])), table()]));
    let mut ui = Ui::open_as(cx, content, json!({}), Host::default(), 1000.).await;
    ui.answer("sales", Ok(months()));
    ui.type_into("month", "April");
    let before = ui.input("month");

    ui.edit(|page| {
        let node = json!({ "id": "title", "component": "heading", "props": { "text": "After" } });
        let after = Node::from_json(node).unwrap();
        page.edit_node(&"title".into(), |node| *node = after);
    });
    ui.assert_shows("After");
    ui.assert_hides("Before");
    let after = ui.input("month");
    assert_eq!(before, after, "the same input");
    assert_eq!(after.read_with(ui.cx, |input, _| input.value()), "April");
    assert_eq!(ui.loads(), 1, "nothing loads again");

    ui.edit(|page| {
        page.remove(&"month_field".into()).expect("it was there");
    });
    assert!(ui.page.read_with(ui.cx, |page, _| page.input_of("month")).is_none(), "a removed control is let go");
}

#[gpui_kit::test]
async fn a_row_opens_a_sheet_filled_with_it_and_closes_when_saved(cx: &mut TestAppContext) {
    let mut content = page(sales(), json!([table()]));
    content["root"]["children"][0]["props"]["rowActions"] =
        json!([{ "label": "Edit", "onClick": { "type": "open", "overlay": "edit" } }]);
    content["overlays"] = json!([{
        "id": "edit", "kind": "sheet", "title": "Edit {{ item.month }}",
        "root": { "id": "edit_root", "component": "v_flex", "props": {}, "children": [{
            "id": "edit_form", "component": "Form",
            "props": { "submit": "Save", "onSubmit": {
                "type": "workflow", "workflow": { "namespace": "shop", "name": "save" },
                "input": { "was": "{{ item.month }}", "month": "{{ form.month }}" },
                "then": [{ "type": "close" }]
            } },
            "children": [{ "id": "edit_month", "component": "Input",
                "props": { "name": "month", "label": "Month", "default": "{{ item.month }}" } }]
        }] }
    }]);
    let mut ui = Ui::open(cx, content).await;
    ui.answer("sales", Ok(json!([{ "month": "March", "total": 1 }])));
    assert!(ui.with(|window, _| window.try_find_by_label("Save").is_none()));
    ui.click_label("Edit March");
    let month = ui.input("edit_month");
    assert_eq!(month.read_with(ui.cx, |input, _| input.value()), "March");
    ui.click_label("Save");
    assert_eq!(ui.runs(), [("save".to_owned(), json!({ "was": "March", "month": "March" }))]);
    ui.finish_run(Ok(Value::Null));
    ui.cx.executor().advance_clock(Duration::from_secs(1));
    ui.settle();
    assert!(ui.with(|window, _| window.try_find_by_label("Save").is_none()), "the sheet is closed");
}

#[gpui_kit::test]
async fn state_filters_a_source_once_it_settles(cx: &mut TestAppContext) {
    let sources = json!([{ "id": "sales", "type": "workflow",
        "workflow": { "namespace": "shop", "name": "list-sales" }, "input": { "region": "{{ state.region }}" } }]);
    let picks = json!([
        { "id": "north", "component": "Button", "props": { "label": "North", "onClick": {
            "type": "setState", "key": "region", "value": "north" } } },
        { "id": "south", "component": "Button", "props": { "label": "South", "onClick": {
            "type": "setState", "key": "region", "value": "south" } } },
        { "id": "now", "component": "text", "props": { "text": "Region: {{ state.region }}" } },
        { "id": "only", "component": "text", "props": { "text": "Cold" },
          "visibleWhen": { "value": "state.region", "equals": "north" } }
    ]);
    let mut content = page(sources, picks);
    content["state"] = json!({ "region": "all" });
    let mut ui = Ui::open(cx, content).await;
    ui.assert_shows("Region: all");
    ui.assert_hides("Cold");
    ui.click_label("South");
    ui.click_label("North");
    ui.assert_shows("Region: north");
    ui.assert_shows("Cold");
    ui.cx.executor().advance_clock(Duration::from_millis(300));
    ui.settle();
    let loads: Vec<Value> = ui.host.loads.borrow().iter().map(|(_, input)| input["region"].clone()).collect();
    assert_eq!(loads, ["all", "north"], "the value in between is skipped");
}

#[gpui_kit::test]
async fn narrow_pages_use_the_compact_layout(cx: &mut TestAppContext) {
    let content = page(json!([]), json!([
        { "id": "wide", "component": "text", "props": { "text": "Wide only" }, "style": { "hide_on": ["compact"] } },
        { "id": "any", "component": "text", "props": { "text": "Always" } }
    ]));
    let mut ui = Ui::open_as(cx, content, json!({}), Host::default(), 400.).await;
    ui.assert_shows("Always");
    ui.assert_hides("Wide only");
}

/// A field across all columns once asked for twelve of them, which squeezed the others.
#[gpui_kit::test]
async fn a_wide_field_leaves_the_others_their_columns(cx: &mut TestAppContext) {
    let field = |name: &str, wide: bool| {
        json!({ "id": format!("{name}_field"), "component": "Field", "props": { "label": name, "wide": wide },
            "children": [{ "id": name, "component": "Input", "props": { "name": name } }] })
    };
    let form = json!([{ "id": "form", "component": "Form", "props": { "columns": 2 },
        "children": [field("Notes", true), field("First", false), field("Second", false)] }]);
    let mut ui = Ui::open(cx, page(json!([]), form)).await;
    let mut width = |label: &str| ui.with(|window, _| f32::from(window.find_by_label(label).bounds().size.width));
    let (all, first, second) = (width("Notes"), width("First"), width("Second"));
    assert!((first - second).abs() < 2., "{first} and {second}");
    assert!(first * 2. > all * 0.9, "{first} of {all}");
}

/// Every component draws with its starting settings, on data and without.
#[gpui_kit::test]
async fn every_component_draws(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, page(json!([]), json!([]))).await;
    for spec in gpui_kit_json::COMPONENTS {
        if matches!(spec.name, "Tab" | "AccordionItem" | "Slot") {
            continue;
        }
        ui.edit(|page| {
            *page = PageDocument::blank("p", "Test");
            let node = page.starter(spec.name).expect(spec.name);
            let place = Place { parent: page.root.id.clone(), index: 0 };
            assert!(page.insert(&place, Arc::new(node)), "{}", spec.name);
        });
    }
}

#[gpui_kit::test]
async fn tabs_draw_the_open_tab(cx: &mut TestAppContext) {
    let tab = |id: &str, title: &str, text: &str| {
        json!({ "id": id, "component": "Tab", "props": { "title": title },
            "children": [{ "id": format!("{id}_text"), "component": "text", "props": { "text": text } }] })
    };
    let tabs = json!([{ "id": "tabs", "component": "Tabs", "props": {},
        "children": [tab("one", "First", "Inside one"), tab("two", "Second", "Inside two")] }]);
    let mut ui = Ui::open(cx, page(json!([]), tabs)).await;
    ui.assert_shows("Inside one");
    ui.assert_hides("Inside two");
    let second = ui.with(|window, _| window.find_all_by_role(Role::Tab).len());
    assert_eq!(second, 2);
    ui.click_label("Second");
    ui.assert_shows("Inside two");
    ui.assert_hides("Inside one");
}

/// Workflows cannot tell a number nobody gave from one someone took away, unless they are told.
#[gpui_kit::test]
async fn emptying_a_stored_number_clears_it_and_an_untouched_one_is_left_out(cx: &mut TestAppContext) {
    let number = |name: &str, label: &str, default: Value| {
        json!({ "id": name, "component": "NumberInput", "props": { "name": name, "label": label, "default": default } })
    };
    let form = json!({
        "id": "form", "component": "Form",
        "props": { "submit": "Save", "onSubmit": {
            "type": "workflow", "workflow": { "namespace": "shop", "name": "save" },
            "input": { "total": "{{ form.total }}", "tax": "{{ form.tax }}", "share": "{{ form.share }}" }
        } },
        "children": [
            number("total", "Total", json!("{{ data.sales.total }}")),
            number("tax", "Tax", json!("{{ data.sales.tax }}")),
            number("share", "Share", json!(5)),
        ]
    });
    let mut ui = Ui::open(cx, page(sales(), json!([form]))).await;
    // Someone who is faster than the data still clears what it brings.
    ui.type_into("total", "7");
    ui.answer("sales", Ok(json!({ "total": 12, "tax": null })));
    for name in ["total", "share"] {
        let input = ui.input(name);
        ui.with(|window, cx| input.update(cx, |input, cx| input.focus(window, cx)));
        ui.settle();
        ui.with(|window, cx| {
            window.press("ctrl-a", cx);
            window.press("backspace", cx);
        });
        ui.settle();
    }
    ui.click_label("Save");
    assert_eq!(
        ui.runs(),
        [("save".to_owned(), json!({ "total": null }))],
        "the total was stored, there never was a tax, and the share was only suggested"
    );
    ui.finish_run(Ok(Value::Null));
    ui.type_into("tax", "3");
    ui.click_label("Save");
    assert_eq!(ui.runs()[1].1, json!({ "total": null, "tax": 3 }));
}

#[gpui_kit::test]
async fn tables_cards_and_dialogs_grow_with_the_text(cx: &mut TestAppContext) {
    let rows: Vec<Value> = (0..200).map(|n| json!({ "month": format!("Row {n}"), "place": format!("At {n}") })).collect();
    let table = json!({
        "id": "table", "component": "DataTable",
        "props": { "rows": "{{ data.sales }}", "columns": [
            { "field": "month", "width": "xs", "sortable": true }, { "field": "place" },
        ], "toolbar": [{ "label": "More", "onClick": { "type": "open", "overlay": "more" } }] }
    });
    let cards = json!({
        "id": "cards", "component": "Repeater", "props": { "rows": "{{ data.sales }}" }, "style": { "height": "sm" },
        "children": [{ "id": "name", "component": "text", "props": { "text": "Card {{ item.month }}" } }]
    });
    let mut content = page(sales(), json!([cards, table]));
    content["overlays"] = json!([{ "id": "more", "kind": "dialog", "title": "More",
        "root": { "id": "more_root", "component": "v_flex", "children": [
            { "id": "note", "component": "Button", "props": { "label": "Note", "onClick": { "type": "close" } }, "style": { "width": "full" } }] } }]);
    let mut ui = Ui::open(cx, content).await;
    ui.answer("sales", Ok(Value::Array(rows)));

    fn at(ui: &mut Ui, text: &str) -> gpui_kit::Point<gpui_kit::Pixels> {
        ui.with(|window, _| {
            let texts = gpui_kit::base::test_support::texts(window);
            texts.iter().find(|shown| shown.text() == text).unwrap_or_else(|| panic!("no {text:?}")).bounds().origin
        })
    }
    fn zoom(ui: &mut Ui, size: f32) {
        ui.with(|_, cx| gpui_kit::component::Theme::global_mut(cx).font_size = px(size));
        ui.with(|window, _| window.refresh());
        ui.settle();
    }
    let measure = |ui: &mut Ui| {
        let (first, second, place) = (at(ui, "Row 0"), at(ui, "Row 1"), at(ui, "At 0"));
        ui.click_label("More");
        // The dialog has 17 pixels of padding and border at each side, at any size of text.
        let dialog = f32::from(ui.with(|window, _| window.find_by_label("Note").bounds().size.width)) + 34.;
        ui.click_label("Note");
        ui.cx.executor().advance_clock(Duration::from_secs(1));
        ui.settle();
        [f32::from(second.y - first.y), f32::from(place.x - first.x), dialog]
    };
    let before = measure(&mut ui);
    assert_eq!(before[..2], [32., 192.]);
    zoom(&mut ui, 24.);
    let after = measure(&mut ui);
    for (before, after) in before.iter().zip(after) {
        assert!((after / before - 1.5).abs() < 0.02, "{before} became {after}");
    }
    ui.assert_shows("Card Row 0");
    zoom(&mut ui, 16.);
    assert_eq!(measure(&mut ui), before);
}

/// The parsed text is kept while its source stays the same. Parsing again would drop the selection.
#[gpui_kit::test]
async fn rich_text_is_not_parsed_again_when_something_else_changes(cx: &mut TestAppContext) {
    use gpui_kit::base::TextSelection;
    let content = page(sales(), json!([
        { "id": "above", "component": "heading", "props": { "text": "Above" } },
        { "id": "about", "component": "TextView", "props": { "text": "Some **bold** words\n{{ state.about }}" } },
        { "id": "below", "component": "heading", "props": { "text": "Below" } },
        { "id": "total", "component": "text", "props": { "text": "{{ data.sales.total }} {{ state.title }}" } },
    ]));
    let mut ui = Ui::open(cx, content).await;
    ui.with(|window, cx| {
        let texts = gpui_kit::base::test_support::texts(window);
        let of = |text: &str| texts.iter().find(|shown| shown.text() == text).unwrap().bounds();
        let (above, below) = (of("Above"), of("Below"));
        let line = above.bottom() + px(8.);
        window.drag(gpui_kit::point(above.left() + px(1.), line), gpui_kit::point(above.left() + px(400.), line), cx);
        assert!(line < below.top());
    });
    ui.settle();
    let selected = |ui: &mut Ui| ui.with(|window, cx| TextSelection::selected_text(window, cx));
    let chosen = selected(&mut ui);
    assert!(chosen.contains("bold"), "{chosen:?}");

    let view = ui.page.clone();
    ui.answer("sales", Ok(json!({ "total": 4 })));
    ui.with(|_, cx| view.update(cx, |view, cx| view.set_state("title", json!("sold"), cx)));
    ui.settle();
    ui.assert_shows("4 sold");
    ui.edit(|page| {
        page.edit_node(&"above".into(), |node| node.name = "Title".into());
    });
    assert_eq!(selected(&mut ui), chosen, "it was not parsed again");

    ui.with(|_, cx| view.update(cx, |view, cx| view.set_state("about", json!("and more"), cx)));
    ui.settle();
    assert_ne!(selected(&mut ui), chosen, "a new text is parsed");
}
