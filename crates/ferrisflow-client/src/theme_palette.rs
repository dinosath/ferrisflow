//! The colour tokens of a design, one palette for light and one for dark, as plain values.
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

impl Rgba {
    /// Reads `#RRGGBB`, or `rgba(r, g, b, a)` with the alpha between 0 and 1.
    pub fn parse(text: &str) -> Result<Self, String> {
        let text = text.trim();
        if let Some(hex) = text.strip_prefix('#') {
            if hex.len() != 6 {
                return Err(format!("`{text}` is not #RRGGBB"));
            }
            let value = u32::from_str_radix(hex, 16).map_err(|_| format!("`{text}` is not #RRGGBB"))?;
            return Ok(Self::hex(value));
        }
        let inner = text
            .strip_prefix("rgba(")
            .and_then(|rest| rest.strip_suffix(')'))
            .ok_or_else(|| format!("`{text}` is neither #RRGGBB nor rgba(r, g, b, a)"))?;
        let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
        if parts.len() != 4 {
            return Err(format!("`{text}` needs four numbers"));
        }
        let channel = |part: &str| part.parse::<u8>().map_err(|_| format!("`{part}` is not a channel from 0 to 255"));
        let alpha: f32 = parts[3].parse().map_err(|_| format!("`{}` is not an alpha", parts[3]))?;
        if !(0.0..=1.0).contains(&alpha) {
            return Err(format!("alpha {alpha} is outside 0 to 1"));
        }
        Ok(Self::new(channel(parts[0])?, channel(parts[1])?, channel(parts[2])?, alpha))
    }
}

impl<'de> serde::Deserialize<'de> for Rgba {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = <String as serde::Deserialize>::deserialize(deserializer)?;
        Self::parse(&text).map_err(serde::de::Error::custom)
    }
}

/// The side rail, when a design wants it to differ from the page (a dark rail beside a light page).
#[derive(Clone, Copy, Debug, PartialEq, serde::Deserialize)]
pub struct Rail {
    pub background: Rgba,
    pub ink: Rgba,
    /// The highlight behind the open page's item.
    pub active: Rgba,
    /// The hairline beside the rail. A rail that names one also paints gpui-kit's own sidebars.
    #[serde(default)]
    pub border: Option<Rgba>,
}

/// One mode's tokens. Field names follow the plan's token names.
#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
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
    /// Absent means the rail takes the page surface.
    #[serde(default)]
    pub rail: Option<Rail>,

    // Optional tokens. Without them the theme derives the colour from the ones above, so a design
    // that leaves them out looks the way it always has.
    /// Quiet fills: skeletons, tab bars, group boxes. Otherwise `glass` over the page.
    #[serde(default)]
    pub muted: Option<Rgba>,
    /// What the pointer is on. Otherwise a tint of the accent.
    #[serde(default)]
    pub hover: Option<Rgba>,
    /// Lines between and around surfaces. Otherwise `hair` over the surface.
    #[serde(default)]
    pub border: Option<Rgba>,
    /// The edge of fields and outline buttons. Otherwise a tint of the ink.
    #[serde(default)]
    pub input_border: Option<Rgba>,
    /// The focus ring. Otherwise the accent.
    #[serde(default)]
    pub ring: Option<Rgba>,
    /// A primary button under the pointer. Otherwise a lighter accent.
    #[serde(default)]
    pub primary_hover: Option<Rgba>,
    /// Links. Otherwise the accent.
    #[serde(default)]
    pub link: Option<Rgba>,
    /// Behind a table's column names. Otherwise `muted`.
    #[serde(default)]
    pub table_head: Option<Rgba>,
    /// The line between rows. Otherwise `border`.
    #[serde(default)]
    pub table_row_border: Option<Rgba>,
    /// Behind a selected row. Otherwise `hover`.
    #[serde(default)]
    pub table_active: Option<Rgba>,
    /// Around a selected row or cell. Otherwise the accent.
    #[serde(default)]
    pub table_active_border: Option<Rgba>,
    /// Behind selected text. Otherwise a tint of the accent.
    #[serde(default)]
    pub selection: Option<Rgba>,
    /// A plain button. Otherwise `muted`.
    #[serde(default)]
    pub button: Option<Rgba>,
    /// A plain button under the pointer. Otherwise `hover`.
    #[serde(default)]
    pub button_hover: Option<Rgba>,
}

impl Palette {
    /// The colours text can sit on: the glass surface composited over each backdrop stop.
    pub fn text_surfaces(&self) -> Vec<Rgba> {
        self.backdrop.iter().map(|stop| self.glass_strong.over(*stop)).collect()
    }

    /// The opaque surface that cards, tables and dialogs are painted with.
    pub fn surface(&self) -> Rgba {
        self.glass_strong.over(self.backdrop[3])
    }

    /// The optional grounds a design sets that body text sits on, each with its token's name.
    pub fn named_text_grounds(&self) -> Vec<(&'static str, Rgba)> {
        let surface = self.surface();
        [
            ("muted", self.muted),
            ("hover", self.hover),
            ("table_head", self.table_head),
            ("table_active", self.table_active),
            ("button", self.button),
            ("button_hover", self.button_hover),
        ]
        .into_iter()
        .filter_map(|(token, colour)| colour.map(|colour| (token, colour.over(surface))))
        .collect()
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
