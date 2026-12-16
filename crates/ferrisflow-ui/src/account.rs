//! Who is signed in and what they may do.

use crate::parts;
use ferrisflow_client::Principal;
use gpui_kit::{
    App, IntoElement, ParentElement as _, RenderOnce, Styled as _, Window, div,
    component::{ActiveTheme as _, h_flex, v_flex},
};

#[derive(IntoElement)]
pub struct Account {
    principal: Principal,
}

impl Account {
    pub fn new(principal: Principal) -> Self {
        Self { principal }
    }
}

impl RenderOnce for Account {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let name = self.principal.display_name().to_owned();
        let initial = name.chars().next().unwrap_or('U').to_uppercase().to_string();
        let role = if self.principal.is_admin() { "Administrator" } else { "Workspace user" };
        let permissions = if self.principal.scopes.is_empty() {
            "No additional permissions".to_owned()
        } else {
            self.principal.scopes.join(", ")
        };
        let detail = |label: &'static str, value: String| {
            v_flex()
                .gap_0p5()
                .child(div().text_sm().text_color(theme.muted_foreground).child(label))
                .child(div().font_weight(gpui_kit::FontWeight::SEMIBOLD).child(value))
        };
        v_flex()
            .size_full()
            .child(parts::page_header("Account", div(), cx))
            .child(
                v_flex().p_6().child(
                    h_flex()
                        .gap_6()
                        .p_6()
                        .items_start()
                        .rounded(theme.radius)
                        .border_1()
                        .border_color(theme.border)
                        .child(
                            div()
                                .size_16()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_full()
                                .bg(theme.primary)
                                .text_color(theme.primary_foreground)
                                .text_2xl()
                                .child(initial),
                        )
                        .child(
                            v_flex()
                                .gap_3()
                                .child(detail("Username", name))
                                .child(detail("Account type", role.to_owned()))
                                .child(detail("Permissions", permissions)),
                        ),
                ),
            )
    }
}
