//! Draws each kind of node with its GPUI Kit component.

use super::RunKey;
use super::page::{Origin, PageView, RowDrawn};
use super::rows::styled_button;
use super::style::{apply, icon, tone_color};
use crate::{
    Accepts, ActionSlot, BoxLook, Direction, FieldKey, Fit, FormProps, Height, MarkerLook, Node, NodeKind,
    SectionProps, StyleTokens, TabsLook, TextFormat, Tone, Width,
};
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _,
    accordion::Accordion,
    alert::{Alert, AlertVariant},
    badge::Badge,
    button::{Button, ButtonVariants as _},
    collapsible::Collapsible,
    description_list::DescriptionList,
    form::{field, v_form},
    group_box::{GroupBox, GroupBoxVariants as _},
    h_flex,
    marker::{Marker, MarkerContent, MarkerIcon, MarkerVariant},
    progress::{Progress, ProgressCircle},
    resizable::{h_resizable, resizable_panel, v_resizable},
    separator::Separator,
    tab::{Tab, TabBar},
    tag::Tag,
    text::TextView,
    v_flex,
};
use gpui_kit::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ObjectFit, ParentElement as _, Pixels, SharedString,
    Styled as _, StyledImage as _, Window, div, img, prelude::FluentBuilder as _, rems,
};
use serde_json::Value;
use std::sync::Arc;

/// Whether a node is as wide as what it is in when its style does not say.
fn fills_its_row(node: &Node) -> bool {
    !matches!(
        node.kind,
        NodeKind::Heading(_)
            | NodeKind::Label(_)
            | NodeKind::Icon(_)
            | NodeKind::Badge(_)
            | NodeKind::Tag(_)
            | NodeKind::Button(_)
            | NodeKind::ProgressCircle(_)
            | NodeKind::Spacer(_)
    )
}

/// Text as an element that tests can find.
pub(crate) fn said(text: SharedString) -> impl IntoElement {
    div().min_w_0().child(text.clone()).test_text(text)
}

/// The row a node is drawn on, inside a repeater.
pub(crate) type OnRow<'a> = Option<(&'a RowDrawn, &'a Arc<Value>)>;

fn alert_variant(tone: Tone) -> AlertVariant {
    match tone {
        Tone::Neutral => AlertVariant::Default,
        Tone::Info => AlertVariant::Info,
        Tone::Success => AlertVariant::Success,
        Tone::Warning => AlertVariant::Warning,
        Tone::Danger => AlertVariant::Error,
    }
}

impl PageView {
    /// Whether a node takes up room: it is not hidden, its condition holds, and the page has its size.
    fn is_shown(&self, node: &Node, row: OnRow) -> bool {
        if node.style.hide_on.contains(&self.breakpoint) {
            return false;
        }
        if self.is_building() {
            return true;
        }
        let drawn = match row {
            Some((row, _)) => row.nodes.get(&node.id),
            None => self.drawn.get(&node.id),
        };
        !node.hidden && !drawn.is_some_and(|drawn| drawn.gone)
    }

    fn inside(&self, node: &Arc<Node>, row: OnRow, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        node.children
            .iter()
            .filter(|child| self.is_shown(child, row))
            .map(|child| self.node(child, row, window, cx))
            .collect()
    }

    /// Draws a node and what is inside it.
    pub(crate) fn node(&self, node: &Arc<Node>, row: OnRow, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if !self.is_shown(node, row) {
            return div().into_any_element();
        }
        let Some(decorate) = self.decorator().cloned() else { return self.plain(node, row, window, cx) };
        // The frame an editor puts around the node takes the node's place, so it has the node's width.
        let width = node.style.width.or_else(|| fills_its_row(node).then_some(Width::Full));
        let place = StyleTokens { width, flex_1: node.style.flex_1, ..StyleTokens::default() };
        let element = if node.style.width.is_some() || node.style.flex_1 {
            let mut inner = (**node).clone();
            inner.style.width = None;
            inner.style.flex_1 = false;
            self.plain(&Arc::new(inner), row, window, cx)
        } else {
            self.plain(node, row, window, cx)
        };
        apply(v_flex().min_w_0(), &place, cx).child(decorate(node, element, window, cx)).into_any_element()
    }

    /// Draws what is inside the node first, so that a deep page does not hold the large frame of
    /// `draw` once per level. The web app's stack is small.
    fn plain(&self, node: &Arc<Node>, row: OnRow, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let children = self.inside(node, row, window, cx);
        self.draw(node, children, row, window.rem_size(), cx)
    }

    #[inline(never)]
    fn draw(
        &self, node: &Arc<Node>, mut children: Vec<AnyElement>, row: OnRow, rem: Pixels, cx: &mut Context<Self>,
    ) -> AnyElement {
        let style = &node.style;
        let element_id = match row {
            Some((row, _)) => SharedString::from(format!("{}-{}", node.id, row.index)),
            None => SharedString::from(node.id.to_shared()),
        };
        let text = |name: &'static str, template: &crate::Template| {
            self.text(&node.id, FieldKey(name, 0), template, row.map(|(row, _)| row))
        };
        let drawn = match row {
            Some((row, _)) => row.nodes.get(&node.id),
            None => self.drawn.get(&node.id),
        };
        if self.is_building() && children.is_empty() && node.spec().accepts != Accepts::Nothing {
            children.push(
                div()
                    .w_full()
                    .p_4()
                    .rounded_md()
                    .border_1()
                    .border_dashed()
                    .border_color(cx.theme().border)
                    .text_sm()
                    .text_center()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!("Drop a component into this {}", node.spec().label.to_lowercase()))
                    .into_any_element(),
            );
        }
        match &node.kind {
            NodeKind::VFlex(_) | NodeKind::Slot(_) => {
                apply(v_flex().min_w_0(), style, cx).when(style.width.is_none(), |column| column.w_full()).children(children).into_any_element()
            }
            NodeKind::HFlex(_) => {
                apply(h_flex().min_w_0(), style, cx).when(style.width.is_none(), |row| row.w_full()).children(children).into_any_element()
            }
            NodeKind::Grid(props) => {
                let columns = u16::from(props.columns.at(self.breakpoint));
                apply(div().w_full().grid().grid_cols(columns), style, cx).children(children).into_any_element()
            }
            NodeKind::GroupBox(props) => {
                let title = text("title", &props.title);
                let group = GroupBox::new().id(element_id);
                let group = match props.look {
                    BoxLook::Outline => group.outline(),
                    BoxLook::Fill => group.fill(),
                    BoxLook::Normal => group,
                };
                let gap = style.gap.map_or(1., crate::Space::rems);
                let group = if title.is_empty() { group } else { group.title(said(title)) };
                framed(style, cx).child(group.child(v_flex().w_full().gap(rems(gap)).children(children))).into_any_element()
            }
            NodeKind::Tabs(props) => {
                let shown: Vec<&Arc<Node>> = node.children.iter().filter(|tab| self.is_shown(tab, row)).collect();
                let open = self.tabs.get(&node.id).copied().unwrap_or(0).min(shown.len().saturating_sub(1));
                let titles = shown.iter().filter_map(|tab| {
                    let NodeKind::Tab(props) = &tab.kind else { return None };
                    let title = self.text(&tab.id, FieldKey("title", 0), &props.title, None);
                    let label = Tab::new().label(title);
                    Some(if props.icon.is_empty() { label } else { label.prefix(icon(&props.icon).small()) })
                });
                let bar = TabBar::new(element_id).selected_index(open).children(titles);
                let bar = match props.look {
                    TabsLook::Underline => bar.underline(),
                    TabsLook::Segmented => bar.segmented(),
                    TabsLook::Pill => bar.pill(),
                };
                let id = node.id.clone();
                let bar = bar.on_click(cx.listener(move |page, index: &usize, _, cx| {
                    page.tabs.insert(id.clone(), *index);
                    cx.notify();
                }));
                // Only the open tab is drawn, so the others cost nothing.
                let content = if shown.is_empty() { None } else { Some(children.swap_remove(open.min(children.len() - 1))) };
                framed(style, cx).child(v_flex().w_full().gap_4().child(bar).children(content)).into_any_element()
            }
            NodeKind::Tab(_) => {
                apply(v_flex().w_full().gap_4(), style, cx).children(children).into_any_element()
            }
            NodeKind::Resizable(props) => {
                let group = match props.direction {
                    Direction::Horizontal => h_resizable(element_id),
                    Direction::Vertical => v_resizable(element_id),
                };
                let panes = children.into_iter().map(|child| {
                    resizable_panel().size_range(rem * 7.5..rem * 250.).child(div().size_full().p_2().overflow_hidden().child(child))
                });
                let height = style.height.and_then(Height::rems).unwrap_or(20.);
                framed(style, cx)
                    .h(rems(height))
                    .border_1()
                    .border_color(cx.theme().border)
                    .rounded(cx.theme().radius)
                    .overflow_hidden()
                    .child(group.children(panes))
                    .into_any_element()
            }
            NodeKind::Accordion(_) => {
                let sections: Vec<(Arc<Node>, SectionProps, AnyElement)> = node
                    .children
                    .iter()
                    .filter(|section| self.is_shown(section, row))
                    .zip(children)
                    .filter_map(|(section, content)| match &section.kind {
                        NodeKind::AccordionItem(props) => Some((section.clone(), props.clone(), content)),
                        _ => None,
                    })
                    .collect();
                let ids: Vec<_> = sections.iter().map(|(section, ..)| section.id.clone()).collect();
                let mut accordion = Accordion::new(element_id).multiple(true);
                for (section, props, content) in sections {
                    let open = self.sections.get(&section.id).copied().unwrap_or(props.open) || self.is_building();
                    let title = self.text(&section.id, FieldKey("title", 0), &props.title, None);
                    accordion = accordion.item(|item| {
                        let item = item.title(said(title.clone())).accessibility_label(title).open(open).child(content);
                        if props.icon.is_empty() { item } else { item.icon(icon(&props.icon)) }
                    });
                }
                let accordion = accordion.on_toggle_click(cx.listener(move |page, open: &[usize], _, cx| {
                    for (index, id) in ids.iter().enumerate() {
                        page.sections.insert(id.clone(), open.contains(&index));
                    }
                    cx.notify();
                }));
                framed(style, cx).child(accordion).into_any_element()
            }
            NodeKind::AccordionItem(_) => {
                apply(v_flex().w_full().gap_4(), style, cx).children(children).into_any_element()
            }
            NodeKind::Collapsible(props) => {
                let open = self.sections.get(&node.id).copied().unwrap_or(props.open) || self.is_building();
                let id = node.id.clone();
                let toggle = Button::new(element_id)
                    .ghost()
                    .icon(icon(if open { "chevron-down" } else { "chevron-right" }))
                    .label(text("title", &props.title))
                    .on_click(cx.listener(move |page, _, _, cx| {
                        page.sections.insert(id.clone(), !open);
                        cx.notify();
                    }));
                framed(style, cx)
                    .child(
                        Collapsible::new()
                            .w_full()
                            .gap_2()
                            .open(open)
                            .child(h_flex().child(toggle))
                            .content(v_flex().w_full().gap_4().pl_6().children(children)),
                    )
                    .into_any_element()
            }
            NodeKind::Divider(props) => {
                let label = text("label", &props.label);
                match props.direction {
                    Direction::Horizontal => {
                        let line = Separator::horizontal();
                        framed(style, cx).child(if label.is_empty() { line } else { line.label(label) }).into_any_element()
                    }
                    Direction::Vertical => div().h_6().child(Separator::vertical()).into_any_element(),
                }
            }
            NodeKind::Spacer(props) => match props.size {
                Some(size) => div().flex_none().size(rems(size.rems())).into_any_element(),
                None => div().flex_1().min_h_4().into_any_element(),
            },
            NodeKind::Heading(props) => {
                let plain = div().text_2xl().font_weight(FontWeight::SEMIBOLD);
                apply(plain, style, cx).child(said(text("text", &props.text))).into_any_element()
            }
            NodeKind::Label(props) => {
                apply(div().min_w_0(), style, cx).child(said(text("text", &props.text))).into_any_element()
            }
            NodeKind::TextView(props) => {
                let content = text("text", &props.text);
                let id = SharedString::from(format!("{element_id}-text"));
                let view = match props.format {
                    TextFormat::Markdown => TextView::markdown(id, content),
                    TextFormat::Html => TextView::html(id, content),
                };
                framed(style, cx).child(view.selectable(!self.is_building())).into_any_element()
            }
            NodeKind::Image(props) => {
                let (src, alt, caption) = (text("src", &props.src), text("alt", &props.alt), text("caption", &props.caption));
                let height = style.height.and_then(Height::rems);
                let picture = match self.picture(&src) {
                    Some(picture) => img(picture)
                        .w_full()
                        .map(|image| match height {
                            Some(height) => image.h(rems(height)),
                            None => image.max_h(rems(22.5)),
                        })
                        .rounded(cx.theme().radius)
                        .object_fit(match props.fit {
                            Fit::Cover => ObjectFit::Cover,
                            Fit::Contain => ObjectFit::Contain,
                        })
                        .into_any_element(),
                    None => h_flex()
                        .w_full()
                        .h(rems(height.unwrap_or(8.)))
                        .justify_center()
                        .rounded(cx.theme().radius)
                        .bg(cx.theme().muted)
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(said(if alt.is_empty() { "No image".into() } else { alt }))
                        .into_any_element(),
                };
                let mut frame = style.clone();
                frame.height = None;
                framed(&frame, cx)
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(picture)
                    .when(!caption.is_empty(), |figure| {
                        figure.child(div().text_sm().text_color(cx.theme().muted_foreground).child(said(caption)))
                    })
                    .into_any_element()
            }
            NodeKind::Icon(props) => apply(div(), style, cx).child(icon(&props.name)).into_any_element(),
            NodeKind::Badge(props) => {
                let count = drawn.and_then(|drawn| drawn.number).unwrap_or_default().max(0.) as usize;
                let badge = if props.dot { Badge::new().dot() } else { Badge::new().count(count) };
                h_flex().child(badge.child(h_flex().min_h_4().min_w_4().children(children))).into_any_element()
            }
            NodeKind::Tag(props) => {
                let tag = match props.tone {
                    Tone::Neutral => Tag::secondary(),
                    Tone::Info => Tag::info(),
                    Tone::Success => Tag::success(),
                    Tone::Warning => Tag::warning(),
                    Tone::Danger => Tag::danger(),
                };
                let tag = if props.outline { tag.outline() } else { tag };
                h_flex().child(tag.child(said(text("text", &props.text)))).into_any_element()
            }
            NodeKind::Marker(props) => {
                let marker = Marker::new().id(element_id).with_variant(match props.look {
                    MarkerLook::Plain => MarkerVariant::Plain,
                    MarkerLook::Separator => MarkerVariant::Separator,
                    MarkerLook::Border => MarkerVariant::Border,
                });
                let marker = if props.icon.is_empty() {
                    marker
                } else {
                    marker.icon(MarkerIcon::new().child(icon(&props.icon).small()))
                };
                framed(style, cx).child(marker.content(MarkerContent::new().text(text("text", &props.text)))).into_any_element()
            }
            NodeKind::Alert(props) => {
                let (title, message) = (text("title", &props.title), text("text", &props.text));
                let alert = Alert::new(element_id, message.clone()).with_variant(alert_variant(props.tone));
                let alert = if title.is_empty() { alert } else { alert.title(title) };
                framed(style, cx).child(alert).test_text(message).into_any_element()
            }
            NodeKind::Progress(props) => {
                let (value, label) = (percent(drawn.and_then(|drawn| drawn.number)), text("label", &props.label));
                framed(style, cx)
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .when(!label.is_empty(), |bar| {
                        bar.child(
                            h_flex()
                                .justify_between()
                                .text_sm()
                                .child(said(label.clone()))
                                .child(div().text_color(cx.theme().muted_foreground).child(format!("{value:.0}%"))),
                        )
                    })
                    .child(Progress::new(element_id).value(value).accessibility_label(label))
                    .into_any_element()
            }
            NodeKind::ProgressCircle(props) => {
                let (value, label) = (percent(drawn.and_then(|drawn| drawn.number)), text("label", &props.label));
                h_flex()
                    .gap_2()
                    .child(ProgressCircle::new(element_id).size_8().value(value).accessibility_label(label.clone()))
                    .child(v_flex().text_sm().child(format!("{value:.0}%")).when(!label.is_empty(), |text| {
                        text.child(div().text_xs().text_color(cx.theme().muted_foreground).child(said(label)))
                    }))
                    .into_any_element()
            }
            NodeKind::DescriptionList(props) => {
                let row = row.map(|(row, _)| row);
                let columns = if self.breakpoint == crate::Breakpoint::Compact { 1 } else { props.columns.unwrap_or(1).clamp(1, 4) };
                let mut list = DescriptionList::new().columns(usize::from(columns));
                for (index, item) in props.items.iter().enumerate() {
                    let label = self.text(&node.id, FieldKey("item_label", index as u16), &item.label, row);
                    let value = self.text(&node.id, FieldKey("item_value", index as u16), &item.value, row);
                    list = list.item(label, said(value).into_any_element(), 1);
                }
                framed(style, cx).child(list).into_any_element()
            }
            NodeKind::Stat(props) => {
                let (label, value, hint) =
                    (text("label", &props.label), text("value", &props.value), text("hint", &props.hint));
                let muted = cx.theme().muted_foreground;
                let card = v_flex()
                    .w_full()
                    .min_w_0()
                    .p_4()
                    .gap_1()
                    .rounded(cx.theme().radius_lg)
                    .border_1()
                    .border_color(cx.theme().border);
                apply(card, style, cx)
                    .child(
                        h_flex()
                            .justify_between()
                            .text_sm()
                            .text_color(muted)
                            .child(said(label))
                            .when(!props.icon.is_empty(), |line| line.child(icon(&props.icon).small())),
                    )
                    .child(div().text_2xl().font_weight(FontWeight::SEMIBOLD).truncate().child(said(value)))
                    .when(!hint.is_empty(), |card| {
                        card.child(div().text_xs().text_color(tone_color(props.tone, cx)).child(said(hint)))
                    })
                    .into_any_element()
            }
            NodeKind::Button(props) => {
                let key = RunKey { node: node.id.clone(), slot: ActionSlot::Click, row: row.map(|(row, _)| row.index) };
                let running = self.runner.read(cx).is_running(&key);
                let locked = props.on_click.as_ref().is_some_and(|action| action.runs_workflow()) && !self.can_run();
                let origin = match row {
                    Some((row, item)) => Origin::on_row(&node.id, ActionSlot::Click, row.index, item.clone()),
                    None => Origin::of(&node.id, ActionSlot::Click),
                };
                let button = styled_button(element_id, text("label", &props.label), &props.icon, props.look)
                    .loading(running)
                    .disabled(props.disabled || running || locked)
                    .on_click(cx.listener(move |page, _, window, cx| page.act(origin.clone(), window, cx)));
                let full = style.width.is_some();
                let mut frame = apply(v_flex().gap_1(), style, cx).items_start();
                if full {
                    frame = frame.items_stretch();
                }
                frame
                    .child(button)
                    .when(locked, |frame| {
                        frame.child(
                            div().text_xs().text_color(cx.theme().muted_foreground).child(said("Sign in to use this.".into())),
                        )
                    })
                    .into_any_element()
            }
            NodeKind::Form(props) => self.form(node, props, children, cx),
            NodeKind::Field(_) => {
                // Outside a form a field draws its own label.
                framed(style, cx)
                    .child(v_form().child(self.field(node, 1, children)))
                    .into_any_element()
            }
            NodeKind::DataTable(_) | NodeKind::List(_) => {
                let mut frame = StyleTokens { height: None, ..style.clone() };
                frame.gap = None;
                framed(&frame, cx).min_w_0().children(self.rows_element(&node.id)).into_any_element()
            }
            NodeKind::Repeater(props) => {
                if !self.is_building() {
                    return div().w_full().children(self.rows_element(&node.id)).into_any_element();
                }
                let columns = u16::from(props.columns.at(self.breakpoint));
                let gap = style.gap.map_or(1., crate::Space::rems);
                v_flex()
                    .w_full()
                    .gap_2()
                    .child(
                        div().w_full().grid().grid_cols(columns).gap(rems(gap)).child(v_flex().min_w_0().gap_2().children(children)),
                    )
                    .child(div().text_xs().text_color(cx.theme().muted_foreground).child("Repeats for every row"))
                    .into_any_element()
            }
            NodeKind::Widget(props) => framed(style, cx)
                .child(Alert::warning(element_id, format!("The widget “{}” is not installed.", props.name)))
                .into_any_element(),
            kind if kind.chart().is_some() => {
                let frame = StyleTokens { height: None, ..style.clone() };
                framed(&frame, cx).min_w_0().children(self.rows_element(&node.id)).into_any_element()
            }
            _ => self.loose_control(node, cx),
        }
    }

    /// The control of a node, with its form's value.
    fn control(&self, node: &Node, label: SharedString, cx: &mut Context<Self>) -> AnyElement {
        let (Some(props), Some(control)) = (node.kind.control(), self.controls.get(&node.id)) else {
            return div().text_sm().child("Form controls can’t repeat.").into_any_element();
        };
        let null = Value::Null;
        let form = self.index.get(&node.id).and_then(|info| self.forms.get(&info.form));
        let value = form.and_then(|form| form.values.get(props.name.as_str())).unwrap_or(&null);
        let placeholder = self.text(&node.id, FieldKey("placeholder", 0), &props.placeholder, None);
        let form_busy = self.index.get(&node.id).is_some_and(|info| self.runner.read(cx).is_busy(&info.form, None));
        let busy = form_busy || self.runner.read(cx).is_busy(&node.id, None);
        control.draw(&node.id, value, label, placeholder, busy, cx)
    }

    fn control_label(&self, node: &Node) -> SharedString {
        node.kind
            .control()
            .map(|props| self.text(&node.id, FieldKey("label", 0), &props.label, None))
            .unwrap_or_default()
    }

    fn problem(&self, node: &Node) -> Option<SharedString> {
        let form = self.forms.get(&self.index.get(&node.id)?.form)?;
        form.problems.get(&node.id).cloned()
    }

    /// A control that is not in a form: its label, the control and what is wrong with it.
    fn loose_control(&self, node: &Arc<Node>, cx: &mut Context<Self>) -> AnyElement {
        let label = self.control_label(node);
        let own_label = matches!(node.kind, NodeKind::Checkbox(_) | NodeKind::Switch(_));
        let control = self.control(node, label.clone(), cx);
        let problem = self.problem(node);
        framed(&node.style, cx)
            .flex()
            .flex_col()
            .gap_1p5()
            .when(!label.is_empty() && !own_label, |frame| {
                frame.child(div().text_sm().font_weight(FontWeight::MEDIUM).child(said(label)))
            })
            .child(control)
            .when_some(problem, |frame, problem| {
                frame.child(div().text_xs().text_color(cx.theme().danger).child(said(problem)))
            })
            .into_any_element()
    }

    /// A field of a form: what is inside a `Field` node, or a control on its own.
    fn field(&self, node: &Arc<Node>, span: usize, children: Vec<AnyElement>) -> gpui_kit::component::form::Field {
        let mut form_field = field();
        let control = match &node.kind {
            NodeKind::Field(_) => node.children.iter().find(|child| child.kind.control().is_some()),
            _ => Some(node).filter(|node| node.kind.control().is_some()),
        };
        let own_label = control.is_some_and(|node| matches!(node.kind, NodeKind::Checkbox(_) | NodeKind::Switch(_)));
        if let NodeKind::Field(props) = &node.kind {
            let label = self.text(&node.id, FieldKey("label", 0), &props.label, None);
            let description = self.text(&node.id, FieldKey("description", 0), &props.description, None);
            if !label.is_empty() {
                form_field = form_field.label(label);
            }
            if !description.is_empty() {
                form_field = form_field.description(description);
            }
        } else if let Some(control) = control.filter(|_| !own_label) {
            let label = self.control_label(control);
            if !label.is_empty() {
                form_field = form_field.label(label);
            }
        }
        if let Some(control) = control {
            form_field = form_field.required(control.kind.control().is_some_and(|props| props.required));
            if let Some(problem) = self.problem(control) {
                form_field = form_field.error(problem);
            }
        }
        form_field.col_span(span as u16).children(children)
    }

    fn form(&self, node: &Arc<Node>, props: &FormProps, children: Vec<AnyElement>, cx: &mut Context<Self>) -> AnyElement {
        let compact = self.breakpoint == crate::Breakpoint::Compact;
        let columns = if compact { 1 } else { usize::from(props.columns.unwrap_or(1).clamp(1, 4)) };
        let shown = node.children.iter().filter(|child| self.is_shown(child, None));
        let mut form = v_form().columns(columns);
        for (child, element) in shown.zip(children) {
            let (wide, element) = match &child.kind {
                NodeKind::Field(field) if !self.is_building() => {
                    let inside = child
                        .children
                        .iter()
                        .map(|inner| match inner.kind.control() {
                            // The field shows the label, so the control only needs its name.
                            Some(control) if !matches!(inner.kind, NodeKind::Checkbox(_) | NodeKind::Switch(_)) => {
                                let own = self.control_label(inner);
                                let label = if control.label.is_empty() {
                                    self.text(&child.id, FieldKey("label", 0), &field.label, None)
                                } else {
                                    own
                                };
                                self.control(inner, label, cx)
                            }
                            Some(_) => self.control(inner, self.control_label(inner), cx),
                            None => element_placeholder(),
                        })
                        .collect::<Vec<_>>();
                    let only_controls = child.children.iter().all(|inner| inner.kind.control().is_some());
                    (field.wide, if only_controls { inside } else { vec![element] })
                }
                kind if kind.control().is_some() && !self.is_building() => {
                    (false, vec![self.control(child, self.control_label(child), cx)])
                }
                _ => (true, vec![element]),
            };
            // More columns than the form has would make the grid add them, and squeeze every field.
            let span = if wide { columns } else { 1 };
            form = form.child(if self.is_building() {
                field().col_span(span as u16).children(element)
            } else {
                self.field(child, span, element)
            });
        }
        let key = RunKey { node: node.id.clone(), slot: ActionSlot::Submit, row: None };
        let running = self.runner.read(cx).is_running(&key);
        let locked = props.on_submit.as_ref().is_some_and(|action| action.runs_workflow()) && !self.can_run();
        let label = self.text(&node.id, FieldKey("submit", 0), &props.submit, None);
        let origin = Origin::of(&node.id, ActionSlot::Submit);
        let submit = Button::new(SharedString::from(format!("{}-submit", node.id)))
            .primary()
            .label(if label.is_empty() { "Submit".into() } else { label })
            .loading(running)
            .disabled(running || locked)
            .on_click(cx.listener(move |page, _, window, cx| page.act(origin.clone(), window, cx)));
        apply(v_flex().id(SharedString::from(node.id.to_shared())).w_full().gap_4(), &node.style, cx)
            .child(form)
            .child(
                h_flex()
                    .gap_3()
                    .child(submit)
                    .when(locked, |row| {
                        row.child(
                            div().text_xs().text_color(cx.theme().muted_foreground).child(said("Sign in to use this.".into())),
                        )
                    }),
            )
            .into_any_element()
    }
}

fn element_placeholder() -> AnyElement {
    div().into_any_element()
}

fn percent(number: Option<f64>) -> f32 {
    number.unwrap_or_default().clamp(0., 100.) as f32
}

/// A full-width frame with a node's tokens, for components that keep their own look inside it.
fn framed(style: &StyleTokens, cx: &gpui_kit::App) -> gpui_kit::Div {
    apply(div().w_full().min_w_0(), style, cx)
}

