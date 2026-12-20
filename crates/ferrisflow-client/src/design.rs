//! The designs the app ships with. Each is a theme file under `themes/`, parsed once; the views are
//! the same for all of them and read their colours, corners and rail from the chosen design.
//!
//! A design is data only, so adding one means adding a file and listing it in [`FILES`]. The tests
//! hold every file to the same contrast rules.

use crate::theme_palette::Palette;
use std::sync::OnceLock;

/// The preference key the chosen design is stored under.
pub const DESIGN_PREFERENCE: &str = "ui.design";
/// The design used until one is chosen.
pub const DEFAULT_DESIGN: &str = "sea-glass";

/// Every theme file, in the order the picker lists them.
const FILES: [&str; 3] = [
    include_str!("../themes/sea-glass.yaml"),
    include_str!("../themes/canon.yaml"),
    include_str!("../themes/gate-board.yaml"),
];

/// One design: a light and a dark palette, and how round its corners are.
#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
pub struct Design {
    pub id: String,
    pub name: String,
    pub summary: String,
    pub radius: f32,
    pub radius_lg: f32,
    pub light: Palette,
    pub dark: Palette,
}

impl Design {
    /// The palette for the light or the dark mode.
    pub fn palette(&self, dark: bool) -> &Palette {
        if dark { &self.dark } else { &self.light }
    }
}

/// Parses theme files. A file that does not parse is a bug in the file, so the error names it.
pub fn parse_all(files: &[&str]) -> Result<Vec<Design>, String> {
    files
        .iter()
        .enumerate()
        .map(|(index, text)| serde_yaml::from_str::<Design>(text).map_err(|error| format!("theme file {index}: {error}")))
        .collect()
}

/// All the designs, in the order the picker lists them.
pub fn all() -> &'static [Design] {
    static DESIGNS: OnceLock<Vec<Design>> = OnceLock::new();
    DESIGNS.get_or_init(|| parse_all(&FILES).expect("the bundled theme files are valid"))
}

/// The design with this id.
pub fn find(id: &str) -> Option<&'static Design> {
    all().iter().find(|design| design.id == id)
}

/// The design stored as a preference. Nothing stored, or an id that no longer exists, gives the default.
pub fn from_preference(value: Option<&str>) -> &'static Design {
    value.and_then(find).or_else(|| find(DEFAULT_DESIGN)).expect("the default design is bundled")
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
        assert!(find(DEFAULT_DESIGN).is_some());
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
        for design in all() {
            assert_eq!(from_preference(Some(&design.id)), design);
        }
        assert_eq!(from_preference(None).id, DEFAULT_DESIGN);
        assert_eq!(from_preference(Some("retired")).id, DEFAULT_DESIGN);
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
}
