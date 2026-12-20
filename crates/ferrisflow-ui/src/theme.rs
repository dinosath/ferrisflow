//! The sea-glass theme: the shared tokens from `ferrisflow_client::theme_palette`, applied to
//! gpui-kit's theme, plus the fonts the plan names.
//!
//! GPUI has no backdrop blur, so glass is a translucent fill with a hairline edge and a soft
//! shadow. Data surfaces use the more opaque glass, which the palette's contrast tests cover.

use ferrisflow_client::Backend;
use ferrisflow_client::theme_palette::{DEEP_WATER, Palette, Rgba, SEA_GLASS, THEME_PREFERENCE, ThemeChoice};
use gpui_kit::component::{Theme, ThemeColor, ThemeMode};
use gpui_kit::{App, Background, Hsla, linear_color_stop, linear_gradient};
use std::borrow::Cow;
use std::rc::Rc;

/// The UI face. Bundled in the binary, so it does not depend on the operating system.
pub const UI_FONT: &str = "Bricolage Grotesque";
/// The code face, for OWS, definitions and log lines.
pub const CODE_FONT: &str = "Martian Mono";

/// The font files the app ships with, for both the desktop and the web builds.
pub fn bundled_fonts() -> Vec<Cow<'static, [u8]>> {
    vec![
        Cow::Borrowed(include_bytes!("../assets/fonts/BricolageGrotesque[opsz,wdth,wght].ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/MartianMono[wdth,wght].ttf").as_slice()),
    ]
}

/// Applies a choice of light, dark or system to the app. Call again whenever the choice changes.
pub fn apply(choice: ThemeChoice, cx: &mut App) {
    match choice {
        ThemeChoice::System => Theme::sync_system_appearance(None, cx),
        ThemeChoice::Light => Theme::change(ThemeMode::Light, None, cx),
        ThemeChoice::Dark => Theme::change(ThemeMode::Dark, None, cx),
    }
    // Changing the mode loads that mode's registered colours, so the sea-glass colours go on afterwards.
    let palette = palette_for(Theme::global(cx).mode.is_dark());
    Theme::update(cx, |theme| {
        let mut colors = theme.colors;
        tint(palette, &mut colors);
        theme.colors = colors;
        theme.font_family = UI_FONT.into();
        theme.mono_font_family = CODE_FONT.into();
    });
}

/// Reads the stored choice and applies it. An unreachable backend keeps the system choice.
pub async fn load(backend: Rc<dyn Backend>) -> ThemeChoice {
    let stored = backend.preference(THEME_PREFERENCE).await.ok().flatten();
    ThemeChoice::from_preference(stored.as_deref())
}

/// The palette for the mode the app is in.
pub fn current(cx: &App) -> &'static Palette {
    palette_for(Theme::global(cx).mode.is_dark())
}

/// The fixed backdrop behind the whole app: a gradient across the palette's stops.
pub fn backdrop(cx: &App) -> Background {
    let palette = current(cx);
    linear_gradient(
        135.,
        linear_color_stop(hsla(palette.backdrop[0]), 0.),
        linear_color_stop(hsla(palette.backdrop[3]), 1.),
    )
}

/// The fill and hairline edge of a glass card floating over the backdrop. The fill stays translucent
/// so the gradient shows through, which is what makes it read as glass rather than a panel.
pub fn glass_card(cx: &App) -> (Hsla, Hsla) {
    let palette = current(cx);
    (hsla(palette.glass_strong), hsla(palette.hair))
}

fn palette_for(dark: bool) -> &'static Palette {
    if dark { &DEEP_WATER } else { &SEA_GLASS }
}

/// Maps the palette onto gpui-kit's colour fields. Data surfaces are opaque (the glass composited
/// over the backdrop), so text never depends on what is behind them.
fn tint(palette: &Palette, colors: &mut ThemeColor) {
    let base = palette.backdrop[3];
    let surface = palette.glass_strong.over(base);
    let muted = palette.glass.over(base);
    let border = palette.hair.over(surface);
    let input = Rgba::new(palette.ink.r, palette.ink.g, palette.ink.b, 0.28).over(surface);
    let hover = Rgba::new(palette.accent.r, palette.accent.g, palette.accent.b, 0.14).over(surface);

    colors.background = hsla(surface);
    colors.foreground = hsla(palette.ink);
    colors.muted = hsla(muted);
    colors.muted_foreground = hsla(palette.ink_2);
    colors.border = hsla(border);
    colors.input = hsla(input);
    colors.ring = hsla(palette.accent);
    colors.caret = hsla(palette.accent);
    colors.link = hsla(palette.accent);
    colors.popover = hsla(surface);
    colors.popover_foreground = hsla(palette.ink);
    colors.secondary = hsla(muted);
    colors.secondary_foreground = hsla(palette.ink);
    colors.accent = hsla(hover);
    colors.accent_foreground = hsla(palette.ink);
    colors.list_hover = hsla(hover);
    colors.list_active = hsla(hover);
    colors.list_head = hsla(muted);
    colors.primary = hsla(palette.accent);
    colors.primary_hover = hsla(Rgba::new(palette.accent.r, palette.accent.g, palette.accent.b, 0.88).over(surface));
    colors.primary_active = hsla(palette.accent);
    colors.primary_foreground = hsla(palette.accent_ink);
    colors.danger = hsla(palette.fail);
    colors.danger_hover = hsla(palette.fail);
    colors.danger_active = hsla(palette.fail);
    colors.danger_foreground = hsla(palette.accent_ink);
    colors.info = hsla(palette.accent);
    colors.info_foreground = hsla(palette.accent_ink);
}

fn hsla(colour: Rgba) -> Hsla {
    gpui_kit::Rgba { r: colour.r as f32 / 255.0, g: colour.g as f32 / 255.0, b: colour.b as f32 / 255.0, a: colour.a }
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_light_and_dark_palettes_are_chosen_by_mode() {
        assert_eq!(palette_for(false), &SEA_GLASS);
        assert_eq!(palette_for(true), &DEEP_WATER);
    }

    #[test]
    fn the_surface_is_opaque_so_text_on_it_is_readable() {
        let mut colors = ThemeColor::default();
        tint(&SEA_GLASS, &mut colors);
        assert_eq!(colors.background.a, 1.0);
        assert_eq!(colors.popover.a, 1.0);
    }

    #[test]
    fn the_bundled_fonts_are_present_and_not_empty() {
        let fonts = bundled_fonts();
        assert_eq!(fonts.len(), 2);
        assert!(fonts.iter().all(|font| font.len() > 10_000), "a bundled font should be a real font file");
    }
}
