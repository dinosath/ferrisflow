//! Charts. A chart is an entity of its own: it redraws when its data or settings change, not when the
//! rest of the page does.

use super::page::PageView;
use super::rows::{legend_item, rows_message};
use super::style::{chart_color, shared};
use crate::project::{ChartPoint, RowsState, chart_points};
use crate::{ChartProps, ChartSeries, Curve, Height, Node, NodeKind};
use gpui_kit::component::{
    ActiveTheme as _,
    chart::{AreaChart, BarChart, LineChart, PieChart, RadarChart},
    h_flex,
    skeleton::Skeleton,
    v_flex,
};
use gpui_kit::{
    AnyElement, Context, FontWeight, IntoElement, ParentElement as _, Render, SharedString, Styled as _, WeakEntity, Window, div,
    prelude::FluentBuilder as _, rems,
};
use serde_json::Value;
use std::sync::Arc;

pub(crate) struct ChartView {
    page: WeakEntity<PageView>,
    node: Arc<Node>,
    rows: Vec<Arc<Value>>,
    points: Vec<ChartPoint>,
    state: RowsState,
}

/// One bar of a chart with several series. Only the middle bar of a category names it on the axis.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Band {
    place: usize,
    label: SharedString,
}

impl From<Band> for SharedString {
    fn from(band: Band) -> Self {
        band.label
    }
}

struct Bar {
    band: Band,
    name: SharedString,
    value: f64,
    series: usize,
}

fn series_name(series: &ChartSeries) -> SharedString {
    shared(if series.label.is_empty() { &series.field } else { &series.label })
}

impl ChartView {
    pub fn new(page: WeakEntity<PageView>, node: Arc<Node>) -> Self {
        Self { page, node, rows: Vec::new(), points: Vec::new(), state: RowsState::Unbound }
    }

    pub fn set_node(&mut self, node: Arc<Node>, cx: &mut Context<Self>) {
        self.node = node;
        self.project();
        cx.notify();
    }

    pub fn set_rows(&mut self, rows: &[Arc<Value>], state: RowsState, cx: &mut Context<Self>) {
        self.rows = rows.to_vec();
        self.state = state;
        self.project();
        cx.notify();
    }

    fn project(&mut self) {
        let Some(props) = self.node.kind.chart() else { return };
        self.points = chart_points(props, &self.rows);
        if self.state == RowsState::Ready && self.points.is_empty() {
            self.state = RowsState::Failed("None of the rows has a number to chart. Check the fields.".into());
        }
    }

    fn chart(&self, props: &ChartProps, cx: &Context<Self>) -> AnyElement {
        let id = SharedString::from(self.node.id.to_shared());
        let title = shared(props.title.source());
        let label = if title.is_empty() { SharedString::from(self.node.spec().label) } else { title };
        let points = self.points.clone();
        let color = |index: usize| chart_color(props.series.get(index).and_then(|series| series.color), index, cx);
        let first = props.series.first().map(series_name).unwrap_or_default();
        let grid = !props.hide_grid;
        let x = |point: &ChartPoint| shared(&point.label);
        match &self.node.kind {
            NodeKind::LineChart(_) if props.series.len() == 1 => {
                let chart = LineChart::new(points)
                    .id(id)
                    .accessibility_label(label)
                    .name(first)
                    .x(x)
                    .y(|point| point.values[0])
                    .stroke(color(0))
                    .grid(grid)
                    .y_axis(true);
                match props.curve {
                    Curve::Natural => chart.natural(),
                    Curve::Linear => chart.linear(),
                    Curve::Step => chart.step_after(),
                }
                .into_any_element()
            }
            // An area chart without its fill draws several lines on one scale.
            NodeKind::AreaChart(_) | NodeKind::LineChart(_) => {
                let filled = matches!(self.node.kind, NodeKind::AreaChart(_));
                let mut chart =
                    AreaChart::new(points).id(id).accessibility_label(label).x(x).grid(grid).y_axis(true);
                for (index, series) in props.series.iter().enumerate() {
                    let color = color(index);
                    chart = chart
                        .y(move |point| point.values[index])
                        .stroke(color)
                        .fill(color.opacity(if filled { 0.25 } else { 0. }))
                        .name(series_name(series));
                    chart = match props.curve {
                        Curve::Natural => chart.natural(),
                        Curve::Linear => chart.linear(),
                        Curve::Step => chart.step_after(),
                    };
                }
                chart.into_any_element()
            }
            NodeKind::BarChart(_) => {
                let count = props.series.len();
                let names: Vec<SharedString> = props.series.iter().map(series_name).collect();
                let colors: Vec<_> = (0..count).map(color).collect();
                let bars: Vec<Bar> = points
                    .iter()
                    .enumerate()
                    .flat_map(|(place, point)| {
                        let names = &names;
                        point.values.iter().enumerate().map(move |(series, value)| Bar {
                            band: Band {
                                place: place * count + series,
                                label: if series == count / 2 { shared(&point.label) } else { SharedString::default() },
                            },
                            name: if count == 1 {
                                shared(&point.label)
                            } else {
                                format!("{} · {}", point.label, names[series]).into()
                            },
                            value: *value,
                            series,
                        })
                    })
                    .collect();
                BarChart::new(bars)
                    .id(id)
                    .accessibility_label(label)
                    .name(first)
                    .tooltip_title(|bar: &Bar| bar.name.clone())
                    .band(|bar: &Bar| bar.band.clone())
                    .value(|bar: &Bar| bar.value)
                    .fill(move |bar: &Bar, _, _, _| colors[bar.series])
                    .grid(grid)
                    .value_axis(true)
                    .into_any_element()
            }
            NodeKind::PieChart(_) => {
                let colors: Vec<_> = (0..points.len()).map(|index| chart_color(None, index, cx)).collect();
                let slices: Vec<(usize, ChartPoint)> = points.into_iter().enumerate().collect();
                PieChart::new(slices)
                    .id(id)
                    .accessibility_label(label)
                    .name(first)
                    .value(|(_, point)| point.values[0].max(0.) as f32)
                    .color(move |(index, _)| colors[*index])
                    .tooltip_name(|(_, point)| shared(&point.label))
                    .when(props.donut, |chart| chart.inner_radius_ratio(0.6))
                    .into_any_element()
            }
            _ => {
                let mut chart = RadarChart::new(points)
                    .id(id)
                    .accessibility_label(label)
                    .label(|point: &ChartPoint| shared(&point.label))
                    .grid(grid);
                for (index, series) in props.series.iter().enumerate() {
                    let color = color(index);
                    chart = chart
                        .value(move |point: &ChartPoint| point.values[index])
                        .stroke(color)
                        .fill(color.opacity(0.2))
                        .name(series_name(series));
                }
                chart.into_any_element()
            }
        }
    }

    fn legend(&self, props: &ChartProps, cx: &Context<Self>) -> Option<AnyElement> {
        let pie = matches!(self.node.kind, NodeKind::PieChart(_));
        // One series is named by the title already.
        if props.hide_legend || (!pie && props.series.len() < 2) {
            return None;
        }
        let entries: Vec<(SharedString, gpui_kit::Hsla)> = if pie {
            self.points.iter().enumerate().map(|(index, point)| (shared(&point.label), chart_color(None, index, cx))).collect()
        } else {
            let color = |index: usize, series: &ChartSeries| chart_color(series.color, index, cx);
            props.series.iter().enumerate().map(|(index, series)| (series_name(series), color(index, series))).collect()
        };
        let items = entries.into_iter().map(|(name, color)| legend_item(name, color, cx));
        Some(h_flex().flex_wrap().gap_3().justify_center().children(items).into_any_element())
    }
}

impl Render for ChartView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(props) = self.node.kind.chart() else { return div().into_any_element() };
        let height = rems(self.node.style.height.and_then(Height::rems).unwrap_or(16.));
        let body = match &self.state {
            RowsState::Ready => div().w_full().h(height).child(self.chart(props, cx)).into_any_element(),
            RowsState::Loading => Skeleton::new().w_full().h(height).rounded_md().into_any_element(),
            state => {
                div()
                    .w_full()
                    .min_h(height)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(rows_message(&self.page, &self.node, state, shared(props.empty.source()), cx))
                    .into_any_element()
            }
        };
        v_flex()
            .w_full()
            .gap_3()
            .when(!props.title.is_empty(), |chart| {
                chart.child(div().font_weight(FontWeight::MEDIUM).child(super::nodes::said(shared(props.title.source()))))
            })
            .child(body)
            .when(self.state == RowsState::Ready, |chart| chart.children(self.legend(props, cx)))
            .text_color(cx.theme().foreground)
            .into_any_element()
    }
}
