//! Style tokens as GPUI styles.

use crate::{
    ChartColor, ColorRole, Height, Items, Justify, Rounded, StyleTokens, Text, TextAlign, TextSize, Tone, Weight, Width,
};
use gpui_kit::component::{ActiveTheme as _, Icon};
use gpui_kit::{App, FontWeight, Hsla, SharedString, Styled, relative, rems};

pub(crate) fn shared(text: &Text) -> SharedString {
    text.to_shared().into()
}

/// The theme's colour for a role.
pub fn color(role: ColorRole, cx: &App) -> Hsla {
    let theme = cx.theme();
    match role {
        ColorRole::Background => theme.background,
        ColorRole::Foreground => theme.foreground,
        ColorRole::Muted => theme.muted,
        ColorRole::MutedForeground => theme.muted_foreground,
        ColorRole::GroupBox => theme.group_box,
        ColorRole::Accent => theme.accent,
        ColorRole::AccentForeground => theme.accent_foreground,
        ColorRole::Secondary => theme.secondary,
        ColorRole::Primary => theme.primary,
        ColorRole::PrimaryForeground => theme.primary_foreground,
        ColorRole::Danger => theme.danger,
        ColorRole::Warning => theme.warning,
        ColorRole::Success => theme.success,
        ColorRole::Info => theme.info,
        ColorRole::Border => theme.border,
    }
}

/// The colour of a chart's series: its own, or the next of the palette.
pub fn chart_color(chosen: Option<ChartColor>, index: usize, cx: &App) -> Hsla {
    let theme = cx.theme();
    match chosen.unwrap_or(ChartColor::ALL[index % ChartColor::ALL.len()]) {
        ChartColor::Chart1 => theme.chart_1,
        ChartColor::Chart2 => theme.chart_2,
        ChartColor::Chart3 => theme.chart_3,
        ChartColor::Chart4 => theme.chart_4,
        ChartColor::Chart5 => theme.chart_5,
    }
}

pub(crate) fn tone_color(tone: Tone, cx: &App) -> Hsla {
    let theme = cx.theme();
    match tone {
        Tone::Neutral => theme.muted_foreground,
        Tone::Info => theme.info,
        Tone::Success => theme.success,
        Tone::Warning => theme.warning,
        Tone::Danger => theme.danger,
    }
}

/// An icon of the kit by its file name.
pub(crate) fn icon(name: &str) -> Icon {
    let known = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    Icon::empty().path(format!("icons/{}.svg", if known { name } else { "square" }))
}

pub(crate) fn font_weight(weight: Weight) -> FontWeight {
    match weight {
        Weight::Normal => FontWeight::NORMAL,
        Weight::Medium => FontWeight::MEDIUM,
        Weight::Semibold => FontWeight::SEMIBOLD,
        Weight::Bold => FontWeight::BOLD,
    }
}

/// Gives an element the look of its tokens. Tokens that are not set change nothing.
pub fn apply<E: Styled>(mut element: E, style: &StyleTokens, cx: &App) -> E {
    if let Some(gap) = style.gap {
        element = element.gap(rems(gap.rems()));
    }
    if let Some(space) = style.p {
        element = element.p(rems(space.rems()));
    }
    if let Some(space) = style.px {
        element = element.px(rems(space.rems()));
    }
    if let Some(space) = style.py {
        element = element.py(rems(space.rems()));
    }
    element = match style.width {
        None => element,
        Some(Width::Auto) => element.w_auto(),
        Some(width) => match (width.rems(), width.fraction()) {
            (Some(size), _) => element.w(rems(size)).max_w_full(),
            (_, Some(share)) => element.w(relative(share)),
            _ => element,
        },
    };
    element = match style.height {
        None | Some(Height::Auto) => element,
        Some(Height::Full) => element.h_full(),
        Some(height) => element.h(rems(height.rems().unwrap_or(16.))),
    };
    if style.flex_1 {
        element = element.flex_1().min_w_0();
    }
    if style.wrap {
        element = element.flex_wrap();
    }
    element = match style.items {
        None => element,
        Some(Items::Start) => element.items_start(),
        Some(Items::Center) => element.items_center(),
        Some(Items::End) => element.items_end(),
        Some(Items::Stretch) => element.items_stretch(),
    };
    element = match style.justify {
        None => element,
        Some(Justify::Start) => element.justify_start(),
        Some(Justify::Center) => element.justify_center(),
        Some(Justify::End) => element.justify_end(),
        Some(Justify::Between) => element.justify_between(),
    };
    element = match style.text {
        None => element,
        Some(TextSize::Xs) => element.text_xs(),
        Some(TextSize::Sm) => element.text_sm(),
        Some(TextSize::Base) => element.text_base(),
        Some(TextSize::Lg) => element.text_lg(),
        Some(TextSize::Xl) => element.text_xl(),
        Some(TextSize::Xl2) => element.text_2xl(),
        Some(TextSize::Xl3) => element.text_3xl(),
    };
    if let Some(weight) = style.weight {
        element = element.font_weight(font_weight(weight));
    }
    element = match style.align {
        None => element,
        Some(TextAlign::Left) => element.text_left(),
        Some(TextAlign::Center) => element.text_center(),
        Some(TextAlign::Right) => element.text_right(),
    };
    if let Some(role) = style.color {
        element = element.text_color(color(role, cx));
    }
    if let Some(role) = style.background {
        element = element.bg(color(role, cx));
    }
    if style.border {
        element = element.border_1().border_color(cx.theme().border);
    }
    match style.rounded {
        None => element,
        Some(Rounded::None) => element.rounded_none(),
        Some(Rounded::Sm) => element.rounded_sm(),
        Some(Rounded::Md) => element.rounded_md(),
        Some(Rounded::Lg) => element.rounded_lg(),
        Some(Rounded::Xl) => element.rounded_xl(),
        Some(Rounded::Full) => element.rounded_full(),
    }
}
