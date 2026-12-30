//! The designs the app ships with, and the ones plugins add. Each is a theme file: the bundled ones
//! live under `themes/` and are compiled in, and a plugin lists its own under `themes` in its manifest.
//! The views are the same for all of them and read their colours, corners and rail from the chosen design.
//!
//! A design is data only. Every design, bundled or from a plugin, passes [`Design::check`] before it is
//! offered, so a plugin cannot make the app unreadable.

use crate::theme_palette::{Palette, Rgba, contrast};
use crate::types::Plugin;
use std::sync::{Arc, OnceLock};

/// The preference key the chosen design is stored under.
pub const DESIGN_PREFERENCE: &str = "ui.design";
/// The design used until one is chosen, and when the chosen one is gone.
pub const DEFAULT_DESIGN: &str = "shadcn";

/// Every bundled theme file, in the order the picker lists them.
const FILES: [&str; 4] = [
    include_str!("../themes/shadcn.yaml"),
    include_str!("../themes/sea-glass.yaml"),
    include_str!("../themes/canon.yaml"),
    include_str!("../themes/gate-board.yaml"),
];

/// Body text needs 4.5:1 (WCAG AA).
const AA: f32 = 4.5;
/// The widest corner radius a design may ask for.
const MAX_RADIUS: f32 = 24.0;

/// The faces the app bundles for its interface. A design may name one of these; the first is the default.
pub const UI_FONTS: [&str; 2] = ["Bricolage Grotesque", "Geist"];
/// The faces the app bundles for code. A design may name one of these; the first is the default.
pub const CODE_FONTS: [&str; 2] = ["Martian Mono", "Geist Mono"];

fn default_radius() -> f32 {
    6.0
}

fn default_radius_lg() -> f32 {
    8.0
}

/// One design: a light and a dark palette, and how round its corners are.
#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
pub struct Design {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default = "default_radius")]
    pub radius: f32,
    #[serde(default = "default_radius_lg")]
    pub radius_lg: f32,
    /// The interface face, one of [`UI_FONTS`].
    #[serde(default)]
    pub font: Option<String>,
    /// The face for code, one of [`CODE_FONTS`].
    #[serde(default)]
    pub mono_font: Option<String>,
    pub light: Palette,
    pub dark: Palette,
    /// The plugin that brought this design. `None` for the bundled ones.
    #[serde(skip)]
    pub plugin: Option<String>,
}

impl Design {
    /// The palette for the light or the dark mode.
    pub fn palette(&self, dark: bool) -> &Palette {
        if dark { &self.dark } else { &self.light }
    }

    /// The interface face.
    pub fn ui_font(&self) -> &str {
        self.font.as_deref().unwrap_or(UI_FONTS[0])
    }

    /// The face for code, definitions and log lines.
    pub fn code_font(&self) -> &str {
        self.mono_font.as_deref().unwrap_or(CODE_FONTS[0])
    }

    /// Whether the design may be offered: a plain id, a name, sane corners, bundled fonts, and readable
    /// text in both modes.
    pub fn check(&self) -> Result<(), String> {
        let plain = |id: &str| !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/'));
        if !plain(&self.id) {
            return Err(format!("the id “{}” may only use letters, numbers, dots, dashes and slashes", self.id));
        }
        if self.name.trim().is_empty() {
            return Err("it has no name".to_owned());
        }
        for (what, radius) in [("radius", self.radius), ("radius_lg", self.radius_lg)] {
            if !(0.0..=MAX_RADIUS).contains(&radius) {
                return Err(format!("{what} {radius} is outside 0 to {MAX_RADIUS}"));
            }
        }
        for (what, font, bundled) in [("font", &self.font, UI_FONTS), ("mono_font", &self.mono_font, CODE_FONTS)] {
            if let Some(font) = font.as_deref().filter(|font| !bundled.contains(font)) {
                return Err(format!("{what} “{font}” is not bundled with the app; use {}", bundled.join(" or ")));
            }
        }
        for (mode, palette) in [("light", &self.light), ("dark", &self.dark)] {
            check_palette(palette).map_err(|reason| format!("its {mode} palette: {reason}"))?;
        }
        Ok(())
    }
}

fn check_palette(palette: &Palette) -> Result<(), String> {
    for surface in palette.text_surfaces() {
        for (token, colour) in [
            ("ink", palette.ink),
            ("ink_2", palette.ink_2),
            ("ok", palette.ok),
            ("fail", palette.fail),
            ("warn", palette.warn),
        ] {
            let ratio = contrast(colour, surface);
            if ratio < AA {
                return Err(format!("{token} is {ratio:.2}:1 on the surface, and text needs {AA}:1"));
            }
        }
    }
    let ratio = contrast(palette.accent_ink, palette.accent);
    if ratio < AA {
        return Err(format!("accent_ink is {ratio:.2}:1 on the accent, and text needs {AA}:1"));
    }
    // The optional tokens are only checked when a design sets them, so designs without them are
    // held to the same rules as before.
    for (token, ground) in palette.named_text_grounds() {
        for (ink, colour) in [("ink", palette.ink), ("ink_2", palette.ink_2)] {
            // A button's own text is always the first ink.
            if ink == "ink_2" && token.starts_with("button") {
                continue;
            }
            let ratio = contrast(colour, ground);
            if ratio < AA {
                return Err(format!("{ink} is {ratio:.2}:1 on {token}, and text needs {AA}:1"));
            }
        }
    }
    let surface = palette.surface();
    if let Some(hover) = palette.primary_hover {
        let ratio = contrast(palette.accent_ink, hover.over(surface));
        if ratio < AA {
            return Err(format!("accent_ink is {ratio:.2}:1 on primary_hover, and text needs {AA}:1"));
        }
    }
    if let Some(link) = palette.link {
        let ratio = contrast(link.over(surface), surface);
        if ratio < AA {
            return Err(format!("link is {ratio:.2}:1 on the surface, and text needs {AA}:1"));
        }
    }
    if let Some(rail) = palette.rail {
        if rail.background.a < 1.0 {
            return Err("the rail background must be opaque".to_owned());
        }
        let lit = Rgba { a: 1.0, ..rail.active.over(rail.background) };
        for (what, ground) in [("the rail", rail.background), ("the open item on the rail", lit)] {
            let ratio = contrast(rail.ink, ground);
            if ratio < AA {
                return Err(format!("text on {what} is {ratio:.2}:1, and it needs {AA}:1"));
            }
        }
    }
    Ok(())
}

/// Parses theme files. A file that does not parse is a bug in the file, so the error names it.
pub fn parse_all(files: &[&str]) -> Result<Vec<Design>, String> {
    files
        .iter()
        .enumerate()
        .map(|(index, text)| serde_yaml::from_str::<Design>(text).map_err(|error| format!("theme file {index}: {error}")))
        .collect()
}

/// The bundled designs, in the order the picker lists them.
pub fn all() -> &'static [Arc<Design>] {
    static DESIGNS: OnceLock<Vec<Arc<Design>>> = OnceLock::new();
    DESIGNS.get_or_init(|| {
        let designs = parse_all(&FILES).expect("the bundled theme files are valid");
        designs.into_iter().map(Arc::new).collect()
    })
}

/// The bundled designs and the ones installed plugins add, and what was wrong with those that were left out.
#[derive(Clone, Debug)]
pub struct Catalogue {
    pub designs: Vec<Arc<Design>>,
    /// One sentence per design that was skipped, naming its plugin and why.
    pub problems: Vec<String>,
}

impl Default for Catalogue {
    fn default() -> Self {
        Self::bundled()
    }
}

impl Catalogue {
    /// Only the bundled designs.
    pub fn bundled() -> Self {
        Self { designs: all().to_vec(), problems: Vec::new() }
    }

    /// The bundled designs plus the `themes` of every enabled plugin. A plugin's design id is
    /// `plugin-id/design-id`, so it can never replace a bundled design or another plugin's.
    pub fn with_plugins(plugins: &[Plugin]) -> Self {
        let mut catalogue = Self::bundled();
        for plugin in plugins.iter().filter(|plugin| plugin.enabled) {
            let themes = plugin.manifest.get("themes").and_then(|themes| themes.as_array());
            for theme in themes.into_iter().flatten() {
                match plugin_design(plugin, theme) {
                    Ok(design) if catalogue.designs.iter().any(|known| known.id == design.id) => catalogue
                        .problems
                        .push(format!("{}: the design “{}” is listed twice", plugin.name, design.name)),
                    Ok(design) => catalogue.designs.push(Arc::new(design)),
                    Err(reason) => catalogue.problems.push(format!("{}: {reason}", plugin.name)),
                }
            }
        }
        catalogue
    }

    /// The design with this id.
    pub fn find(&self, id: &str) -> Option<Arc<Design>> {
        self.designs.iter().find(|design| design.id == id).cloned()
    }

    /// The design stored as a preference. Nothing stored, or an id that is gone (a plugin that was
    /// removed or disabled), gives the default. The stored value is left alone, so turning the plugin
    /// back on brings the design back.
    pub fn resolve(&self, stored: Option<&str>) -> Arc<Design> {
        stored
            .and_then(|id| self.find(id))
            .or_else(|| self.find(DEFAULT_DESIGN))
            .expect("the default design is bundled")
    }
}

fn plugin_design(plugin: &Plugin, theme: &serde_json::Value) -> Result<Design, String> {
    let mut design: Design =
        serde_json::from_value(theme.clone()).map_err(|error| format!("a design could not be read: {error}"))?;
    let label = design.name.clone();
    if design.id.contains('/') {
        return Err(format!("the design “{label}” has a “/” in its id"));
    }
    design.id = format!("{}/{}", plugin.uid, design.id);
    design.plugin = Some(plugin.name.clone());
    design.check().map_err(|reason| format!("the design “{label}” was left out because {reason}"))?;
    Ok(design)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme_palette::{Rgba, contrast};

    /// Body text needs 4.5:1 (WCAG AA).
    const AA: f32 = 4.5;

    fn palettes() -> Vec<(String, &'static Palette)> {
        all()
            .iter()
            .flat_map(|d| [(format!("{} light", d.name), &d.light), (format!("{} dark", d.name), &d.dark)])
            .collect()
    }

    #[test]
    fn every_theme_file_parses_and_ids_are_unique() {
        let designs = all();
        assert_eq!(designs.len(), FILES.len());
        let mut ids: Vec<_> = designs.iter().map(|d| d.id.as_str()).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), designs.len(), "two designs share an id");
        assert!(Catalogue::bundled().find(DEFAULT_DESIGN).is_some());
    }

    #[test]
    fn a_broken_theme_file_names_itself() {
        let error = parse_all(&["id: x\nname: X\n"]).unwrap_err();
        assert!(error.starts_with("theme file 0:"), "{error}");
    }

    #[test]
    fn colours_read_as_hex_or_rgba_and_reject_the_rest() {
        assert_eq!(Rgba::parse("#0E7C7B"), Ok(Rgba::hex(0x0E7C7B)));
        assert_eq!(Rgba::parse("rgba(232, 248, 244, 0.58)"), Ok(Rgba::new(232, 248, 244, 0.58)));
        assert!(Rgba::parse("teal").is_err());
        assert!(Rgba::parse("#FFF").is_err());
        assert!(Rgba::parse("rgba(1, 2, 3, 1.5)").is_err());
        assert!(Rgba::parse("rgba(300, 2, 3, 1)").is_err());
    }

    #[test]
    fn primary_and_secondary_text_pass_aa_in_every_design() {
        for (name, palette) in palettes() {
            for surface in palette.text_surfaces() {
                for (token, ink) in [("ink", palette.ink), ("ink-2", palette.ink_2)] {
                    let ratio = contrast(ink, surface);
                    assert!(ratio >= AA, "{name}: {token} on the surface is {ratio:.2}:1");
                }
            }
        }
    }

    #[test]
    fn status_text_passes_aa_in_every_design() {
        for (name, palette) in palettes() {
            for surface in palette.text_surfaces() {
                for (token, colour) in [("ok", palette.ok), ("fail", palette.fail), ("warn", palette.warn)] {
                    let ratio = contrast(colour, surface);
                    assert!(ratio >= AA, "{name}: {token} on the surface is {ratio:.2}:1");
                }
            }
        }
    }

    #[test]
    fn the_accent_carries_its_own_text_in_every_design() {
        for (name, palette) in palettes() {
            let ratio = contrast(palette.accent_ink, palette.accent);
            assert!(ratio >= AA, "{name}: accent text is {ratio:.2}:1");
        }
    }

    #[test]
    fn the_accent_stands_out_from_the_surface() {
        // The accent is also the link and focus colour. Sea glass reaches 4.34:1 there, so the bar is
        // the 3:1 WCAG asks of interface marks, not the 4.5:1 of body text.
        for (name, palette) in palettes() {
            for surface in palette.text_surfaces() {
                let ratio = contrast(palette.accent, surface);
                assert!(ratio >= 3.0, "{name}: the accent on the surface is {ratio:.2}:1");
            }
        }
    }

    #[test]
    fn ink_three_is_kept_out_of_body_text() {
        // It is for icons and dividers, because it falls short of AA.
        for (name, palette) in palettes() {
            let worst = palette
                .text_surfaces()
                .into_iter()
                .map(|surface| contrast(palette.ink_3, surface))
                .fold(f32::MAX, f32::min);
            assert!(worst < AA, "{name}: ink-3 is only for non-text marks, but it reaches {worst:.2}:1");
        }
    }

    #[test]
    fn a_rail_keeps_its_text_readable() {
        for (name, palette) in palettes() {
            if let Some(rail) = palette.rail {
                assert_eq!(rail.background.a, 1.0, "{name}: the rail is opaque");
                let ratio = contrast(rail.ink, rail.background);
                assert!(ratio >= AA, "{name}: rail text is {ratio:.2}:1");
                let lit = rail.active.over(rail.background);
                let ratio = contrast(rail.ink, lit);
                assert!(ratio >= AA, "{name}: rail text on the open item is {ratio:.2}:1");
            }
        }
    }

    #[test]
    fn a_stored_design_round_trips_and_unknown_ids_give_the_default() {
        let catalogue = Catalogue::bundled();
        for design in all() {
            assert_eq!(catalogue.resolve(Some(&design.id)), *design);
        }
        assert_eq!(catalogue.resolve(None).id, DEFAULT_DESIGN);
        assert_eq!(catalogue.resolve(Some("retired")).id, DEFAULT_DESIGN);
    }

    #[test]
    fn every_bundled_design_passes_the_check_a_plugin_design_must_pass() {
        for design in all() {
            assert_eq!(design.check(), Ok(()), "{}", design.name);
        }
    }

    #[test]
    fn the_designs_look_different() {
        let accents: Vec<_> = all().iter().map(|d| d.light.accent).collect();
        for (i, a) in accents.iter().enumerate() {
            for b in &accents[i + 1..] {
                assert_ne!(a, b, "two designs share an accent");
            }
        }
    }

    fn plugin(uid: &str, enabled: bool, themes: serde_json::Value) -> Plugin {
        Plugin {
            uid: uid.to_owned(),
            name: "Ocean pack".to_owned(),
            version: "1.0.0".to_owned(),
            description: None,
            manifest: serde_json::json!({ "plugin": { "id": uid, "name": "Ocean pack" }, "themes": themes }),
            files: serde_json::Value::Null,
            source_url: None,
            enabled,
            visibility: "private".into(),
        }
    }

    /// A theme a plugin could ship: Canon's colours under another id.
    fn theme(id: &str) -> serde_json::Value {
        let canon = &Catalogue::bundled().find("canon").unwrap();
        let mut value = serde_json::json!({ "id": id, "name": "Harbour", "light": {}, "dark": {} });
        for (mode, palette) in [("light", &canon.light), ("dark", &canon.dark)] {
            let colour = |c: Rgba| format!("rgba({}, {}, {}, {})", c.r, c.g, c.b, c.a);
            value[mode] = serde_json::json!({
                "backdrop": palette.backdrop.map(colour),
                "glass": colour(palette.glass), "glass_strong": colour(palette.glass_strong),
                "edge": colour(palette.edge), "hair": colour(palette.hair),
                "ink": colour(palette.ink), "ink_2": colour(palette.ink_2), "ink_3": colour(palette.ink_3),
                "accent": colour(palette.accent), "accent_ink": colour(palette.accent_ink),
                "crab": colour(palette.crab), "fail": colour(palette.fail), "fail_glass": colour(palette.fail_glass),
                "ok": colour(palette.ok), "warn": colour(palette.warn),
            });
        }
        value
    }

    #[test]
    fn an_enabled_plugin_adds_its_designs_under_its_own_id() {
        let catalogue = Catalogue::with_plugins(&[plugin("acme.ocean", true, serde_json::json!([theme("harbour")]))]);
        assert!(catalogue.problems.is_empty(), "{:?}", catalogue.problems);
        assert_eq!(catalogue.designs.len(), FILES.len() + 1);
        let added = catalogue.find("acme.ocean/harbour").expect("the plugin's design is offered");
        assert_eq!(added.plugin.as_deref(), Some("Ocean pack"));
        assert_eq!(catalogue.resolve(Some("acme.ocean/harbour")).name, "Harbour");
    }

    #[test]
    fn a_disabled_plugin_adds_nothing_and_its_stored_choice_falls_back() {
        let off = Catalogue::with_plugins(&[plugin("acme.ocean", false, serde_json::json!([theme("harbour")]))]);
        assert_eq!(off.designs.len(), FILES.len());
        assert_eq!(off.resolve(Some("acme.ocean/harbour")).id, DEFAULT_DESIGN);
    }

    #[test]
    fn a_plugin_cannot_replace_a_bundled_design() {
        let catalogue = Catalogue::with_plugins(&[plugin("acme.ocean", true, serde_json::json!([theme("canon")]))]);
        assert_eq!(catalogue.find("canon").unwrap().plugin, None);
        assert!(catalogue.find("acme.ocean/canon").is_some(), "it is added beside Canon, not over it");
    }

    #[test]
    fn a_design_with_unreadable_text_is_left_out_and_says_why() {
        let mut bad = theme("faint");
        bad["light"]["ink"] = serde_json::json!("#EEEEEE");
        let catalogue = Catalogue::with_plugins(&[plugin("acme.ocean", true, serde_json::json!([bad, theme("harbour")]))]);
        assert!(catalogue.find("acme.ocean/faint").is_none());
        assert!(catalogue.find("acme.ocean/harbour").is_some(), "one bad design does not stop the others");
        assert_eq!(catalogue.problems.len(), 1);
        assert!(catalogue.problems[0].contains("Harbour") && catalogue.problems[0].contains("ink"), "{:?}", catalogue.problems);
    }

    #[test]
    fn a_design_that_cannot_be_read_or_has_a_bad_id_is_left_out() {
        let mut slashed = theme("a/b");
        slashed["name"] = serde_json::json!("Slashed");
        let catalogue = Catalogue::with_plugins(&[plugin(
            "acme.ocean",
            true,
            serde_json::json!([{ "id": "x", "name": "Half" }, slashed, "text"]),
        )]);
        assert_eq!(catalogue.designs.len(), FILES.len());
        assert_eq!(catalogue.problems.len(), 3, "{:?}", catalogue.problems);
    }

    #[test]
    fn a_new_install_starts_on_shadcn_and_a_stored_choice_wins() {
        let catalogue = Catalogue::bundled();
        assert_eq!(catalogue.designs[0].id, "shadcn", "the picker lists the default first");
        assert_eq!(catalogue.resolve(None).id, "shadcn");
        for stored in ["sea-glass", "canon", "gate-board"] {
            assert_eq!(catalogue.resolve(Some(stored)).id, stored);
        }
    }

    #[test]
    fn a_font_that_is_not_bundled_is_refused_and_no_font_keeps_the_first_faces() {
        let plain = theme("plain");
        let mut named = theme("named");
        named["font"] = serde_json::json!("Geist");
        named["mono_font"] = serde_json::json!("Geist Mono");
        let mut unknown = theme("unknown");
        unknown["font"] = serde_json::json!("Comic Sans MS");
        let mut swapped = theme("swapped");
        swapped["mono_font"] = serde_json::json!("Geist");
        let catalogue =
            Catalogue::with_plugins(&[plugin("acme.ocean", true, serde_json::json!([plain, named, unknown, swapped]))]);
        let plain = catalogue.find("acme.ocean/plain").unwrap();
        assert_eq!((plain.ui_font(), plain.code_font()), ("Bricolage Grotesque", "Martian Mono"));
        let named = catalogue.find("acme.ocean/named").unwrap();
        assert_eq!((named.ui_font(), named.code_font()), ("Geist", "Geist Mono"));
        assert_eq!(catalogue.problems.len(), 2, "{:?}", catalogue.problems);
        assert!(catalogue.problems[0].contains("Comic Sans MS"), "{:?}", catalogue.problems);
        assert!(catalogue.problems[1].contains("mono_font"), "{:?}", catalogue.problems);
    }

    #[test]
    fn the_optional_tokens_that_carry_text_are_checked() {
        for (token, colour) in [
            ("muted", "#777777"),
            ("hover", "#777777"),
            ("table_head", "#777777"),
            ("table_active", "#777777"),
            ("button", "#333333"),
            ("button_hover", "#333333"),
            ("primary_hover", "#DDE8FF"),
            ("link", "#DDDDDD"),
        ] {
            let mut bad = theme("bad");
            bad["light"][token] = serde_json::json!(colour);
            let catalogue = Catalogue::with_plugins(&[plugin("acme.ocean", true, serde_json::json!([bad]))]);
            assert_eq!(catalogue.problems.len(), 1, "{token} should be refused");
            assert!(catalogue.problems[0].contains(token), "{:?}", catalogue.problems);
        }
    }

    #[test]
    fn corners_outside_the_allowed_range_are_refused() {
        let mut wide = theme("round");
        wide["radius"] = serde_json::json!(80);
        let catalogue = Catalogue::with_plugins(&[plugin("acme.ocean", true, serde_json::json!([wide]))]);
        assert!(catalogue.problems[0].contains("radius"), "{:?}", catalogue.problems);
    }
}
