//! A headless window running the real app on a fresh offline database.

use ferrisflow_client::Backend;
use ferrisflow_local::LocalStore;
use gpui_kit::test::{TestEventExt as _, TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Bounds, MouseButton, PlatformInput, Role, ScrollDelta, ScrollEvent,
    TestAppContext, Window, WindowBounds,
    WindowOptions, point, px, size,
};
use std::rc::Rc;
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(10);

pub struct Ui<'a> {
    pub cx: &'a mut TestAppContext,
    handle: AnyWindowHandle,
    /// The local store and its folder, which must outlive the window.
    _store: Option<(LocalStore, tempfile::TempDir)>,
}

impl<'a> Ui<'a> {
    /// Open the app and wait until the sidebar is there.
    pub async fn start(cx: &'a mut TestAppContext) -> Ui<'a> {
        Self::start_with_width(cx, 1300.).await
    }

    /// Open the app in a window `width` pixels wide, such as a phone or a narrow window.
    pub async fn start_with_width(cx: &'a mut TestAppContext, width: f32) -> Ui<'a> {
        Self::start_prepared(cx, width, async |_| {}).await
    }

    /// Open the app on a store that `prepare` has already put something in.
    pub async fn start_prepared(
        cx: &'a mut TestAppContext,
        width: f32,
        prepare: impl AsyncFnOnce(Rc<dyn Backend>),
    ) -> Ui<'a> {
        let dir = tempfile::tempdir().unwrap();
        let store = LocalStore::open(dir.path()).unwrap();
        prepare(store.backend()).await;
        let mut ui = Self::open(cx, width, store.backend()).await;
        ui._store = Some((store, dir));
        // The rail labels Home as a control; the bottom tabs of a narrow window draw it as text.
        ui.wait_until("the app", |ui| ui.has("Home") || ui.shows_text("Home"));
        ui
    }

    /// Open the app on any backend, without waiting for a particular screen.
    pub async fn open(cx: &'a mut TestAppContext, width: f32, backend: Rc<dyn Backend>) -> Ui<'a> {
        cx.executor().allow_parking();
        cx.update(ferrisflow_ui::init);
        let (handle, _) = cx
            .update(|cx| {
                gpui_kit::open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                            Default::default(),
                            size(px(width), px(800.)),
                        ))),
                        ..Default::default()
                    },
                    cx,
                    move |window, cx| cx.new(|cx| ferrisflow_ui::FerrisflowApp::new(backend, window, cx)),
                )
            })
            .await
            .expect("open the window");
        Ui { cx, handle, _store: None }
    }

    /// The local store the app is open on, to set things up and to see what was stored.
    pub fn backend(&self) -> Rc<dyn Backend> {
        self._store.as_ref().expect("the app was opened on a local store").0.backend()
    }

    pub fn with<R>(&mut self, run: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        self.cx.update_window(self.handle, |_, window, cx| run(window, cx)).unwrap()
    }

    /// Let queued work and the database's replies reach the views.
    pub fn settle(&mut self) {
        for _ in 0..3 {
            self.cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(15));
        }
        self.cx.run_until_parked();
        self.with(|window, cx| window.render_frame(cx));
    }

    /// Every label on screen, for failure messages.
    pub fn labels(&mut self) -> Vec<String> {
        self.with(|window, _| {
            let mut labels: Vec<String> = window
                .elements()
                .into_iter()
                .filter(|element| element.visible())
                .filter_map(|element| element.label().map(str::to_owned))
                .collect();
            labels.dedup();
            labels
        })
    }

    pub fn has(&mut self, label: &str) -> bool {
        self.settle();
        self.with(|window, _| window.find_all_by_label(label).iter().any(|element| element.visible()))
    }

    /// Whether a visible element with this role and label is on screen.
    pub fn has_role(&mut self, role: Role, label: &str) -> bool {
        self.settle();
        self.with(|window, _| {
            window
                .find_all_by_label(label)
                .iter()
                .any(|element| element.visible() && element.role() == Some(role))
        })
    }

    /// How many visible elements have a label starting with `prefix`.
    pub fn count_prefixed(&mut self, prefix: &str) -> usize {
        self.settle();
        self.labels().iter().filter(|label| label.starts_with(prefix)).count()
    }

    /// Check `done` until it holds. The app moves on between checks, so `done` need not settle.
    pub fn wait_until(&mut self, what: &str, mut done: impl FnMut(&mut Ui<'a>) -> bool) {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            if done(self) {
                return;
            }
            if Instant::now() > deadline {
                panic!("timed out waiting for {what}; on screen: {:?}", self.labels());
            }
            self.settle();
        }
    }

    /// Whether a visible text element shows exactly this text. Labels only cover controls, so
    /// plain copy such as an empty state is read from the text the screen paints.
    pub fn shows_text(&mut self, text: &str) -> bool {
        self.settle();
        self.with(|window, _| {
            gpui_kit::base::test_support::texts(window).iter().any(|shown| shown.visible() && shown.text() == text)
        })
    }

    pub fn wait_for_text(&mut self, text: &str) {
        self.wait_until(&format!("the text {text:?}"), |ui| ui.shows_text(text));
    }
    pub fn wait_for_label(&mut self, label: &str) {
        self.wait_until(&format!("“{label}”"), |ui| ui.has(label));
    }

    pub fn wait_until_gone(&mut self, label: &str) {
        self.wait_until(&format!("“{label}” to go away"), |ui| !ui.has(label));
    }

    /// Click the last visible element with this label (a dialog draws after the page).
    pub fn click(&mut self, label: &str) {
        self.click_matching(label, None)
    }

    pub fn click_role(&mut self, role: Role, label: &str) {
        self.click_matching(label, Some(role))
    }

    fn click_matching(&mut self, label: &str, role: Option<Role>) {
        self.wait_until(&format!("“{label}” to click"), |ui| {
            ui.has(label)
        });
        let found = self.with(|window, _| {
            window
                .find_all_by_label(label)
                .into_iter()
                .filter(|element| element.visible() && role.is_none_or(|role| element.role() == Some(role)))
                .map(|element| element.bounds().center())
                .next_back()
        });
        let Some(at) = found else { panic!("no visible “{label}”; on screen: {:?}", self.labels()) };
        self.with(|window, cx| {
            window.pointer_move(at, None, cx);
            window.pointer_down(at, MouseButton::Left, cx);
            window.pointer_up(at, MouseButton::Left, cx);
        });
        self.settle();
    }

    /// Click the first visible text that is exactly this, such as a row that is not a button.
    pub fn click_text(&mut self, text: &str) {
        self.wait_for_text(text);
        let at = self.with(|window, _| {
            let texts = gpui_kit::base::test_support::texts(window);
            let shown = texts.iter().find(|shown| shown.visible() && shown.text() == text);
            shown.map(|shown| shown.bounds().center())
        });
        let Some(at) = at else { panic!("the text {text:?} went away") };
        self.with(|window, cx| {
            window.pointer_move(at, None, cx);
            window.pointer_down(at, MouseButton::Left, cx);
            window.pointer_up(at, MouseButton::Left, cx);
        });
        self.settle();
    }

    /// Turn the wheel over the right of the window, where a sheet's long form or a page scrolls.
    pub fn scroll_sheet(&mut self, pixels: f32) {
        self.settle();
        self.with(|window, cx| {
            let at = point(window.viewport_size().width - px(200.), window.viewport_size().height / 2.);
            window.pointer_move(at, None, cx);
            window.dispatch_event(
                PlatformInput::Scroll(ScrollEvent {
                    position: at,
                    delta: ScrollDelta::Pixels(point(px(0.), px(-pixels))),
                    ..Default::default()
                }),
                cx,
            );
        });
        self.settle();
    }

    pub fn type_text(&mut self, text: &str) {
        self.with(|window, cx| window.input(text, cx));
        self.settle();
    }

    pub fn press(&mut self, key: &str) {
        self.with(|window, cx| window.press(key, cx));
        self.settle();
    }

    /// Click a field by its label, then type into it.
    pub fn fill(&mut self, label: &str, text: &str) {
        self.click_field(label);
        self.type_text(text);
    }

    /// Click a field by its label. A column of a table behind the form may be called the same.
    pub fn click_field(&mut self, label: &str) {
        let field = |role| matches!(role, Role::TextInput | Role::MultilineTextInput | Role::SearchInput | Role::PasswordInput);
        self.wait_for_label(label);
        let role = self.with(|window, _| {
            let found = window.find_all_by_label(label);
            found.iter().filter(|element| element.visible()).filter_map(|element| element.role()).find(|role| field(*role))
        });
        self.click_matching(label, role)
    }

    /// Pick an entry of the `…` menu of the row that `name` names.
    pub fn row_menu(&mut self, name: &str, entry: &str) {
        self.click(&format!("Actions for {name}"));
        self.click(entry);
    }

    /// Open a sidebar destination.
    pub fn go(&mut self, destination: &str) {
        self.click_role(Role::TreeItem, destination);
    }

    pub fn value_of(&mut self, label: &str) -> Option<String> {
        self.settle();
        self.with(|window, _| {
            window.find_all_by_label(label).iter().rev().find_map(|element| element.value().map(str::to_owned))
        })
    }

    pub fn disabled(&mut self, label: &str) -> bool {
        self.settle();
        self.with(|window, _| window.find_by_label(label).disabled() == Some(true))
    }

    /// Drag the element labelled `from` onto the element labelled `to`, from centre to centre.
    pub fn drag_label_onto(&mut self, from: &str, to: &str) {
        self.wait_for_label(from);
        self.wait_for_label(to);
        let start = self.center_of(from);
        let end = self.center_of(to);
        self.drag(start, end);
    }

    /// The centre of the first visible element with this label, in window pixels.
    pub fn center_of(&mut self, label: &str) -> (f32, f32) {
        self.settle();
        self.with(|window, _| {
            let bounds = window.find_all_by_label(label).into_iter().find(|element| element.visible()).map(|element| element.bounds());
            let Some(bounds) = bounds else { panic!("no visible element labelled {label:?}") };
            let center = bounds.center();
            (center.x.into(), center.y.into())
        })
    }

    pub fn drag(&mut self, from: (f32, f32), to: (f32, f32)) {
        self.with(|window, cx| window.drag(point(px(from.0), px(from.1)), point(px(to.0), px(to.1)), cx));
        self.settle();
    }

    /// Fail when any screen shows a load error.
    pub fn assert_no_load_error(&mut self, screen: &str) {
        self.settle();
        assert!(!self.has("Try again"), "{screen} failed to load; on screen: {:?}", self.labels());
    }
}
