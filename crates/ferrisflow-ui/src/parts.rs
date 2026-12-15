//! Small, repeated pieces of presentation shared by every page.

use gpui_kit::{
    App, ClickEvent, IntoElement, ParentElement as _, SharedString,
    Styled as _, Window, div,
    component::{
        ActiveTheme as _, Sizable as _,
        alert::Alert,
        button::Button,
        h_flex, v_flex,
    },
};

/// Title row of a page: the object on the left, its commands on the right.
pub fn page_header(title: impl Into<SharedString>, actions: impl IntoElement, cx: &App) -> impl IntoElement {
    h_flex()
        .w_full()
        .px_6()
        .py_4()
        .gap_3()
        .justify_between()
        .border_b_1()
        .border_color(cx.theme().border)
        .child(div().text_xl().font_weight(gpui_kit::FontWeight::SEMIBOLD).child(title.into()))
        .child(h_flex().gap_2().child(actions))
}

/// A failed load, with the way out. Errors say what happened and what to do.
pub fn load_error(
    id: &'static str, message: SharedString,
    on_retry: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    v_flex()
        .gap_2()
        .items_start()
        .child(Alert::error(id, message).title("Couldn’t load this"))
        .child(Button::new((id, 1usize)).small().label("Try again").on_click(on_retry))
}
