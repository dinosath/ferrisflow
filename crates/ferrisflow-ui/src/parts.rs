//! Small, repeated pieces of presentation shared by every page.

use gpui_kit::{
    App, ClickEvent, IntoElement, ParentElement as _, SharedString,
    Styled as _, Window, div,
    prelude::FluentBuilder as _,
    component::{
        ActiveTheme as _, Sizable as _, button::ButtonVariants as _,
        alert::Alert,
        button::Button,
        h_flex, v_flex,
    },
};

/// Title row of a page: the object on the left, its commands on the right.
pub fn page_header(title: impl Into<SharedString>, actions: impl IntoElement, cx: &App) -> impl IntoElement {
    page_header_with(title.into(), actions, cx)
}

/// [`page_header`] for a title that is more than text, such as a button that turns into a rename field.
pub fn page_header_with(title: impl IntoElement, actions: impl IntoElement, cx: &App) -> impl IntoElement {
    h_flex()
        .w_full()
        .px_6()
        .py_4()
        .gap_3()
        .flex_wrap()
        .justify_between()
        .border_b_1()
        .border_color(cx.theme().border)
        .child(div().text_xl().font_weight(gpui_kit::FontWeight::SEMIBOLD).child(title))
        .child(h_flex().gap_2().flex_wrap().child(actions))
}

/// A failed load, with the way out. Errors say what happened and what to do.
pub fn load_error(
    id: &'static str, message: SharedString,
    on_retry: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let raw = message;
    let plain: SharedString = ferrisflow_client::plain_message(&raw).into();
    v_flex()
        .gap_2()
        .items_start()
        .child(Alert::error(id, plain.clone()).title("Couldn’t load this"))
        .child(
            h_flex()
                .gap_2()
                .child(Button::new((id, 1usize)).small().label("Try again").on_click(on_retry))
                // The raw message, for whoever needs to report it; it is not the first thing shown.
                .when(plain.as_ref() != raw.as_ref(), |row| {
                    row.child(Button::new((id, 2usize)).small().ghost().label("Show details").tooltip(raw.clone()))
                }),
        )
}

use gpui_kit::component::select::SelectItem;

/// One entry of a filter drop-down. `value` is "" for "all".
#[derive(Clone)]
pub struct Choice {
    pub value: SharedString,
    pub title: SharedString,
}

impl Choice {
    pub fn new(value: impl Into<SharedString>, title: impl Into<SharedString>) -> Self {
        Self { value: value.into(), title: title.into() }
    }
}

impl SelectItem for Choice {
    type Value = SharedString;

    fn title(&self) -> SharedString {
        self.title.clone()
    }

    fn value(&self) -> &Self::Value {
        &self.value
    }
}


pub type ChoiceState = gpui_kit::Entity<gpui_kit::component::select::SelectState<Vec<Choice>>>;

/// A drop-down over fixed `(value, title)` pairs with `current` selected.
pub fn choice_state(
    items: &[(&str, &str)], current: &str, window: &mut gpui_kit::Window, cx: &mut gpui_kit::App,
) -> ChoiceState {
    use gpui_kit::AppContext as _;
    let selected = items.iter().position(|(value, _)| *value == current).unwrap_or(0);
    let choices = items.iter().map(|(value, title)| Choice::new(*value, *title)).collect::<Vec<_>>();
    cx.new(|cx| {
        gpui_kit::component::select::SelectState::new(
            choices,
            Some(gpui_kit::component::IndexPath::default().row(selected)),
            window,
            cx,
        )
    })
}

/// The footer of a form dialog: Cancel, and a primary action that confirms it.
///
/// A plain `Dialog` draws no buttons of its own, so every form dialog composes this.
/// Pressing Enter in a field confirms too, through the dialog's `on_ok`.
pub fn confirm_footer(action: impl Into<SharedString>) -> impl IntoElement {
    use gpui_kit::component::{
        button::{Button, ButtonVariants as _},
        dialog::{DialogAction, DialogClose, DialogFooter},
    };
    DialogFooter::new()
        .child(DialogClose::new().trigger(|button| button.outline().label("Cancel")))
        .child(DialogAction::new().child(Button::new("confirm-dialog").primary().label(action)))
}
