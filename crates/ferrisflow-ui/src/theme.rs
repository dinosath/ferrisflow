//! The sea-glass theme: the shared tokens from `ferrisflow_client::theme_palette`, applied to
//! gpui-kit's theme, plus the fonts the plan names.
//!
//! GPUI has no backdrop blur, so glass is a translucent fill with a hairline edge and a soft
//! shadow. Data surfaces use the more opaque glass, which the palette's contrast tests cover.

use ferrisflow_client::Backend;
use ferrisflow_client::design::{Catalogue, DESIGN_PREFERENCE, Design};
use ferrisflow_client::theme_palette::{Palette, Rgba, THEME_PREFERENCE, ThemeChoice};
use gpui_kit::component::{Theme, ThemeColor, ThemeMode};
use gpui_kit::{App, Background, Global, Hsla, linear_color_stop, linear_gradient, px};
use std::borrow::Cow;
use std::rc::Rc;
use std::sync::Arc;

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

/// The design in use. Every colour, corner and rail comes from it, so changing it restyles the whole app.
struct ActiveDesign(Arc<Design>);

impl Global for ActiveDesign {}

/// The designs on offer: the bundled ones and those of the enabled plugins.
struct Designs(Catalogue);

impl Global for Designs {}

/// Light, dark or system, as last applied.
pub struct Chosen(pub ThemeChoice);

impl Global for Chosen {}

/// The design in use.
pub fn design(cx: &App) -> Arc<Design> {
    match cx.try_global::<ActiveDesign>() {
        Some(active) => active.0.clone(),
        None => Catalogue::bundled().resolve(None),
    }
}

/// The designs on offer, and what was wrong with the ones left out.
pub fn catalogue(cx: &App) -> Catalogue {
    cx.try_global::<Designs>().map(|designs| designs.0.clone()).unwrap_or_default()
}

/// Switches the design. Call [`apply`] after it to put its colours on the theme.
pub fn set_design(chosen: Arc<Design>, cx: &mut App) {
    cx.set_global(ActiveDesign(chosen));
}

/// The light, dark or system choice in force.
pub fn choice(cx: &App) -> ThemeChoice {
    cx.try_global::<Chosen>().map_or(ThemeChoice::System, |chosen| chosen.0)
}

/// Takes a new catalogue and the stored design id: the stored design is used if the catalogue still has
/// it, otherwise the default is, and either way the colours are applied. The stored id is left as it is,
/// so a design that comes back with its plugin is picked up again.
pub fn install_catalogue(catalogue: Catalogue, stored: Option<&str>, cx: &mut App) {
    let chosen = catalogue.resolve(stored);
    cx.set_global(Designs(catalogue));
    set_design(chosen, cx);
    apply(choice(cx), cx);
}

/// Reads the plugins and the stored design, then installs them. Call after anything that can change
/// which plugins are enabled.
pub fn reload_catalogue(backend: Rc<dyn Backend>, cx: &mut App) {
    cx.spawn(async move |cx| {
        let (catalogue, stored) = load_catalogue(backend).await;
        cx.update(|cx| install_catalogue(catalogue, stored.as_deref(), cx));
    })
    .detach();
}

/// The catalogue of the enabled plugins' designs and the stored design id. An unreachable backend
/// gives the bundled designs.
pub async fn load_catalogue(backend: Rc<dyn Backend>) -> (Catalogue, Option<String>) {
    let plugins = backend.plugins().await.unwrap_or_default();
    let stored = backend.preference(DESIGN_PREFERENCE).await.ok().flatten();
    (Catalogue::with_plugins(&plugins), stored)
}

/// Applies a choice of light, dark or system to the app. Call again whenever the choice or the design changes.
pub fn apply(choice: ThemeChoice, cx: &mut App) {
    cx.set_global(Chosen(choice));
    match choice {
        ThemeChoice::System => Theme::sync_system_appearance(None, cx),
        ThemeChoice::Light => Theme::change(ThemeMode::Light, None, cx),
        ThemeChoice::Dark => Theme::change(ThemeMode::Dark, None, cx),
    }
    // Changing the mode loads that mode's registered colours, so the sea-glass colours go on afterwards.
    let chosen = design(cx);
    let palette = chosen.palette(Theme::global(cx).mode.is_dark());
    Theme::update(cx, |theme| {
        let mut colors = theme.colors;
        tint(palette, &mut colors);
        theme.colors = colors;
        theme.radius = px(chosen.radius);
        theme.radius_lg = px(chosen.radius_lg);
        theme.font_family = UI_FONT.into();
        theme.mono_font_family = CODE_FONT.into();
    });
}

/// Reads the stored choice and applies it. An unreachable backend keeps the system choice.
pub async fn load(backend: Rc<dyn Backend>) -> ThemeChoice {
    let stored = backend.preference(THEME_PREFERENCE).await.ok().flatten();
    ThemeChoice::from_preference(stored.as_deref())
}

/// The palette for the design and mode the app is in.
pub fn current(cx: &App) -> Palette {
    design(cx).palette(Theme::global(cx).mode.is_dark()).clone()
}

/// What the side rail is painted with: its background, its text, and the highlight behind the open item.
/// A design without its own rail uses the page surface.
pub fn rail(cx: &App) -> (Hsla, Hsla, Hsla) {
    match current(cx).rail {
        Some(rail) => (hsla(rail.background), hsla(rail.ink), hsla(rail.active.over(rail.background))),
        None => {
            let theme = Theme::global(cx);
            (theme.colors.background, theme.colors.muted_foreground, theme.colors.accent)
        }
    }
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

    // Everything gpui-kit paints from its own fields, so no part of the app keeps the stock colours.
    let on = |ground: Rgba| hsla(readable_on(palette, ground));
    colors.table = hsla(surface);
    colors.table_even = hsla(surface);
    colors.table_head = hsla(muted);
    colors.table_head_foreground = hsla(palette.ink_2);
    colors.table_foot = hsla(muted);
    colors.table_foot_foreground = hsla(palette.ink_2);
    colors.table_hover = hsla(hover);
    colors.table_active = hsla(hover);
    colors.table_active_border = hsla(palette.accent);
    colors.table_row_border = hsla(border);
    colors.list = hsla(surface);
    colors.list_even = hsla(surface);
    colors.list_active_border = hsla(palette.accent);
    colors.group_box = hsla(muted);
    colors.group_box_foreground = hsla(palette.ink);
    colors.accordion = hsla(surface);
    colors.description_list_label = hsla(muted);
    colors.description_list_label_foreground = hsla(palette.ink_2);
    colors.tab_bar = hsla(muted);
    colors.tab_bar_segmented = hsla(muted);
    colors.tab = hsla(muted);
    colors.tab_active = hsla(surface);
    colors.tab_active_foreground = hsla(palette.ink);
    colors.tab_foreground = hsla(palette.ink_2);
    colors.title_bar = hsla(surface);
    colors.title_bar_border = hsla(border);
    colors.status_bar = hsla(surface);
    colors.status_bar_border = hsla(border);
    colors.sidebar = hsla(surface);
    colors.sidebar_foreground = hsla(palette.ink);
    colors.sidebar_border = hsla(border);
    colors.sidebar_accent = hsla(hover);
    colors.sidebar_accent_foreground = hsla(palette.ink);
    colors.sidebar_primary = hsla(palette.accent);
    colors.sidebar_primary_foreground = hsla(palette.accent_ink);
    colors.button = hsla(muted);
    colors.button_foreground = hsla(palette.ink);
    colors.button_hover = hsla(hover);
    colors.button_active = hsla(hover);
    colors.button_secondary = hsla(muted);
    colors.button_secondary_hover = hsla(hover);
    colors.button_secondary_active = hsla(hover);
    colors.button_secondary_foreground = hsla(palette.ink);
    colors.button_primary = colors.primary;
    colors.button_primary_hover = colors.primary_hover;
    colors.button_primary_active = colors.primary_active;
    colors.button_primary_foreground = colors.primary_foreground;
    colors.button_danger = colors.danger;
    colors.button_danger_hover = colors.danger;
    colors.button_danger_active = colors.danger;
    colors.button_danger_foreground = colors.danger_foreground;
    colors.success = hsla(palette.ok);
    colors.success_hover = hsla(palette.ok);
    colors.success_active = hsla(palette.ok);
    colors.success_foreground = on(palette.ok);
    colors.warning = hsla(palette.warn);
    colors.warning_hover = hsla(palette.warn);
    colors.warning_active = hsla(palette.warn);
    colors.warning_foreground = on(palette.warn);
    colors.info_hover = hsla(palette.accent);
    colors.info_active = hsla(palette.accent);
    colors.progress_bar = hsla(palette.accent);
    colors.slider_bar = hsla(palette.accent);
    colors.slider_thumb = hsla(palette.accent);
    colors.skeleton = hsla(muted);
    colors.switch = hsla(input);
    colors.switch_thumb = hsla(surface);
    colors.chart_grid = hsla(border);
    colors.selection = hsla(Rgba::new(palette.accent.r, palette.accent.g, palette.accent.b, 0.30).over(surface));
    colors.drop_target = hsla(hover);
}

/// The ink or the accent text colour, whichever reads better on `ground`.
fn readable_on(palette: &Palette, ground: Rgba) -> Rgba {
    use ferrisflow_client::theme_palette::contrast;
    let candidates = [palette.ink, palette.accent_ink];
    let on = |c: Rgba| contrast(c, ground);
    if on(candidates[0]) >= on(candidates[1]) { candidates[0] } else { candidates[1] }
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
        let chosen = Catalogue::bundled().find("sea-glass").unwrap();
        assert_eq!(chosen.palette(false), &chosen.light);
        assert_eq!(chosen.palette(true), &chosen.dark);
    }

    #[test]
    fn the_surface_is_opaque_in_every_design_so_text_on_it_is_readable() {
        for chosen in ferrisflow_client::design::all() {
            for dark in [false, true] {
                let mut colors = ThemeColor::default();
                tint(chosen.palette(dark), &mut colors);
                assert_eq!(colors.background.a, 1.0, "{} background", chosen.name);
                assert_eq!(colors.popover.a, 1.0, "{} popover", chosen.name);
            }
        }
    }

    #[test]
    fn tables_lists_and_bars_take_the_design_not_the_stock_colours() {
        use ferrisflow_client::theme_palette::contrast;
        let stock = ThemeColor::default();
        for chosen in ferrisflow_client::design::all() {
            for dark in [false, true] {
                let mut colors = ThemeColor::default();
                tint(chosen.palette(dark), &mut colors);
                let name = format!("{} {}", chosen.name, if dark { "dark" } else { "light" });
                assert_eq!(colors.table, colors.background, "{name}: the table body is the surface");
                assert_eq!(colors.list_even, colors.background, "{name}: even list rows are the surface");
                assert_eq!(colors.table_head, colors.muted, "{name}: the table head");
                for (what, field, default) in [
                    ("table", colors.table, stock.table),
                    ("table_even", colors.table_even, stock.table_even),
                    ("tab_bar", colors.tab_bar, stock.tab_bar),
                    ("title_bar", colors.title_bar, stock.title_bar),
                    ("sidebar", colors.sidebar, stock.sidebar),
                ] {
                    assert_eq!(field.a, 1.0, "{name}: {what} is opaque");
                    assert_ne!(field, default, "{name}: {what} still has the stock colour");
                }
                // Text on the table is readable: the body text on the body, the head text on the head.
                let rgb = |c: Hsla| {
                    let c: gpui_kit::Rgba = c.into();
                    Rgba::new((c.r * 255.0).round() as u8, (c.g * 255.0).round() as u8, (c.b * 255.0).round() as u8, 1.0)
                };
                for (what, text, ground) in [
                    ("body", colors.foreground, colors.table),
                    ("head", colors.table_head_foreground, colors.table_head),
                    ("success", colors.success_foreground, colors.success),
                    ("warning", colors.warning_foreground, colors.warning),
                ] {
                    let ratio = contrast(rgb(text), rgb(ground));
                    assert!(ratio >= 4.5, "{name}: {what} text is {ratio:.2}:1");
                }
            }
        }
    }

    #[test]
    fn the_bundled_fonts_are_present_and_not_empty() {
        let fonts = bundled_fonts();
        assert_eq!(fonts.len(), 2);
        assert!(fonts.iter().all(|font| font.len() > 10_000), "a bundled font should be a real font file");
    }
}
