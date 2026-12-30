//! What the screens with a table of records have in common.

use crate::parts;
use ferrisflow_client::{Backend, BackendError, Remote};
use gpui_kit::assets::IconName;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::{
    ActiveTheme as _,
    button::Button,
    empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyTitle},
    v_flex,
};
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Entity, IntoElement, ParentElement as _, SharedString, Styled as _, WeakEntity, Window,
    div, prelude::FluentBuilder as _,
};
use gpui_kit_json::render::table::{BulkAction, LayoutStore, RecordTable, RecordTableState};
use gpui_kit_json::table::{Wording, layout_key};
use std::rc::Rc;

/// The place for the layout of the table named `id`, in the preferences of this device. A layout that
/// can't be read or written, as for a visitor, only lasts as long as the screen.
pub(crate) fn layout(backend: &Rc<dyn Backend>, id: &str) -> LayoutStore {
    let (key, reads, writes) = (layout_key(id), backend.clone(), backend.clone());
    let kept = key.clone();
    LayoutStore::new(
        move || {
            let (backend, key) = (reads.clone(), key.clone());
            async move { backend.preference(&key).await.ok().flatten() }
        },
        move |layout| {
            let (backend, key) = (writes.clone(), kept.clone());
            async move {
                backend.set_preference(&key, &layout).await.ok();
            }
        },
    )
}

/// Something done to records one by one through the backend. `reload` follows on `view`, when it is still
/// there.
pub(crate) fn each<T: 'static, V: 'static, F>(
    id: &'static str, wording: Wording, backend: &Rc<dyn Backend>, view: WeakEntity<V>,
    run: impl Fn(Rc<dyn Backend>, Rc<T>) -> F + 'static, reload: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
) -> BulkAction<T>
where
    F: Future<Output = Result<(), BackendError>> + 'static,
{
    let backend = backend.clone();
    BulkAction::each(
        id,
        wording,
        move |record| {
            let done = run(backend.clone(), record);
            async move { done.await.map_err(|error| error.message().to_owned()) }
        },
        move |window, cx| {
            view.update(cx, |view, cx| reload(view, window, cx)).ok();
        },
    )
}

/// [`each`], for deleting. `note` says what goes with the records and whether they can come back.
pub(crate) fn delete<T: 'static, V: 'static, F>(
    wording: Wording, note: &'static str, backend: &Rc<dyn Backend>, view: WeakEntity<V>,
    run: impl Fn(Rc<dyn Backend>, Rc<T>) -> F + 'static, reload: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
) -> BulkAction<T>
where
    F: Future<Output = Result<(), BackendError>> + 'static,
{
    each("delete", wording, backend, view, run, reload).icon(IconName::Trash).danger().confirm(note)
}

/// The table with what `loaded` says about its rows: that they load, or why they didn't.
pub(crate) fn table<T: 'static, R>(
    state: &Entity<RecordTableState<T>>, loaded: &Remote<R>, error: &'static str,
    retry: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> RecordTable<T> {
    let failed = loaded.error().map(|message| parts::load_error(error, message.to_owned().into(), retry));
    RecordTable::new(state).loading(loaded.is_first_load()).busy(loaded.is_loading()).failed(failed)
}

/// What a screen says before there are any records, with a way to make the first.
pub(crate) fn nothing_yet(title: &'static str, about: &'static str, add: Option<Button>) -> AnyElement {
    Empty::new()
        .header(
            EmptyHeader::new()
                .title(EmptyTitle::new().child(div().child(title).test_text(title)))
                .description(EmptyDescription::new().child(about)),
        )
        .when_some(add, |empty, add| empty.content(EmptyContent::new().child(add)))
        .into_any_element()
}

/// A line of text in a cell, cut off at its end.
pub(crate) fn line(text: impl Into<SharedString>) -> gpui_kit::Div {
    let text = text.into();
    div().min_w_0().truncate().child(div().truncate().child(text.clone()).test_text(text))
}

/// How many records there are, beside the buttons above the table.
pub(crate) fn count(text: String, cx: &App) -> gpui_kit::Div {
    line(text).text_sm().text_color(cx.theme().muted_foreground)
}

/// A cell with a quieter line below the first.
pub(crate) fn two_lines(first: impl IntoElement, second: Option<impl Into<SharedString>>, cx: &App) -> AnyElement {
    v_flex()
        .w_full()
        .min_w_0()
        .child(first)
        .when_some(second, |cell, second| cell.child(line(second).text_xs().text_color(cx.theme().muted_foreground)))
        .into_any_element()
}

/// A cell that matters less than the name of the record.
pub(crate) fn quiet<T>(text: impl Fn(&T) -> String + 'static) -> impl Fn(&T, &mut Window, &mut App) -> AnyElement {
    move |record, _, cx| line(text(record)).text_color(cx.theme().muted_foreground).into_any_element()
}
