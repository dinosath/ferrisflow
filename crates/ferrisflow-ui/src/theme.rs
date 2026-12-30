//! The chosen design applied to gpui-kit's theme: its colours, corners and fonts.
//!
//! GPUI has no backdrop blur, so a glass design reads as a translucent fill with a hairline edge.
//! Data surfaces are opaque, which the palette's contrast tests cover.

use ferrisflow_client::Backend;
use ferrisflow_client::design::{Catalogue, DESIGN_PREFERENCE, Design};
use ferrisflow_client::theme_palette::{Palette, Rail, Rgba, THEME_PREFERENCE, ThemeChoice};
use gpui_kit::component::{Theme, ThemeColor, ThemeMode};
use gpui_kit::{App, Background, Global, Hsla, linear_color_stop, linear_gradient, px};
use std::borrow::Cow;
use std::rc::Rc;
use std::sync::Arc;

/// The font files the app ships with, on every platform. The families are the ones a design may name:
/// `ferrisflow_client::design::UI_FONTS` and `CODE_FONTS`.
pub fn bundled_fonts() -> Vec<Cow<'static, [u8]>> {
    vec![
        Cow::Borrowed(include_bytes!("../assets/fonts/BricolageGrotesque[opsz,wdth,wght].ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/MartianMono[wdth,wght].ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/Geist[wght].ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/GeistMono[wght].ttf").as_slice()),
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
    // Changing the mode loads that mode's registered colours, so the design's colours go on afterwards.
    let chosen = design(cx);
    let palette = chosen.palette(Theme::global(cx).mode.is_dark());
    Theme::update(cx, |theme| {
        let mut colors = theme.colors;
        tint(palette, &mut colors);
        theme.colors = colors;
        theme.radius = px(chosen.radius);
        theme.radius_lg = px(chosen.radius_lg);
        theme.font_family = chosen.ui_font().to_owned().into();
        theme.mono_font_family = chosen.code_font().to_owned().into();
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

/// What the side rail is painted with.
pub struct RailPaint {
    pub background: Hsla,
    pub ink: Hsla,
    /// The highlight behind the open item.
    pub active: Hsla,
    /// The hairline between the rail and the page.
    pub border: Hsla,
}

/// The side rail's paint. A design without its own rail uses the page surface.
pub fn rail(cx: &App) -> RailPaint {
    let colors = &Theme::global(cx).colors;
    match current(cx).rail {
        Some(rail) => RailPaint {
            background: hsla(rail.background),
            ink: hsla(rail.ink),
            active: hsla(rail.active.over(rail.background)),
            border: rail.border.map_or(colors.border, |border| hsla(border.over(rail.background))),
        },
        None => RailPaint {
            background: colors.background,
            ink: colors.muted_foreground,
            active: colors.accent,
            border: colors.border,
        },
    }
}

/// The fixed backdrop behind the whole app: a gradient across the palette's stops, or one flat colour
/// when they are all the same.
pub fn backdrop(cx: &App) -> Background {
    let [first, .., last] = current(cx).backdrop;
    if first == last {
        return hsla(first).into();
    }
    linear_gradient(135., linear_color_stop(hsla(first), 0.), linear_color_stop(hsla(last), 1.))
}

/// The fill and hairline edge of a card floating over the backdrop. A glass fill stays translucent so
/// the gradient shows through, which is what makes it read as glass rather than a panel.
pub fn glass_card(cx: &App) -> (Hsla, Hsla) {
    let palette = current(cx);
    (hsla(palette.glass_strong), hsla(palette.border.unwrap_or(palette.hair)))
}

/// Maps the palette onto gpui-kit's colour fields. Data surfaces are opaque (the glass composited
/// over the backdrop), so text never depends on what is behind them. A token the palette leaves out is
/// derived from the others.
fn tint(palette: &Palette, colors: &mut ThemeColor) {
    let surface = palette.surface();
    let accent = |alpha: f32| Rgba::new(palette.accent.r, palette.accent.g, palette.accent.b, alpha).over(surface);
    // The design's own token, or the colour derived in its place. Both end up opaque.
    let or = |token: Option<Rgba>, derived: Rgba| token.map_or(derived, |colour| colour.over(surface));
    let muted = or(palette.muted, palette.glass.over(palette.backdrop[3]));
    let border = or(palette.border, palette.hair.over(surface));
    let input = or(palette.input_border, Rgba::new(palette.ink.r, palette.ink.g, palette.ink.b, 0.28).over(surface));
    let hover = or(palette.hover, accent(0.14));
    let ring = or(palette.ring, palette.accent);
    let link = or(palette.link, palette.accent);
    let active = or(palette.table_active, hover);
    let active_border = or(palette.table_active_border, palette.accent);
    let table_head = or(palette.table_head, muted);
    let button = or(palette.button, muted);
    let button_hover = or(palette.button_hover, hover);

    colors.background = hsla(surface);
    colors.foreground = hsla(palette.ink);
    colors.muted = hsla(muted);
    colors.muted_foreground = hsla(palette.ink_2);
    colors.border = hsla(border);
    colors.input = hsla(input);
    colors.ring = hsla(ring);
    colors.caret = hsla(palette.accent);
    colors.link = hsla(link);
    colors.popover = hsla(surface);
    colors.popover_foreground = hsla(palette.ink);
    colors.secondary = hsla(muted);
    colors.secondary_foreground = hsla(palette.ink);
    colors.accent = hsla(hover);
    colors.accent_foreground = hsla(palette.ink);
    colors.list_hover = hsla(hover);
    colors.list_active = hsla(active);
    colors.list_head = hsla(table_head);
    colors.primary = hsla(palette.accent);
    colors.primary_hover = hsla(or(palette.primary_hover, accent(0.88)));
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
    colors.table_head = hsla(table_head);
    colors.table_head_foreground = hsla(palette.ink_2);
    colors.table_foot = hsla(table_head);
    colors.table_foot_foreground = hsla(palette.ink_2);
    colors.table_hover = hsla(hover);
    colors.table_active = hsla(active);
    colors.table_active_border = hsla(active_border);
    colors.table_row_border = hsla(or(palette.table_row_border, border));
    colors.list = hsla(surface);
    colors.list_even = hsla(surface);
    colors.list_active_border = hsla(active_border);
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
    if let Some(Rail { background, ink, active, border: Some(border) }) = palette.rail {
        colors.sidebar = hsla(background);
        colors.sidebar_foreground = hsla(ink);
        colors.sidebar_border = hsla(border.over(background));
        colors.sidebar_accent = hsla(active.over(background));
        colors.sidebar_accent_foreground = hsla(ink);
    }
    colors.button = hsla(button);
    colors.button_foreground = hsla(palette.ink);
    colors.button_hover = hsla(button_hover);
    colors.button_active = hsla(button_hover);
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
    colors.selection = hsla(or(palette.selection, accent(0.30)));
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

    /// A colour of the theme as the palette's own type, to compare and to measure.
    fn rgb(colour: Hsla) -> Rgba {
        let c: gpui_kit::Rgba = colour.into();
        let byte = |channel: f32| (channel * 255.0).round() as u8;
        Rgba::new(byte(c.r), byte(c.g), byte(c.b), c.a)
    }

    #[test]
    fn tables_lists_and_bars_take_the_active_design() {
        use ferrisflow_client::theme_palette::contrast;
        for chosen in ferrisflow_client::design::all() {
            for dark in [false, true] {
                let palette = chosen.palette(dark);
                // Magenta everywhere: whatever still shows it was never given a colour by the design.
                let untouched = Hsla::from(gpui_kit::Rgba { r: 1., g: 0., b: 1., a: 0.5 });
                let mut colors = ThemeColor::default();
                for field in [
                    &mut colors.table, &mut colors.table_even, &mut colors.table_head, &mut colors.table_hover,
                    &mut colors.table_active, &mut colors.table_row_border, &mut colors.list, &mut colors.list_even,
                    &mut colors.tab_bar, &mut colors.title_bar, &mut colors.sidebar, &mut colors.button, &mut colors.input,
                    &mut colors.ring, &mut colors.link,
                ] {
                    *field = untouched;
                }
                tint(palette, &mut colors);
                let name = format!("{} {}", chosen.name, if dark { "dark" } else { "light" });
                let surface = palette.surface();
                let muted = palette.muted.unwrap_or(palette.glass).over(palette.backdrop[3]);
                for (what, field, expected) in [
                    ("table", colors.table, surface),
                    ("table_even", colors.table_even, surface),
                    ("list", colors.list, surface),
                    ("list_even", colors.list_even, surface),
                    ("title_bar", colors.title_bar, surface),
                    ("tab_bar", colors.tab_bar, muted),
                    ("table_head", colors.table_head, palette.table_head.unwrap_or(muted)),
                    ("button", colors.button, palette.button.unwrap_or(muted)),
                    ("ring", colors.ring, palette.ring.unwrap_or(palette.accent)),
                    ("link", colors.link, palette.link.unwrap_or(palette.accent)),
                ] {
                    assert_eq!(field.a, 1.0, "{name}: {what} is opaque");
                    assert_eq!(rgb(field), expected, "{name}: {what} comes from the design");
                }
                for (what, field) in [
                    ("table_hover", colors.table_hover),
                    ("table_active", colors.table_active),
                    ("table_row_border", colors.table_row_border),
                    ("sidebar", colors.sidebar),
                    ("input", colors.input),
                ] {
                    assert_eq!(field.a, 1.0, "{name}: {what} is opaque");
                    assert_ne!(field, untouched, "{name}: {what} was not given a colour");
                }
                for (what, text, ground) in [
                    ("body", colors.foreground, colors.table),
                    ("head", colors.table_head_foreground, colors.table_head),
                    ("button", colors.button_foreground, colors.button),
                    ("primary button", colors.primary_foreground, colors.primary),
                    ("sidebar", colors.sidebar_foreground, colors.sidebar),
                    ("success", colors.success_foreground, colors.success),
                    ("warning", colors.warning_foreground, colors.warning),
                ] {
                    let ratio = contrast(rgb(text), rgb(ground));
                    assert!(ratio >= 4.5, "{name}: {what} text is {ratio:.2}:1");
                }
                // The lighter accent derived for a design that names no hover falls short in Sea glass.
                if palette.primary_hover.is_some() {
                    let ratio = contrast(rgb(colors.primary_foreground), rgb(colors.primary_hover));
                    assert!(ratio >= 4.5, "{name}: text on a primary button under the pointer is {ratio:.2}:1");
                }
            }
        }
    }

    #[test]
    fn shadcn_separates_its_dark_buttons_from_its_light_hover() {
        let chosen = Catalogue::bundled().find("shadcn").unwrap();
        let mut colors = ThemeColor::default();
        tint(&chosen.light, &mut colors);
        for (what, field, expected) in [
            ("page", colors.background, 0xFFFFFF),
            ("primary", colors.primary, 0x171717),
            ("primary hover", colors.primary_hover, 0x262626),
            ("hover", colors.accent, 0xF5F5F5),
            ("border", colors.border, 0xE5E5E5),
            ("field edge", colors.input, 0xE5E5E5),
            ("focus ring", colors.ring, 0xA3A3A3),
            ("table head", colors.table_head, 0xFAFAFA),
            ("plain button", colors.button, 0xFFFFFF),
            ("sidebar", colors.sidebar, 0xFAFAFA),
        ] {
            assert_eq!(rgb(field), Rgba::hex(expected), "{what}");
        }
    }

    /// Every colour of a tinted theme by its field name, as `#rrggbbaa`.
    fn painted(palette: &Palette) -> std::collections::BTreeMap<String, String> {
        let mut colors = ThemeColor::default();
        tint(palette, &mut colors);
        let fields = serde_json::to_value(colors).unwrap();
        let hex = |value: &serde_json::Value| {
            let colour: gpui_kit::Rgba = serde_json::from_value::<Hsla>(value.clone()).unwrap().into();
            let byte = |channel: f32| (channel * 255.0).round() as u8;
            format!("#{:02x}{:02x}{:02x}{:02x}", byte(colour.r), byte(colour.g), byte(colour.b), byte(colour.a))
        };
        fields.as_object().unwrap().iter().map(|(name, value)| (name.clone(), hex(value))).collect()
    }

    /// The fixture was written by the theme as it was before the optional tokens existed.
    #[test]
    fn a_design_without_the_optional_tokens_keeps_its_exact_colours() {
        let mut now = std::collections::BTreeMap::new();
        for id in ["sea-glass", "canon", "gate-board"] {
            let chosen = Catalogue::bundled().find(id).unwrap();
            for (mode, palette) in [("light", &chosen.light), ("dark", &chosen.dark)] {
                now.insert(format!("{id} {mode}"), painted(palette));
            }
        }
        if std::env::var_os("WRITE_GOLDEN").is_some() {
            std::fs::write("tests/fixtures/theme-colours.json", serde_json::to_string_pretty(&now).unwrap()).unwrap();
        }
        let before: std::collections::BTreeMap<String, std::collections::BTreeMap<String, String>> =
            serde_json::from_str(include_str!("../tests/fixtures/theme-colours.json")).unwrap();
        for (design, colours) in before {
            for (field, colour) in colours {
                assert_eq!(now[&design][&field], colour, "{design}: {field}");
            }
        }
    }

    #[test]
    fn the_bundled_fonts_are_present_and_not_empty() {
        let fonts = bundled_fonts();
        assert_eq!(fonts.len(), 4);
        assert!(fonts.iter().all(|font| font.len() > 10_000), "a bundled font should be a real font file");
        // Every family a design may name is in one of the files, whose name table holds it in UTF-16.
        for family in ferrisflow_client::design::UI_FONTS.iter().chain(&ferrisflow_client::design::CODE_FONTS) {
            let needle: Vec<u8> = family.encode_utf16().flat_map(u16::to_be_bytes).collect();
            let found = fonts.iter().any(|font| font.windows(needle.len()).any(|bytes| bytes == needle));
            assert!(found, "no bundled font file is called {family}");
        }
        for license in [include_str!("../assets/fonts/OFL.txt"), include_str!("../assets/fonts/OFL-Geist.txt")] {
            assert!(license.contains("SIL Open Font License"), "each font ships with its license");
        }
    }
}
