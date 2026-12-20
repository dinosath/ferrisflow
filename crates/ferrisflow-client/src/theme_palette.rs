//! The sea-glass colour tokens, light (Sea glass) and dark (Deep water), as plain values.
//!
//! The UI turns these into its theme; keeping them here lets the contrast rules be tested
//! without a window. Glass is translucent, so text is checked against the glass composited over
//! each part of the backdrop, not against the backdrop itself.

/// A colour with an alpha channel, 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: f32,
}

impl Rgba {
    /// An opaque colour from `0xRRGGBB`.
    pub const fn hex(value: u32) -> Self {
        Self { r: (value >> 16) as u8, g: (value >> 8) as u8, b: value as u8, a: 1.0 }
    }

    /// A colour from channels and an alpha between 0 and 1.
    pub const fn new(r: u8, g: u8, b: u8, a: f32) -> Self {
        Self { r, g, b, a }
    }

    /// This colour laid over `below`, which must be opaque. The result is opaque.
    pub fn over(self, below: Rgba) -> Rgba {
        let mix = |top: u8, bottom: u8| (top as f32 * self.a + bottom as f32 * (1.0 - self.a)).round() as u8;
        Rgba { r: mix(self.r, below.r), g: mix(self.g, below.g), b: mix(self.b, below.b), a: 1.0 }
    }

    /// WCAG relative luminance, 0 (black) to 1 (white).
    pub fn luminance(self) -> f32 {
        let channel = |value: u8| {
            let v = value as f32 / 255.0;
            if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * channel(self.r) + 0.7152 * channel(self.g) + 0.0722 * channel(self.b)
    }
}

/// WCAG contrast ratio between two opaque colours, from 1 to 21.
pub fn contrast(a: Rgba, b: Rgba) -> f32 {
    let (light, dark) = {
        let (la, lb) = (a.luminance(), b.luminance());
        if la >= lb { (la, lb) } else { (lb, la) }
    };
    (light + 0.05) / (dark + 0.05)
}

/// One mode's tokens. Field names follow the plan's token names.
#[derive(Clone, Debug, PartialEq)]
pub struct Palette {
    /// The fixed colour field behind everything: its gradient stops, from the top left.
    pub backdrop: [Rgba; 4],
    pub glass: Rgba,
    pub glass_strong: Rgba,
    pub edge: Rgba,
    pub hair: Rgba,
    pub ink: Rgba,
    pub ink_2: Rgba,
    /// Icons, dividers and placeholders only. Below 4.5:1, so never body text.
    pub ink_3: Rgba,
    pub accent: Rgba,
    pub accent_ink: Rgba,
    pub crab: Rgba,
    pub fail: Rgba,
    pub fail_glass: Rgba,
    pub ok: Rgba,
    pub warn: Rgba,
}

/// Sea glass, the light theme.
pub const SEA_GLASS: Palette = Palette {
    backdrop: [Rgba::hex(0x7FC8B8), Rgba::hex(0x9ED6E0), Rgba::hex(0xF4B79A), Rgba::hex(0xCFEDE6)],
    glass: Rgba::new(232, 248, 244, 0.58),
    glass_strong: Rgba::new(244, 253, 250, 0.82),
    edge: Rgba::new(255, 255, 255, 0.70),
    hair: Rgba::new(15, 42, 46, 0.11),
    ink: Rgba::hex(0x0F2A2E),
    ink_2: Rgba::hex(0x3F5F63),
    ink_3: Rgba::hex(0x7E9A9C),
    accent: Rgba::hex(0x0E7C7B),
    accent_ink: Rgba::hex(0xFFFFFF),
    crab: Rgba::hex(0xE2683C),
    fail: Rgba::hex(0xB8432F),
    fail_glass: Rgba::new(255, 226, 214, 0.72),
    ok: Rgba::hex(0x1C7A4E),
    // The plan gives #9A6A00, which reaches only 4.10:1 on the glass; this is the nearest step that passes AA.
    warn: Rgba::hex(0x855A00),
};

/// Deep water, the dark theme.
pub const DEEP_WATER: Palette = Palette {
    backdrop: [Rgba::hex(0x0F5C5A), Rgba::hex(0x1D3F6E), Rgba::hex(0x6A2E3A), Rgba::hex(0x08212A)],
    glass: Rgba::new(10, 32, 40, 0.58),
    glass_strong: Rgba::new(18, 48, 58, 0.82),
    edge: Rgba::new(160, 230, 220, 0.16),
    hair: Rgba::new(200, 240, 235, 0.10),
    ink: Rgba::hex(0xE8F4F2),
    ink_2: Rgba::hex(0xA3BDBC),
    ink_3: Rgba::hex(0x6F8B8C),
    accent: Rgba::hex(0x3CC2B4),
    accent_ink: Rgba::hex(0x04201F),
    crab: Rgba::hex(0xF07A4C),
    fail: Rgba::hex(0xFF8A73),
    fail_glass: Rgba::new(255, 138, 115, 0.14),
    ok: Rgba::hex(0x5ED3A0),
    warn: Rgba::hex(0xF5C26B),
};

impl Palette {
    /// The colours text can sit on: the glass surface composited over each backdrop stop.
    pub fn text_surfaces(&self) -> Vec<Rgba> {
        self.backdrop.iter().map(|stop| self.glass_strong.over(*stop)).collect()
    }
}

/// Which theme the person chose. `System` follows the operating system.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeChoice {
    Light,
    Dark,
    System,
}

impl ThemeChoice {
    /// The stored preference value for this choice.
    pub fn as_preference(self) -> &'static str {
        match self {
            ThemeChoice::Light => "light",
            ThemeChoice::Dark => "dark",
            ThemeChoice::System => "system",
        }
    }

    /// Reads a stored preference. Anything unknown means the system choice.
    pub fn from_preference(value: Option<&str>) -> Self {
        match value {
            Some("light") => ThemeChoice::Light,
            Some("dark") => ThemeChoice::Dark,
            _ => ThemeChoice::System,
        }
    }

    /// The word the screen shows for this choice.
    pub fn label(self) -> &'static str {
        match self {
            ThemeChoice::Light => "Light",
            ThemeChoice::Dark => "Dark",
            ThemeChoice::System => "System",
        }
    }
}

/// The preference key the theme choice is stored under.
pub const THEME_PREFERENCE: &str = "ui.theme";

#[cfg(test)]
mod tests {
    use super::*;

    /// Body text needs 4.5:1 (WCAG AA).
    const AA: f32 = 4.5;

    #[test]
    fn primary_and_secondary_text_pass_aa_on_glass_in_both_themes() {
        for (name, palette) in [("sea glass", &SEA_GLASS), ("deep water", &DEEP_WATER)] {
            for surface in palette.text_surfaces() {
                for (token, ink) in [("ink", palette.ink), ("ink-2", palette.ink_2)] {
                    let ratio = contrast(ink, surface);
                    assert!(ratio >= AA, "{name}: {token} on glass is {ratio:.2}:1");
                }
            }
        }
    }

    #[test]
    fn status_text_passes_aa_on_glass_in_both_themes() {
        for (name, palette) in [("sea glass", &SEA_GLASS), ("deep water", &DEEP_WATER)] {
            for surface in palette.text_surfaces() {
                for (token, colour) in [("ok", palette.ok), ("fail", palette.fail), ("warn", palette.warn)] {
                    let ratio = contrast(colour, surface);
                    assert!(ratio >= AA, "{name}: {token} on glass is {ratio:.2}:1");
                }
            }
        }
    }

    #[test]
    fn the_accent_carries_its_own_text_in_both_themes() {
        for (name, palette) in [("sea glass", &SEA_GLASS), ("deep water", &DEEP_WATER)] {
            let ratio = contrast(palette.accent_ink, palette.accent);
            assert!(ratio >= AA, "{name}: accent text is {ratio:.2}:1");
        }
    }

    #[test]
    fn ink_three_is_kept_out_of_body_text() {
        // The plan reserves it for icons and dividers, because it falls short of AA on glass.
        for palette in [&SEA_GLASS, &DEEP_WATER] {
            let worst = palette
                .text_surfaces()
                .into_iter()
                .map(|surface| contrast(palette.ink_3, surface))
                .fold(f32::MAX, f32::min);
            assert!(worst < AA, "ink-3 is only for non-text marks, but it reaches {worst:.2}:1");
        }
    }

    #[test]
    fn contrast_is_symmetric_and_bounded() {
        let black = Rgba::hex(0x000000);
        let white = Rgba::hex(0xFFFFFF);
        assert!((contrast(black, white) - 21.0).abs() < 0.01);
        assert!((contrast(white, black) - contrast(black, white)).abs() < f32::EPSILON);
        assert!((contrast(white, white) - 1.0).abs() < 0.01);
    }

    #[test]
    fn glass_over_a_colour_blends_by_its_alpha() {
        let half_white = Rgba::new(255, 255, 255, 0.5).over(Rgba::hex(0x000000));
        assert_eq!((half_white.r, half_white.g, half_white.b), (128, 128, 128));
        assert_eq!(half_white.a, 1.0);
    }

    #[test]
    fn a_stored_choice_round_trips_and_unknown_values_follow_the_system() {
        for choice in [ThemeChoice::Light, ThemeChoice::Dark, ThemeChoice::System] {
            assert_eq!(ThemeChoice::from_preference(Some(choice.as_preference())), choice);
        }
        assert_eq!(ThemeChoice::from_preference(None), ThemeChoice::System);
        assert_eq!(ThemeChoice::from_preference(Some("sepia")), ThemeChoice::System);
    }
}
