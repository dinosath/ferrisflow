//! Credentials and variables. Neither is configurable yet, so each says so plainly.

use crate::parts;
use gpui_kit::assets::IconName;
use gpui_kit::{
    App, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, Window, div,
    component::{
        empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle},
        v_flex,
    },
};

/// An empty resource area: a title and what belongs there.
#[derive(IntoElement)]
pub struct Resource {
    title: SharedString,
    empty_title: SharedString,
    empty_copy: SharedString,
}

impl Resource {
    pub fn credentials() -> Self {
        Self {
            title: "Credentials".into(),
            empty_title: "No credentials configured yet".into(),
            empty_copy: "Manage the connections your workflows can use.".into(),
        }
    }

    /// A destination whose page is still on its way.
    pub fn not_yet(title: &str) -> Self {
        Self {
            title: title.to_owned().into(),
            empty_title: "Not available in this version yet".into(),
            empty_copy: "This page is being ported to the new app.".into(),
        }
    }

    pub fn variables() -> Self {
        Self {
            title: "Variables".into(),
            empty_title: "No variables defined".into(),
            empty_copy: "Manage values shared across your workspace.".into(),
        }
    }
}

impl RenderOnce for Resource {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let _ = IconName::Key;
        v_flex().size_full().child(parts::page_header(self.title, div(), cx)).child(
            v_flex().flex_1().p_6().child(
                Empty::new().header(
                    EmptyHeader::new()
                        .title(EmptyTitle::new().child(self.empty_title))
                        .description(EmptyDescription::new().child(self.empty_copy)),
                ),
            ),
        )
    }
}
