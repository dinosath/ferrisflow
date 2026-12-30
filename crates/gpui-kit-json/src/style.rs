//! Style tokens. A page picks steps of GPUI Kit's scales and roles of the active theme; it cannot
//! name a raw colour or a pixel position, so every page follows the theme.

use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as _};

/// Declares an enum of tokens with their JSON names, and lists them for pickers.
macro_rules! tokens {
    ($(#[$meta:meta])* $name:ident { $($variant:ident => $text:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        pub enum $name { $(#[serde(rename = $text)] $variant),+ }

        impl $name {
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            /// The name used in JSON.
            pub fn name(self) -> &'static str {
                match self { $(Self::$variant => $text),+ }
            }

            pub fn from_name(name: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|token| token.name() == name)
            }
        }
    };
}
pub(crate) use tokens;

/// A step of the spacing scale: `4` is what `gap_4` and `p_4` use.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Space(u8);

impl Space {
    pub const STEPS: &'static [u8] = &[0, 1, 2, 3, 4, 5, 6, 8, 10, 12, 16];

    pub fn new(step: u8) -> Option<Self> {
        Self::STEPS.contains(&step).then_some(Self(step))
    }

    pub fn step(self) -> u8 {
        self.0
    }

    /// The size in rems.
    pub fn rems(self) -> f32 {
        f32::from(self.0) * 0.25
    }
}

impl Serialize for Space {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u8(self.0)
    }
}

impl<'de> Deserialize<'de> for Space {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let step = u8::deserialize(deserializer)?;
        Self::new(step).ok_or_else(|| D::Error::custom(format!("{step} is not a spacing step; use {:?}", Self::STEPS)))
    }
}

tokens! {
    /// How wide something is.
    Width {
        Auto => "auto", Full => "full", Half => "1/2", Third => "1/3", TwoThirds => "2/3", Quarter => "1/4",
        Xs => "xs", Sm => "sm", Md => "md", Lg => "lg", Xl => "xl",
    }
}
tokens! {
    /// How tall something is.
    Height { Auto => "auto", Full => "full", Xs => "xs", Sm => "sm", Md => "md", Lg => "lg", Xl => "xl" }
}
tokens! {
    /// Placement across the direction children flow in.
    Items { Start => "start", Center => "center", End => "end", Stretch => "stretch" }
}
tokens! {
    /// Placement along the direction children flow in.
    Justify { Start => "start", Center => "center", End => "end", Between => "between" }
}
tokens! {
    TextSize {
        Xs => "text_xs", Sm => "text_sm", Base => "text_base", Lg => "text_lg", Xl => "text_xl",
        Xl2 => "text_2xl", Xl3 => "text_3xl",
    }
}
tokens! {
    Weight { Normal => "normal", Medium => "medium", Semibold => "semibold", Bold => "bold" }
}
tokens! {
    TextAlign { Left => "left", Center => "center", Right => "right" }
}
tokens! {
    Rounded {
        None => "none", Sm => "rounded_sm", Md => "rounded_md", Lg => "rounded_lg", Xl => "rounded_xl",
        Full => "rounded_full",
    }
}
tokens! {
    /// A colour of the active theme, by what it is for.
    ColorRole {
        Background => "background", Foreground => "foreground", Muted => "muted",
        MutedForeground => "muted_foreground", GroupBox => "group_box", Accent => "accent",
        AccentForeground => "accent_foreground", Secondary => "secondary", Primary => "primary",
        PrimaryForeground => "primary_foreground", Danger => "danger", Warning => "warning", Success => "success",
        Info => "info", Border => "border",
    }
}
tokens! {
    /// How much room a page has. Measured on the page itself, not on the window.
    Breakpoint { Compact => "compact", Medium => "medium", Expanded => "expanded" }
}

impl Breakpoint {
    /// The breakpoint for a page this many pixels wide.
    pub fn for_width(width: f32) -> Self {
        match width {
            width if width < 640. => Self::Compact,
            width if width < 1024. => Self::Medium,
            _ => Self::Expanded,
        }
    }
}

impl Width {
    /// The width in rems, for the fixed steps.
    pub fn rems(self) -> Option<f32> {
        match self {
            Self::Xs => Some(12.),
            Self::Sm => Some(16.),
            Self::Md => Some(24.),
            Self::Lg => Some(32.),
            Self::Xl => Some(48.),
            _ => None,
        }
    }

    /// The share of the parent, for the relative steps.
    pub fn fraction(self) -> Option<f32> {
        match self {
            Self::Full => Some(1.),
            Self::Half => Some(0.5),
            Self::Third => Some(1. / 3.),
            Self::TwoThirds => Some(2. / 3.),
            Self::Quarter => Some(0.25),
            _ => None,
        }
    }
}

impl Height {
    /// The height in rems, for the fixed steps.
    pub fn rems(self) -> Option<f32> {
        match self {
            Self::Xs => Some(6.),
            Self::Sm => Some(10.),
            Self::Md => Some(16.),
            Self::Lg => Some(24.),
            Self::Xl => Some(36.),
            Self::Auto | Self::Full => None,
        }
    }
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// The look of one node. Everything is optional: a component's own look is the default.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct StyleTokens {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gap: Option<Space>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub p: Option<Space>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub px: Option<Space>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub py: Option<Space>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<Width>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<Height>,
    /// Whether the node takes the room that is left.
    #[serde(skip_serializing_if = "is_false")]
    pub flex_1: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub wrap: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub items: Option<Items>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub justify: Option<Justify>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<TextSize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weight: Option<Weight>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub align: Option<TextAlign>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<ColorRole>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub background: Option<ColorRole>,
    #[serde(skip_serializing_if = "is_false")]
    pub border: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rounded: Option<Rounded>,
    /// The page sizes that leave this node out.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hide_on: Vec<Breakpoint>,
}

impl StyleTokens {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// How many columns a grid has at each page size.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "ColumnsRepr", into = "ColumnsRepr")]
pub struct Columns {
    pub compact: u8,
    pub medium: u8,
    pub expanded: u8,
}

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum ColumnsRepr {
    Same(u8),
    Each { compact: u8, medium: u8, expanded: u8 },
}

impl From<ColumnsRepr> for Columns {
    fn from(columns: ColumnsRepr) -> Self {
        let clamp = |count: u8| count.clamp(1, 12);
        match columns {
            ColumnsRepr::Same(count) => Self::up_to(count),
            ColumnsRepr::Each { compact, medium, expanded } => {
                Self { compact: clamp(compact), medium: clamp(medium), expanded: clamp(expanded) }
            }
        }
    }
}

impl From<Columns> for ColumnsRepr {
    fn from(columns: Columns) -> Self {
        if columns == Columns::up_to(columns.expanded) {
            Self::Same(columns.expanded)
        } else {
            Self::Each { compact: columns.compact, medium: columns.medium, expanded: columns.expanded }
        }
    }
}

impl Default for Columns {
    fn default() -> Self {
        Self::up_to(3)
    }
}

impl Columns {
    /// `count` columns where there is room, at most two on a medium page and one on a compact one.
    pub fn up_to(count: u8) -> Self {
        let count = count.clamp(1, 12);
        Self { compact: 1, medium: count.min(2), expanded: count }
    }

    pub fn at(self, breakpoint: Breakpoint) -> u8 {
        match breakpoint {
            Breakpoint::Compact => self.compact,
            Breakpoint::Medium => self.medium,
            Breakpoint::Expanded => self.expanded,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn raw_colours_pixels_and_unknown_settings_are_refused() {
        for bad in [
            json!({ "color": "#ff0000" }),
            json!({ "p": 7 }),
            json!({ "p": "13px" }),
            json!({ "left": 10 }),
            json!({ "rounded": "11px" }),
        ] {
            assert!(serde_json::from_value::<StyleTokens>(bad.clone()).is_err(), "{bad} should be refused");
        }
    }

    #[test]
    fn styles_round_trip_without_their_defaults() {
        let style = json!({ "gap": 4, "flex_1": true, "text": "text_2xl", "color": "muted_foreground", "hide_on": ["compact"] });
        let parsed: StyleTokens = serde_json::from_value(style.clone()).unwrap();
        assert_eq!(serde_json::to_value(&parsed).unwrap(), style);
        assert_eq!(serde_json::to_value(StyleTokens::default()).unwrap(), json!({}));
    }

    #[test]
    fn columns_follow_the_page_size() {
        let same: Columns = serde_json::from_value(json!(4)).unwrap();
        assert_eq!([Breakpoint::Compact, Breakpoint::Medium, Breakpoint::Expanded].map(|size| same.at(size)), [1, 2, 4]);
        let each = json!({ "compact": 2, "medium": 3, "expanded": 6 });
        let parsed: Columns = serde_json::from_value(each.clone()).unwrap();
        assert_eq!(serde_json::to_value(parsed).unwrap(), each);
        assert_eq!(Breakpoint::for_width(500.), Breakpoint::Compact);
        assert_eq!(Breakpoint::for_width(1024.), Breakpoint::Expanded);
    }
}
