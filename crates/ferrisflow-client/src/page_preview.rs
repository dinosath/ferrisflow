//! The small picture a page card shows for its view type, so a gallery reads at a glance.

/// The outline a page card's preview is drawn with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewShape {
    /// Stacked rows, as a grid or table shows them.
    Rows,
    /// Tiles in a grid, as a gallery shows them.
    Tiles,
    /// Side-by-side lanes, as a kanban board shows them.
    Lanes,
    /// A week of days, as a calendar shows them.
    Days,
    /// Labelled fields, as a form shows them.
    Fields,
}

/// The preview shape for a view type. Unknown types fall back to rows, the most common shape.
pub fn preview_shape(view_type: &str) -> PreviewShape {
    match view_type {
        "gallery" => PreviewShape::Tiles,
        "kanban" => PreviewShape::Lanes,
        "calendar" => PreviewShape::Days,
        "form" => PreviewShape::Fields,
        _ => PreviewShape::Rows,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_view_type_has_its_own_picture() {
        assert_eq!(preview_shape("gallery"), PreviewShape::Tiles);
        assert_eq!(preview_shape("kanban"), PreviewShape::Lanes);
        assert_eq!(preview_shape("calendar"), PreviewShape::Days);
        assert_eq!(preview_shape("form"), PreviewShape::Fields);
    }

    #[test]
    fn grids_and_unknown_types_show_rows() {
        assert_eq!(preview_shape("grid"), PreviewShape::Rows);
        assert_eq!(preview_shape(""), PreviewShape::Rows);
    }
}
