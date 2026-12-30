//! The status bead: one shape per state, always paired with a text tag, so colour is never the
//! only cue. A filled bead is done, a filled bead with × is failed, a ring is running, a dashed
//! ring is queued or skipped, and a struck bead is switched off.

use ferrisflow_client::runs::{Bead, bead, state_word};
use gpui_kit::base::TestTextExt as _;
use gpui_kit::{
    App, IntoElement, ParentElement as _, Styled as _, div,
    component::{ActiveTheme as _, h_flex},
};

pub fn status_bead(status: &str, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    let kind = bead(status);
    let shape = div().size_3().flex_shrink_0().rounded_full().flex().items_center().justify_center();
    let shape = match kind {
        Bead::Done => shape.bg(theme.success),
        Bead::Failed => shape.bg(theme.danger).text_color(theme.background).text_xs().child("×"),
        Bead::Running => shape.border_2().border_color(theme.primary),
        Bead::Queued | Bead::Skipped => shape.border_1().border_dashed().border_color(theme.muted_foreground),
        Bead::Disabled => shape.bg(theme.muted),
    };
    let tag_colour = if kind == Bead::Failed { theme.danger } else { theme.muted_foreground };
    let tag = div().text_sm().text_color(tag_colour).child(state_word(status)).test_text(state_word(status));
    let tag = if kind == Bead::Disabled { tag.line_through() } else { tag };
    h_flex()
        .flex_none()
        .gap_1p5()
        .items_center()
        .px_2()
        .border_1()
        .border_color(theme.border)
        .rounded_full()
        .child(shape)
        .child(tag)
}
