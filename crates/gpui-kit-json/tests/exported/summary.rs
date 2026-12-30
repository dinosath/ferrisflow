//! Summary, exported from its page document.

use gpui_kit::{
    App,
    FontWeight,
    IntoElement,
    ParentElement as _,
    RenderOnce,
    SharedString,
    Styled as _,
    Window,
    div,
    rems,
};
use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::component::chart::LineChart;

/// One row of data.
#[derive(Clone, Debug, Default)]
pub struct SalesMonthsRow {
    pub month: SharedString,
    pub total: f64,
}

/// Summary
#[derive(Clone, Default, IntoElement)]
pub struct Summary {
    pub sales_months: Vec<SalesMonthsRow>,
    pub sales_total: SharedString,
    pub sales_updated: SharedString,
}

impl RenderOnce for Summary {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        v_flex()
            .w_full()
            .gap_4()
            .p_4()
            .child(div().text_2xl().font_weight(FontWeight::SEMIBOLD).child("Summary"))
            .child(
                div()
                    .w_full()
                    .grid()
                    .grid_cols(2)
                    .gap_4()
                    .child(
                        v_flex()
                            .w_full()
                            .gap_1()
                            .p_4()
                            .border_1()
                            .border_color(cx.theme().border)
                            .rounded_lg()
                            .child(div().text_sm().text_color(cx.theme().muted_foreground).child("Total"))
                            .child(div().text_2xl().font_weight(FontWeight::SEMIBOLD).child(self.sales_total.clone()))
                            .child(div().text_xs().text_color(cx.theme().success).child("This month")),
                    )
                    .child(
                        div()
                            .p_2()
                            .text_color(cx.theme().muted_foreground)
                            .bg(cx.theme().muted)
                            .rounded_md()
                            .child(format!("Updated {}", self.sales_updated)),
                    ),
            )
            .child(
                v_flex()
                    .w_full()
                    .gap_3()
                    .child(div().font_weight(FontWeight::MEDIUM).child("By month"))
                    .child(
                        div()
                            .w_full()
                            .h(rems(16.0))
                            .child(
                                LineChart::new(self.sales_months.clone())
                                    .id("chart")
                                    .accessibility_label("By month")
                                    .x(|row| row.month.clone())
                                    .y_axis(true)
                                    .name("Sales")
                                    .y(|row| row.total)
                                    .stroke(cx.theme().chart_1)
                                    .natural(),
                            ),
                    ),
            )
    }
}
