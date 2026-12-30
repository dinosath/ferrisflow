//! The menu that shows, hides and reorders the columns of a table.

use super::rows::Records;
use gpui_kit::assets::IconName;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputState},
    popover::Popover,
    switch::Switch,
    table::TableState,
    v_flex,
};
use gpui_kit::{
    App, AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, rems,
};

type Table<T> = Entity<TableState<Records<T>>>;

/// A column on its way to another place in the list.
#[derive(Clone)]
struct Dragged {
    table: gpui_kit::EntityId,
    key: String,
    label: SharedString,
}

impl Render for Dragged {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .text_sm()
            .bg(cx.theme().popover)
            .text_color(cx.theme().popover_foreground)
            .border_1()
            .border_color(cx.theme().border)
            .rounded(cx.theme().radius)
            .child(self.label.clone())
    }
}

/// Changes the layout, remembers it and draws the columns again.
fn change<T: 'static>(table: &Table<T>, cx: &mut App, change: impl FnOnce(&mut crate::table::TableLayout)) {
    table.update(cx, |table, cx| {
        let records = table.delegate_mut();
        change(&mut records.layout);
        records.arrange();
        records.save(cx);
        table.refresh(cx);
        cx.notify();
    });
}

pub(super) fn columns_button<T: 'static>(table: &Table<T>, search: &Entity<InputState>, cx: &App) -> impl IntoElement + use<T> {
    let (table, search, cleared) = (table.clone(), search.clone(), search.clone());
    Popover::new("columns")
        .trigger(Button::new("columns-button").outline().icon(IconName::Columns3).label("Columns"))
        .anchor(gpui_kit::Anchor::TopRight)
        .track_focus(&search.focus_handle(cx))
        .on_open_change(move |open, window, cx| {
            if *open {
                cleared.update(cx, |search, cx| search.set_value("", window, cx));
            }
        })
        .content(move |_, _, cx| {
            let query = search.read(cx).value().trim().to_lowercase();
            let records = table.read(cx).delegate();
            let layout = &records.layout;
            let last = layout.order().len().saturating_sub(1);
            let columns = layout.order().iter().enumerate().filter_map(|(at, key)| {
                let column = records.spec.columns.iter().find(|column| *column.key == **key)?;
                let label = column.label.clone();
                label.to_lowercase().contains(&query).then_some(())?;
                Some(line(&table, at, last, key, label, layout.is_visible(key), layout.can_toggle(key), cx))
            });
            let columns: Vec<_> = columns.collect();
            let reset = table.clone();
            v_flex()
                .w(rems(18.))
                .gap_2()
                .child(Input::new(&search).small().prefix(IconName::Search).aria_label("Search columns").cleanable(true))
                .when(columns.is_empty(), |menu| {
                    let text = "No columns match.";
                    menu.child(div().py_2().text_sm().text_color(cx.theme().muted_foreground).child(text).test_text(text))
                })
                .child(v_flex().id("columns-list").max_h(rems(20.)).overflow_y_scroll().children(columns))
                .child(
                    h_flex().justify_end().pt_2().border_t_1().border_color(cx.theme().border).child(
                        Button::new("reset-columns")
                            .ghost()
                            .small()
                            .icon(IconName::RotateCcw)
                            .label("Reset")
                            .tooltip("Put the order, the widths and the hidden columns back")
                            .disabled(layout.is_default())
                            .on_click(move |_, _, cx| change(&reset, cx, |layout| layout.reset())),
                    ),
                )
        })
}

#[allow(clippy::too_many_arguments)]
fn line<T: 'static>(
    table: &Table<T>, at: usize, last: usize, key: &str, label: SharedString, visible: bool, can_toggle: bool, cx: &App,
) -> impl IntoElement + use<T> {
    let step = |name: &'static str, icon: IconName, down: bool, disabled: bool| {
        let (table, key) = (table.clone(), key.to_owned());
        let way = if down { "down" } else { "up" };
        Button::new((name, at)).ghost().xsmall().icon(icon).tooltip(format!("Move {label} {way}")).disabled(disabled).on_click(
            move |_, _, cx| {
                change(&table, cx, |layout| {
                    layout.step(&key, down);
                })
            },
        )
    };
    let toggle = {
        let (table, key) = (table.clone(), key.to_owned());
        move |visible: &bool, _: &mut Window, cx: &mut App| {
            change(&table, cx, |layout| {
                layout.set_visible(&key, *visible);
            })
        }
    };
    let dragged = Dragged { table: table.entity_id(), key: key.to_owned(), label: label.clone() };
    let (dropped, target, own) = (table.clone(), key.to_owned(), table.entity_id());
    let over = cx.theme().drop_target;
    h_flex()
        .id(("column", at))
        .w_full()
        .gap_2()
        .py_1()
        .rounded(cx.theme().radius)
        .drag_over::<Dragged>(move |style, dragged, _, _| if dragged.table == own { style.bg(over) } else { style })
        .on_drop(move |dragged: &Dragged, _, cx| {
            if dragged.table == own {
                change(&dropped, cx, |layout| {
                    layout.move_onto(&dragged.key, &target);
                })
            }
        })
        .child(
            div()
                .id(("drag", at))
                .cursor_grab()
                .text_color(cx.theme().muted_foreground)
                .child(Icon::new(IconName::GripVertical).small())
                .on_drag(dragged, |dragged, _, _, cx| cx.new(|_| dragged.clone())),
        )
        .child(
            Switch::new(("show", at))
                .small()
                .checked(visible)
                .accessibility_label(format!("Show {label}"))
                .disabled(!can_toggle)
                .on_change(toggle),
        )
        .child(div().flex_1().min_w_0().truncate().text_sm().child(label.clone()))
        .child(step("up", IconName::ArrowUp, false, at == 0))
        .child(step("down", IconName::ArrowDown, true, at == last))
}
