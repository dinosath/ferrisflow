//! The shared table of records in a headless window.
#![cfg(feature = "render")]

use gpui_kit::component::WindowExt as _;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Bounds, Entity, Modifiers, MouseButton, Role, TestAppContext, Window, WindowBounds,
    WindowOptions, prelude::*, px, size,
};
use gpui_kit_json::render::table::{
    BulkAction, LayoutStore, RecordColumn, RecordTable, RecordTableSpec, RecordTableState, RowAction,
};
use gpui_kit_json::table::{SortBy, SortValue, Wording};
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq)]
struct Pet {
    id: u32,
    name: String,
    legs: Option<u32>,
}

fn pet(id: u32, name: &str, legs: Option<u32>) -> Pet {
    Pet { id, name: name.into(), legs }
}

fn pets() -> Vec<Pet> {
    vec![pet(1, "Rex", Some(4)), pet(2, "Tweety", Some(2)), pet(3, "Nemo", None), pet(4, "Leggy", Some(100))]
}

/// What the table asked for.
#[derive(Default)]
struct Seen {
    opened: RefCell<Vec<u32>>,
    fed: RefCell<Vec<u32>>,
    deleted: RefCell<Vec<u32>>,
    exported: RefCell<Vec<u32>>,
    sorted: RefCell<Vec<Option<SortBy>>>,
    stored: Rc<RefCell<Option<String>>>,
}

struct Frame(Entity<RecordTableState<Pet>>);

impl Render for Frame {
    fn render(&mut self, _: &mut Window, _: &mut gpui_kit::Context<Self>) -> impl IntoElement {
        gpui_kit::component::v_flex().size_full().p_4().child(RecordTable::new(&self.0))
    }
}

fn spec(seen: &Rc<Seen>) -> RecordTableSpec<Pet> {
    let (opened, fed, deleted, exported) = (seen.clone(), seen.clone(), seen.clone(), seen.clone());
    let delete = BulkAction::each(
        "delete",
        Wording::delete("pet", "pets"),
        move |pet: Rc<Pet>| {
            let deleted = deleted.clone();
            async move {
                if pet.name == "Nemo" {
                    return Err("It is hiding.".into());
                }
                deleted.deleted.borrow_mut().push(pet.id);
                Ok(())
            }
        },
        |_, _| {},
    )
    .danger()
    .confirm("This can’t be undone.");
    let columns = vec![
        RecordColumn::new("name", "Name", |pet: &Pet| pet.name.clone()).grow(),
        RecordColumn::new("legs", "Legs", |pet: &Pet| pet.legs.map(|legs| legs.to_string()).unwrap_or_default())
            .sort_by(|pet| pet.legs.map_or(SortValue::Empty, SortValue::number)),
        RecordColumn::new("id", "Number", |pet: &Pet| pet.id.to_string()),
    ];
    RecordTableSpec::new("Pets", |pet: &Pet| pet.id.to_string(), |pet: &Pet| pet.name.clone(), columns)
        .searchable("Search pets")
        .on_open(move |pet, _, _| opened.opened.borrow_mut().push(pet.id))
        .row_action(RowAction::new("feed", "Feed", move |pet: &Rc<Pet>, _, _| fed.fed.borrow_mut().push(pet.id)).primary())
        .row_action(RowAction::from_bulk(delete.clone()))
        .bulk_action(BulkAction::all("export", "Export", move |pets: Vec<Rc<Pet>>, _, _| {
            exported.exported.borrow_mut().extend(pets.iter().map(|pet| pet.id));
        }))
        .bulk_action(delete)
}

fn stored(seen: &Rc<Seen>) -> LayoutStore {
    let (from, to) = (seen.stored.clone(), seen.stored.clone());
    LayoutStore::new(
        move || {
            let text = from.borrow().clone();
            async move { text }
        },
        move |text| {
            *to.borrow_mut() = Some(text);
            async {}
        },
    )
}

struct Ui<'a> {
    cx: &'a mut TestAppContext,
    window: AnyWindowHandle,
    state: Entity<RecordTableState<Pet>>,
}

impl<'a> Ui<'a> {
    async fn open(cx: &'a mut TestAppContext, spec: RecordTableSpec<Pet>) -> Ui<'a> {
        Self::open_with(cx, spec, pets(), 1000.).await
    }

    async fn open_with(cx: &'a mut TestAppContext, spec: RecordTableSpec<Pet>, rows: Vec<Pet>, width: f32) -> Ui<'a> {
        cx.update(gpui_kit::init);
        let kept: Rc<RefCell<Option<Entity<RecordTableState<Pet>>>>> = Rc::default();
        let (window, _) = cx
            .update(|cx| {
                let kept = kept.clone();
                let bounds = Bounds::new(Default::default(), size(px(width), px(700.)));
                gpui_kit::open_window(
                    WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() },
                    cx,
                    move |window, cx| {
                        let state = cx.new(|cx| RecordTableState::new(spec, window, cx));
                        state.update(cx, |state, cx| state.set_rows(rows, cx));
                        *kept.borrow_mut() = Some(state.clone());
                        cx.new(|_| Frame(state))
                    },
                )
            })
            .await
            .expect("open the window");
        let state = kept.borrow().clone().unwrap();
        let mut ui = Ui { cx, window: window.into(), state };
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

    fn set_rows(&mut self, rows: Vec<Pet>) {
        let state = self.state.clone();
        self.with(|_, cx| state.update(cx, |state, cx| state.set_rows(rows, cx)));
        self.settle();
    }

    fn names(&mut self) -> Vec<String> {
        let state = self.state.clone();
        self.with(|_, cx| state.read(cx).shown(cx).iter().map(|pet| pet.name.clone()).collect())
    }

    fn selected(&mut self) -> Vec<String> {
        let state = self.state.clone();
        self.with(|_, cx| state.read(cx).selected(cx).iter().map(ToString::to_string).collect())
    }

    /// The headings in the order they are drawn.
    fn headings(&mut self) -> Vec<String> {
        self.with(|window, _| {
            let mut found: Vec<(f32, String)> = ["Name", "Legs", "Number"]
                .iter()
                .flat_map(|name| {
                    let cells = window.find_all_by_label(name).into_iter();
                    cells.filter(|cell| cell.role() == Some(Role::ColumnHeader) && cell.visible())
                        .map(|cell| (f32::from(cell.bounds().left()), (*name).to_owned()))
                        .collect::<Vec<_>>()
                })
                .collect();
            found.sort_by(|a, b| a.0.total_cmp(&b.0));
            found.into_iter().map(|(_, name)| name).collect()
        })
    }

    fn has(&mut self, label: &str) -> bool {
        self.with(|window, _| window.find_all_by_label(label).into_iter().any(|found| found.visible()))
    }

    #[track_caller]
    fn at(&mut self, label: &str) -> gpui_kit::Point<gpui_kit::Pixels> {
        self.with(|window, _| {
            let found = window.find_all_by_label(label).into_iter().rfind(|found| found.visible());
            found.unwrap_or_else(|| panic!("no {label:?}")).bounds().center()
        })
    }

    #[track_caller]
    fn click(&mut self, label: &str) {
        let at = self.at(label);
        self.click_at(at, Modifiers::none(), MouseButton::Left);
    }

    #[track_caller]
    fn click_with(&mut self, label: &str, modifiers: Modifiers) {
        let at = self.at(label);
        self.click_at(at, modifiers, MouseButton::Left);
    }

    fn click_at(&mut self, at: gpui_kit::Point<gpui_kit::Pixels>, modifiers: Modifiers, button: MouseButton) {
        let window = self.window;
        let mut cx = gpui_kit::VisualTestContext::from_window(window, self.cx);
        cx.simulate_modifiers_change(modifiers);
        cx.simulate_mouse_move(at, None, modifiers);
        cx.simulate_mouse_down(at, button, modifiers);
        cx.simulate_mouse_up(at, button, modifiers);
        cx.simulate_modifiers_change(Modifiers::none());
        self.settle();
    }

    fn press(&mut self, key: &str) {
        gpui_kit::VisualTestContext::from_window(self.window, self.cx).simulate_keystrokes(key);
        self.settle();
    }

    fn texts(&mut self) -> Vec<String> {
        self.with(|window, _| {
            let texts = gpui_kit::base::test_support::texts(window);
            texts.iter().filter(|text| text.visible()).map(|text| text.text().to_owned()).collect()
        })
    }

    #[track_caller]
    fn assert_shows(&mut self, text: &str) {
        let texts = self.texts();
        assert!(texts.iter().any(|shown| shown == text), "no {text:?} in {texts:?}");
    }

    fn disabled(&mut self, label: &str) -> bool {
        self.with(|window, _| window.find_by_label(label).disabled() == Some(true))
    }

    fn told(&mut self) -> usize {
        self.with(|window, cx| window.notifications(cx).len())
    }
}

#[gpui_kit::test]
async fn columns_hide_show_move_and_reset(cx: &mut TestAppContext) {
    let seen = Rc::new(Seen::default());
    let mut ui = Ui::open(cx, spec(&seen).layout(stored(&seen))).await;
    assert_eq!(ui.headings(), ["Name", "Legs", "Number"]);
    ui.click("Columns");
    assert!(ui.disabled("Reset"), "nothing was changed yet");
    ui.click("Show Legs");
    assert_eq!(ui.headings(), ["Name", "Number"]);
    ui.click("Move Number up");
    ui.click("Move Number up");
    assert_eq!(ui.headings(), ["Number", "Name"]);
    ui.click("Show Name");
    assert!(ui.disabled("Show Number"), "the last column stays");
    assert_eq!(ui.headings(), ["Number"]);
    assert!(seen.stored.borrow().as_ref().is_some_and(|text| text.contains("\"o\"")), "the layout is stored");
    ui.click("Reset");
    assert_eq!(ui.headings(), ["Name", "Legs", "Number"]);
    assert_eq!(seen.stored.borrow().as_deref(), Some(r#"{"v":1}"#));
}

#[gpui_kit::test]
async fn columns_are_found_by_name_and_dragged(cx: &mut TestAppContext) {
    let seen = Rc::new(Seen::default());
    let mut ui = Ui::open(cx, spec(&seen)).await;
    // On the headings themselves.
    let (from, to) = (ui.at("Number"), ui.at("Legs"));
    let mut window = gpui_kit::VisualTestContext::from_window(ui.window, ui.cx);
    window.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    let near = gpui_kit::point(to.x - px(30.), to.y);
    for step in [gpui_kit::point(from.x - px(20.), from.y), near, near] {
        window.simulate_mouse_move(step, Some(MouseButton::Left), Modifiers::none());
    }
    window.simulate_mouse_up(near, MouseButton::Left, Modifiers::none());
    ui.settle();
    assert_eq!(ui.headings(), ["Name", "Number", "Legs"]);
    ui.click("Columns");
    let up = ui.at("Show Number").y < ui.at("Show Legs").y;
    assert!(up, "the menu follows the headings");
    ui.click("Search columns");
    ui.press("n u m");
    assert!(ui.has("Show Number") && !ui.has("Show Legs"));
}

#[gpui_kit::test]
async fn a_stored_layout_comes_back(cx: &mut TestAppContext) {
    let seen = Rc::new(Seen::default());
    *seen.stored.borrow_mut() = Some(r#"{"v":1,"o":["legs","name","gone"],"t":["id"],"s":["legs",true]}"#.into());
    let mut ui = Ui::open(cx, spec(&seen).layout(stored(&seen))).await;
    assert_eq!(ui.headings(), ["Legs", "Name"]);
    assert_eq!(ui.names(), ["Leggy", "Rex", "Tweety", "Nemo"]);
}

#[gpui_kit::test]
async fn headings_sort_by_value_with_empty_ones_last(cx: &mut TestAppContext) {
    let seen = Rc::new(Seen::default());
    let mut ui = Ui::open(cx, spec(&seen)).await;
    ui.click("Legs");
    assert_eq!(ui.names(), ["Leggy", "Rex", "Tweety", "Nemo"], "100 is more than 4");
    ui.click("Legs");
    assert_eq!(ui.names(), ["Tweety", "Rex", "Leggy", "Nemo"]);
    ui.click("Sort by Legs");
    assert_eq!(ui.names(), ["Rex", "Tweety", "Nemo", "Leggy"], "the icon goes on where the heading was");
}

#[gpui_kit::test]
async fn a_server_sorts_its_own_rows(cx: &mut TestAppContext) {
    let seen = Rc::new(Seen::default());
    let sorted = seen.clone();
    let spec = spec(&seen).on_sort(move |by, _, _| sorted.sorted.borrow_mut().push(by.cloned()));
    let mut ui = Ui::open(cx, spec).await;
    ui.click("Name");
    ui.click("Sort by Name");
    ui.click("Name");
    let by = |descending| Some(SortBy { key: "name".into(), descending });
    assert_eq!(*seen.sorted.borrow(), [by(true), by(false), None]);
    assert_eq!(ui.names(), ["Rex", "Tweety", "Nemo", "Leggy"], "the rows stay as they came");
}

#[gpui_kit::test]
async fn checkboxes_select_without_opening_the_row(cx: &mut TestAppContext) {
    let seen = Rc::new(Seen::default());
    let mut ui = Ui::open(cx, spec(&seen)).await;
    ui.click("Select Rex");
    ui.click("Select Nemo");
    assert_eq!(ui.selected(), ["1", "3"]);
    assert!(seen.opened.borrow().is_empty());
    ui.assert_shows("2 selected");
    assert!(!ui.has("Columns"), "the bar takes the place of the toolbar");
    ui.click("Select all rows");
    assert_eq!(ui.selected().len(), 4);
    ui.click("Select all rows");
    assert_eq!(ui.selected(), [""; 0]);
    assert!(ui.has("Columns"));

    ui.click("Rex");
    assert_eq!(*seen.opened.borrow(), [1]);
    assert_eq!(ui.selected(), [""; 0], "opening is not selecting");
}

#[gpui_kit::test]
async fn ranges_and_keys_select_too(cx: &mut TestAppContext) {
    let seen = Rc::new(Seen::default());
    let mut ui = Ui::open(cx, spec(&seen)).await;
    ui.click("Select Rex");
    ui.click_with("Select Nemo", Modifiers::shift());
    assert_eq!(ui.selected(), ["1", "2", "3"]);
    ui.press("escape");
    assert_eq!(ui.selected(), [""; 0]);
    ui.press("ctrl-a");
    assert_eq!(ui.selected().len(), 4);
    ui.press("escape");
    // A row itself, past its checkbox and its name.
    let row = gpui_kit::point(ui.at("Legs").x, ui.at("Select Tweety").y);
    ui.click_at(row, Modifiers::control(), MouseButton::Left);
    assert_eq!(ui.selected(), ["2"]);
    assert!(seen.opened.borrow().is_empty());
    ui.click_at(row, Modifiers::none(), MouseButton::Left);
    ui.press("down");
    ui.press("space");
    assert_eq!(ui.selected(), ["2", "3"]);
    ui.press("enter");
    assert_eq!(*seen.opened.borrow(), [2, 3]);
}

#[gpui_kit::test]
async fn a_selection_survives_sorting_searching_and_loading(cx: &mut TestAppContext) {
    let seen = Rc::new(Seen::default());
    let mut ui = Ui::open(cx, spec(&seen)).await;
    ui.click("Search pets");
    ui.press("e");
    ui.press("m");
    assert_eq!(ui.names(), ["Nemo"]);
    ui.press("backspace backspace");
    ui.click("Select Rex");
    ui.click("Select Tweety");
    ui.click("Name");
    assert_eq!(ui.selected().len(), 2);
    let state = ui.state.clone();
    ui.with(|_, cx| state.update(cx, |state, cx| state.set_filter(|pet| pet.name != "Rex", cx)));
    ui.settle();
    ui.assert_shows("1 is hidden by the search or filters. Actions affect all 2.");
    ui.click("Export");
    assert_eq!(seen.exported.borrow().len(), 2, "the hidden one too");
    ui.set_rows(vec![pet(9, "New", None), pet(2, "Tweety", Some(2))]);
    assert_eq!(ui.selected(), ["2"], "Rex is gone");
}

#[gpui_kit::test]
async fn a_paged_table_keeps_what_is_selected_on_other_pages(cx: &mut TestAppContext) {
    let seen = Rc::new(Seen::default());
    let mut ui = Ui::open(cx, spec(&seen).paged()).await;
    ui.click("Select Rex");
    ui.set_rows(vec![pet(7, "Polly", Some(2))]);
    ui.assert_shows("1 is not on this page or hidden by the search. Actions affect all 1.");
    ui.click("Select Polly");
    ui.click("Export");
    assert_eq!(*seen.exported.borrow(), [7, 1]);
}

#[gpui_kit::test]
async fn rows_have_one_button_and_a_menu(cx: &mut TestAppContext) {
    let seen = Rc::new(Seen::default());
    let mut ui = Ui::open(cx, spec(&seen)).await;
    ui.click("Feed Tweety");
    assert_eq!(*seen.fed.borrow(), [2]);
    assert!(seen.opened.borrow().is_empty());
    ui.click("Actions for Rex");
    assert!(!ui.has("Feed"), "it has a button already");
    ui.click("Delete…");
    ui.assert_shows("This can’t be undone.");
    ui.click("Cancel");
    assert!(seen.deleted.borrow().is_empty());

    let at = ui.at("Select Tweety");
    ui.click_at(gpui_kit::point(at.x + px(200.), at.y), Modifiers::none(), MouseButton::Right);
    ui.click("Feed");
    assert_eq!(*seen.fed.borrow(), [2, 2], "a right click opens all the actions");
    ui.click("Actions for Tweety");
    ui.click("Delete…");
    ui.click("Delete");
    assert_eq!(*seen.deleted.borrow(), [2]);
}

#[gpui_kit::test]
async fn deleting_several_asks_and_keeps_what_failed_selected(cx: &mut TestAppContext) {
    let seen = Rc::new(Seen::default());
    let mut ui = Ui::open(cx, spec(&seen)).await;
    ui.click("Select all rows");
    ui.click("Delete");
    ui.assert_shows("“Rex”, “Tweety”, “Nemo”, “Leggy”");
    ui.click("Cancel");
    assert_eq!(ui.selected().len(), 4);
    assert!(seen.deleted.borrow().is_empty());
    ui.click("Delete");
    ui.click("Delete");
    assert_eq!(*seen.deleted.borrow(), [1, 2, 4]);
    assert_eq!(ui.selected(), ["3"]);
    assert_eq!(ui.told(), 1);
}

#[gpui_kit::test]
async fn long_tables_draw_only_what_is_in_view_and_narrow_ones_keep_the_ends(cx: &mut TestAppContext) {
    let seen = Rc::new(Seen::default());
    let rows = (0..5000).map(|id| pet(id, &format!("Pet {id}"), Some(id))).collect();
    let mut ui = Ui::open_with(cx, spec(&seen), rows, 420.).await;
    assert!(ui.has("Pet 0") && !ui.has("Pet 4999"));
    assert!(ui.has("Select Pet 0") && ui.has("Actions for Pet 0"), "both ends stay in a narrow window");
    ui.click("Legs");
    assert!(ui.has("Pet 4999"));
}
