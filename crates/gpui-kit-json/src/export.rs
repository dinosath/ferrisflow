//! Writes a page as Rust source that uses GPUI Kit.
//!
//! A page that only lays things out becomes a `RenderOnce` element. One with controls, tables or
//! actions becomes a view: an entity that keeps their state, with a host trait for the workflows it
//! runs. What the page reads from data sources becomes plain fields to fill in.

use crate::binding::{Filter, Part, Scope};
use crate::{
    ActionItem, ActionRef, BoxLook, Breakpoint, ButtonLook, ChartColor, ChartProps, ColumnFormat, ControlProps, Curve,
    Direction, Effect, Fit, Height, Items, Justify, Mapping, MarkerLook, Node, NodeId, NodeKind, OverlayKind, PageDocument,
    Rounded, Space, StyleTokens, TabsLook, Template, Text, TextAlign, TextFormat, TextSize, Tone, Weight, Width,
};
use crate::{Binding, ColorRole};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt::Write as _;

/// The page as one Rust source file.
pub fn rust(page: &PageDocument) -> String {
    let mut out = Exporter::new(page);
    for overlay in &page.overlays {
        let name = out.unique(&format!("{}_content", overlay.id));
        out.overlay_names.insert(overlay.id.clone(), name);
    }
    let body = out.node(&page.root, &Around::default());
    let overlays: Vec<(String, Code)> = page
        .overlays
        .iter()
        .map(|overlay| {
            let around = Around { overlay: Some(overlay.id.clone()), ..Around::default() };
            (out.overlay_names[&overlay.id].clone(), out.node(&overlay.root, &around))
        })
        .collect();
    out.finish(page, body, &overlays)
}

/// An expression: something, and the calls chained on it.
#[derive(Clone, Default)]
struct Code {
    head: String,
    calls: Vec<String>,
}

/// The width a line may have before a chain is broken up.
const LINE: usize = 100;

impl Code {
    fn new(head: impl Into<String>) -> Self {
        Self { head: head.into(), calls: Vec::new() }
    }

    fn call(mut self, call: impl Into<String>) -> Self {
        self.calls.push(call.into());
        self
    }

    fn call_if(self, when: bool, call: impl Into<String>) -> Self {
        if when { self.call(call) } else { self }
    }

    fn child(self, child: &Code) -> Self {
        let argument = child.text();
        self.call(if argument.contains('\n') {
            format!("child(\n{},\n)", indent(&argument))
        } else {
            format!("child({argument})")
        })
    }

    fn with_children(self, children: &[Code]) -> Self {
        children.iter().fold(self, Self::child)
    }

    fn text(&self) -> String {
        let one_line: String =
            std::iter::once(self.head.clone()).chain(self.calls.iter().map(|call| format!(".{call}"))).collect();
        if self.calls.is_empty() || (!one_line.contains('\n') && one_line.len() <= LINE && self.calls.len() < 5) {
            return one_line;
        }
        let mut text = self.head.clone();
        for call in &self.calls {
            // Calls on something that ends a block follow it on its line.
            if self.head.contains('\n') {
                let _ = write!(text, ".{call}");
                continue;
            }
            text.push('\n');
            text.push_str(&indent(&format!(".{call}")));
        }
        text
    }
}

fn indent(text: &str) -> String {
    text.lines()
        .map(|line| if line.is_empty() { String::new() } else { format!("    {line}") })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Text for a comment, which must not run on to the next line.
fn one_line(text: &str) -> String {
    text.split(char::is_control).collect::<Vec<_>>().join(" ")
}

fn literal(text: &str) -> String {
    format!("{text:?}")
}

/// A Rust number with a decimal point.
fn float(number: f64) -> String {
    format!("{number:?}")
}

/// `Add book` as `add_book`, safe to use as a name.
fn snake(text: &str) -> String {
    let mut name = String::new();
    for c in text.chars() {
        if c.is_ascii_alphanumeric() {
            name.push(c.to_ascii_lowercase());
        } else if !name.ends_with('_') && !name.is_empty() {
            name.push('_');
        }
    }
    let name = name.trim_end_matches('_').to_owned();
    const TAKEN: &[&str] = &[
        "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern", "false", "fn", "for",
        "gen", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return", "self", "static",
        "struct", "super", "trait", "true", "type", "unsafe", "use", "where", "while", "yield", "box", "do", "final",
        "macro", "override", "priv", "try", "typeof", "unsized", "virtual", "abstract", "become", "host", "data", "new",
        "render",
    ];
    match name.chars().next() {
        None => "value".into(),
        Some(first) if first.is_ascii_digit() => format!("n_{name}"),
        _ if TAKEN.contains(&name.as_str()) => format!("{name}_"),
        _ => name,
    }
}

/// `add_book` as `AddBook`.
fn pascal(text: &str) -> String {
    snake(text)
        .split('_')
        .filter(|part| !part.is_empty())
        .map(|part| part[..1].to_ascii_uppercase() + &part[1..])
        .collect()
}

/// What is around the node being written.
#[derive(Clone, Default)]
struct Around {
    /// The rows a repeated node reads its `item` from.
    rows: Option<String>,
    overlay: Option<Text>,
}

/// A row type: the fields its views read, and whether each is a number.
#[derive(Default)]
struct RowType {
    name: String,
    fields: BTreeMap<String, bool>,
}

struct Field {
    name: String,
    kind: String,
    /// How it starts. It may use `window` and `cx`.
    start: Code,
}

struct Exporter {
    name: String,
    /// Module to names.
    uses: BTreeMap<&'static str, BTreeSet<&'static str>>,
    stateful: bool,
    names: HashSet<String>,
    fields: Vec<Field>,
    /// What the page shows from its data: field to type.
    data: BTreeMap<String, String>,
    rows: BTreeMap<String, RowType>,
    constants: Vec<String>,
    /// Items next to the view, such as the delegate of a table.
    items: Vec<String>,
    methods: Vec<String>,
    overlay_names: BTreeMap<Text, String>,
    overlay_kinds: BTreeMap<Text, (OverlayKind, Template)>,
    /// Form control name to the expression that reads it as text.
    form_values: BTreeMap<String, String>,
    uses_host: bool,
    uses_cx: bool,
}

const KIT: &str = "gpui_kit";
const COMPONENT: &str = "gpui_kit::component";

impl Exporter {
    fn new(page: &PageDocument) -> Self {
        let mut stateful = !page.overlays.is_empty();
        page.walk(&mut |node| {
            let retained = node.kind.is_stateful() && !matches!(node.kind, NodeKind::Repeater(_)) && node.kind.chart().is_none();
            stateful |= retained || !node.kind.actions().is_empty();
        });
        let name = pascal(&page.name);
        let name = if name == "Value" || name.starts_with("N_") { "Page".to_owned() } else { name };
        Self {
            name,
            uses: BTreeMap::new(),
            stateful,
            names: HashSet::new(),
            fields: Vec::new(),
            data: BTreeMap::new(),
            rows: BTreeMap::new(),
            constants: Vec::new(),
            items: Vec::new(),
            methods: Vec::new(),
            overlay_names: BTreeMap::new(),
            overlay_kinds: page
                .overlays
                .iter()
                .map(|overlay| (overlay.id.clone(), (overlay.kind, overlay.title.clone())))
                .collect(),
            form_values: BTreeMap::new(),
            uses_host: false,
            uses_cx: false,
        }
    }

    fn needs(&mut self, module: &'static str, names: &[&'static str]) {
        self.uses.entry(module).or_default().extend(names);
    }

    fn unique(&mut self, wanted: &str) -> String {
        let base = snake(wanted);
        let name = (1..)
            .map(|number| if number == 1 { base.clone() } else { format!("{base}_{number}") })
            .find(|name| !self.names.contains(name))
            .unwrap_or_else(|| base.clone());
        self.names.insert(name.clone());
        name
    }

    // Values.

    fn data_field(&mut self, name: String, kind: &str) -> String {
        self.data.entry(name.clone()).or_insert_with(|| kind.to_owned());
        if self.stateful { format!("self.data.{name}") } else { format!("self.{name}") }
    }

    /// The name of the field that holds what an expression reads.
    fn binding_name(binding: &Binding) -> String {
        let mut parts: Vec<String> = binding.path().iter().map(|part| part.to_string()).collect();
        if binding.scope() != Scope::Data {
            parts.insert(0, binding.scope().name().to_owned());
        }
        match &binding.filter {
            Some(Filter::Count) => parts.push("count".into()),
            Some(Filter::Sum(field)) => parts.push(format!("{field}_total")),
            _ => {}
        }
        snake(&parts.join("_"))
    }

    /// An expression of type `SharedString`.
    fn bound(&mut self, binding: &Binding, around: &Around) -> String {
        self.needs(KIT, &["SharedString"]);
        if let (Scope::Item, Some(rows)) = (binding.scope(), &around.rows) {
            let field = snake(&binding.path().iter().map(|part| part.as_str()).collect::<Vec<_>>().join("_"));
            let number = *self.rows.entry(rows.clone()).or_default().fields.entry(field.clone()).or_insert(false);
            return if number { format!("SharedString::from(item.{field}.to_string())") } else { format!("item.{field}.clone()") };
        }
        if binding.scope() == Scope::Form
            && let Some(read) = binding.path().first().and_then(|name| self.form_values.get(name.as_str())) {
                self.uses_cx |= read.contains("(cx)");
                return read.clone();
            }
        format!("{}.clone()", self.data_field(Self::binding_name(binding), "SharedString"))
    }

    /// Something that converts into a `SharedString`.
    fn said(&mut self, template: &Template, around: &Around) -> String {
        if !template.is_bound() {
            return literal(template.source());
        }
        if let [Part::Bound(binding)] = &*template.parts {
            return self.bound(binding, around);
        }
        let (mut pattern, mut values) = (String::new(), Vec::new());
        for part in template.parts.iter() {
            match part {
                Part::Literal(text) => {
                    let quoted = literal(&text.replace('{', "{{").replace('}', "}}"));
                    pattern.push_str(&quoted[1..quoted.len() - 1]);
                }
                Part::Bound(binding) => {
                    pattern.push_str("{}");
                    let value = self.bound(binding, around);
                    values.push(value.strip_suffix(".clone()").map(str::to_owned).unwrap_or(value));
                }
            }
        }
        format!("format!(\"{pattern}\", {})", values.join(", "))
    }

    /// Text that is a `SharedString` already, for places that take nothing else.
    fn shared(&mut self, template: &Template, around: &Around) -> String {
        self.needs(KIT, &["SharedString"]);
        let said = self.said(template, around);
        match template.is_bound() {
            true if !said.starts_with("format!") => said,
            _ => format!("SharedString::from({said})"),
        }
    }

    fn number(&mut self, mapping: &Mapping, around: &Around) -> String {
        match mapping {
            Mapping::Literal(value) => float(crate::binding::number_of(value).unwrap_or_default()),
            Mapping::Template(template) => match template.bindings().next() {
                Some(binding) if binding.scope() == Scope::Item && around.rows.is_some() => {
                    let read = self.bound(binding, around);
                    format!("{read}.parse().unwrap_or_default()")
                }
                Some(binding) => self.data_field(Self::binding_name(binding), "f32"),
                None => "0.0".into(),
            },
            _ => "0.0".into(),
        }
    }

    /// The row type of a binding, and the expression that reads its rows.
    fn rows_of(&mut self, binding: Option<&Binding>) -> Option<(String, String)> {
        let binding = binding?;
        let field = Self::binding_name(binding);
        let row = self.rows.entry(field.clone()).or_default();
        if row.name.is_empty() {
            row.name = format!("{}Row", pascal(&field));
        }
        let kind = format!("Vec<{}>", row.name);
        Some((field.clone(), self.data_field(field, &kind)))
    }

    fn row_field(&mut self, rows: &str, path: &str, number: bool) -> String {
        let field = snake(&path.replace('.', "_"));
        let known = self.rows.entry(rows.to_owned()).or_default().fields.entry(field.clone()).or_insert(number);
        *known |= number;
        field
    }

    // Looks.

    fn color(&mut self, role: ColorRole) -> String {
        self.needs(COMPONENT, &["ActiveTheme as _"]);
        self.uses_cx = true;
        format!("cx.theme().{}", role.name())
    }

    fn styled(&mut self, code: Code, style: &StyleTokens) -> Code {
        let spaced = |name: &str, space: Option<Space>| space.map(|space| format!("{name}_{}()", space.step()));
        let mut code = code;
        for call in [spaced("gap", style.gap), spaced("p", style.p), spaced("px", style.px), spaced("py", style.py)] {
            code.calls.extend(call);
        }
        code.calls.extend(match style.width {
            None => None,
            Some(Width::Auto) => Some("w_auto()".to_owned()),
            Some(Width::Full) => Some("w_full()".into()),
            Some(Width::Half) => Some("w_1_2()".into()),
            Some(Width::Third) => Some("w_1_3()".into()),
            Some(Width::TwoThirds) => Some("w_2_3()".into()),
            Some(Width::Quarter) => Some("w_1_4()".into()),
            Some(width) => width.rems().map(|size| {
                self.needs(KIT, &["rems"]);
                format!("w(rems({}))", float(f64::from(size)))
            }),
        });
        code.calls.extend(match style.height {
            None | Some(Height::Auto) => None,
            Some(Height::Full) => Some("h_full()".to_owned()),
            Some(height) => height.rems().map(|size| {
                self.needs(KIT, &["rems"]);
                format!("h(rems({}))", float(f64::from(size)))
            }),
        });
        code = code.call_if(style.flex_1, "flex_1()").call_if(style.wrap, "flex_wrap()");
        code.calls.extend(style.items.map(|items| {
            match items {
                Items::Start => "items_start()",
                Items::Center => "items_center()",
                Items::End => "items_end()",
                Items::Stretch => "items_stretch()",
            }
            .to_owned()
        }));
        code.calls.extend(style.justify.map(|justify| {
            match justify {
                Justify::Start => "justify_start()",
                Justify::Center => "justify_center()",
                Justify::End => "justify_end()",
                Justify::Between => "justify_between()",
            }
            .to_owned()
        }));
        code.calls.extend(style.text.map(|size: TextSize| format!("{}()", size.name())));
        code.calls.extend(style.weight.map(|weight| {
            self.needs(KIT, &["FontWeight"]);
            let name = match weight {
                Weight::Normal => "NORMAL",
                Weight::Medium => "MEDIUM",
                Weight::Semibold => "SEMIBOLD",
                Weight::Bold => "BOLD",
            };
            format!("font_weight(FontWeight::{name})")
        }));
        code.calls.extend(style.align.map(|align| format!("text_{}()", align.name())));
        if let Some(role) = style.color {
            code = code.call(format!("text_color({})", self.color(role)));
        }
        if let Some(role) = style.background {
            code = code.call(format!("bg({})", self.color(role)));
        }
        if style.border {
            code = code.call("border_1()").call(format!("border_color({})", self.color(ColorRole::Border)));
        }
        code.calls.extend(style.rounded.map(|rounded| match rounded {
            Rounded::None => "rounded_none()".to_owned(),
            rounded => format!("{}()", rounded.name()),
        }));
        code
    }

    fn div(&mut self) -> Code {
        self.needs(KIT, &["div"]);
        Code::new("div()")
    }

    fn column(&mut self) -> Code {
        self.needs(COMPONENT, &["v_flex"]);
        Code::new("v_flex()")
    }

    fn row(&mut self) -> Code {
        self.needs(COMPONENT, &["h_flex"]);
        Code::new("h_flex()")
    }

    /// A frame with the node's tokens around a component. Left out when there are none.
    fn framed(&mut self, component: Code, style: &StyleTokens) -> Code {
        if style.is_empty() || *style == (StyleTokens { hide_on: style.hide_on.clone(), ..StyleTokens::default() }) {
            return component;
        }
        let frame = self.div().call("w_full()");
        self.styled(frame, style).child(&component)
    }

    fn icon(&mut self, name: &str) -> String {
        self.needs(COMPONENT, &["Icon"]);
        format!("Icon::empty().path({})", literal(&format!("icons/{name}.svg")))
    }

    fn muted(&mut self, code: Code) -> Code {
        let color = self.color(ColorRole::MutedForeground);
        code.call(format!("text_color({color})"))
    }

    // Nodes.

    fn children(&mut self, node: &Node, around: &Around) -> Vec<Code> {
        node.children.iter().filter(|child| !child.hidden).map(|child| self.node(child, around)).collect()
    }

    fn node(&mut self, node: &Node, around: &Around) -> Code {
        let mut code = self.component(node, around);
        if let Some(condition) = &node.visible_when {
            self.needs(KIT, &["prelude::FluentBuilder as _"]);
            let shown = if condition.value.scope() == Scope::Item && around.rows.is_some() {
                let read = self.bound(&condition.value, around);
                let read = read.strip_suffix(".clone()").unwrap_or(&read).to_owned();
                match &condition.equals {
                    Some(value) => {
                        format!("{read} {} {}", if condition.not { "!=" } else { "==" }, literal(&crate::binding::display(value)))
                    }
                    None => format!("{}{read}.is_empty()", if condition.not { "" } else { "!" }),
                }
            } else {
                self.data_field(snake(&format!("show_{}", node.id)), "bool")
            };
            let inner = code.text();
            let inner = if inner.contains('\n') { format!("\n{},\n", indent(&inner)) } else { inner };
            code = self.div().call(format!("when({shown}, |frame| frame.child({inner}))"));
        }
        if !node.style.hide_on.is_empty() {
            let sizes: Vec<&str> = node.style.hide_on.iter().copied().map(Breakpoint::name).collect();
            code.head = format!("/* Hidden on {} pages. */ {}", sizes.join(" and "), code.head);
        }
        code
    }

    fn component(&mut self, node: &Node, around: &Around) -> Code {
        let style = &node.style;
        let id = literal(node.id.as_str());
        let children = self.children(node, &self.inner(node, around));
        match &node.kind {
            NodeKind::VFlex(_) | NodeKind::Slot(_) => {
                let column = self.column().call_if(style.width.is_none(), "w_full()");
                self.styled(column, style).with_children(&children)
            }
            NodeKind::HFlex(_) => {
                let row = self.row().call_if(style.width.is_none(), "w_full()");
                self.styled(row, style).with_children(&children)
            }
            NodeKind::Grid(props) => {
                let grid = self.div().call("w_full()").call("grid()").call(format!("grid_cols({})", props.columns.expanded));
                self.styled(grid, style).with_children(&children)
            }
            NodeKind::GroupBox(props) => {
                self.needs("gpui_kit::component::group_box", &["GroupBox"]);
                let mut group = Code::new("GroupBox::new()").call(format!("id({id})"));
                if props.look != BoxLook::Normal {
                    self.needs("gpui_kit::component::group_box", &["GroupBoxVariants as _"]);
                    group = group.call(if props.look == BoxLook::Outline { "outline()" } else { "fill()" });
                }
                if !props.title.is_empty() {
                    let title = self.said(&props.title, around);
                    group = group.call(format!("title({title})"));
                }
                let inside = StyleTokens { gap: style.gap.or(Space::new(4)), ..Default::default() };
                let column = self.column().call("w_full()");
                let column = self.styled(column, &inside).with_children(&children);
                self.framed(group.child(&column), &StyleTokens { gap: None, ..style.clone() })
            }
            NodeKind::Tabs(props) => self.tabs(node, props.look, children, around),
            NodeKind::Tab(_) | NodeKind::AccordionItem(_) => {
                let column = self.column().call("w_full()").call_if(style.gap.is_none(), "gap_4()");
                self.styled(column, style).with_children(&children)
            }
            NodeKind::Resizable(props) => {
                let maker = if props.direction == Direction::Horizontal { "h_resizable" } else { "v_resizable" };
                self.needs("gpui_kit::component::resizable", &[maker, "resizable_panel"]);
                let group = children
                    .iter()
                    .fold(Code::new(format!("{maker}({id})")), |group, pane| group.child(&Code::new("resizable_panel()").child(pane)));
                let height = style.height.or(Some(Height::Md));
                self.framed(group, &StyleTokens { height, ..style.clone() })
            }
            NodeKind::Accordion(_) => {
                self.needs("gpui_kit::component::accordion", &["Accordion"]);
                let mut accordion = Code::new(format!("Accordion::new({id})")).call("multiple(true)");
                for (section, content) in node.children.iter().filter(|child| !child.hidden).zip(children) {
                    let NodeKind::AccordionItem(props) = &section.kind else { continue };
                    let title = self.said(&props.title, around);
                    let item = Code::new("item").call(format!("title({title})")).call_if(props.open, "open(true)").child(&content);
                    accordion = accordion.call(format!("item(|item| {})", block(&item.text())));
                }
                self.framed(accordion, style)
            }
            NodeKind::Collapsible(props) => {
                self.needs("gpui_kit::component::collapsible", &["Collapsible"]);
                self.needs("gpui_kit::component::button", &["Button", "ButtonVariants as _"]);
                self.uses_cx = true;
                let open = self.unique(&format!("{}_open", node.id));
                self.fields.push(Field { name: open.clone(), kind: "bool".into(), start: Code::new(props.open.to_string()) });
                let title = self.said(&props.title, around);
                let toggle = Code::new(format!("Button::new({})", literal(&format!("{}-toggle", node.id))))
                    .call("ghost()")
                    .call(format!("label({title})"))
                    .call(format!("on_click(cx.listener(|this, _, _, cx| {{\n    this.{open} = !this.{open};\n    cx.notify();\n}}))"));
                let content = self.column().call("w_full()").call("gap_4()").with_children(&children).text();
                let content = if content.contains('\n') { format!("content(\n{},\n)", indent(&content)) } else { format!("content({content})") };
                let collapsible =
                    Code::new("Collapsible::new()").call(format!("open(self.{open})")).child(&toggle).call(content);
                self.framed(collapsible, style)
            }
            NodeKind::Divider(props) => {
                self.needs("gpui_kit::component::separator", &["Separator"]);
                if props.direction == Direction::Vertical {
                    return self.div().call("h_6()").child(&Code::new("Separator::vertical()"));
                }
                let mut line = Code::new("Separator::horizontal()");
                if !props.label.is_empty() {
                    let label = self.said(&props.label, around);
                    line = line.call(format!("label({label})"));
                }
                self.framed(line, style)
            }
            NodeKind::Spacer(props) => match props.size {
                Some(size) => self.div().call("flex_none()").call(format!("size_{}()", size.step())),
                None => self.div().call("flex_1()").call("min_h_4()"),
            },
            NodeKind::Heading(props) => {
                let base = StyleTokens {
                    text: style.text.or(Some(TextSize::Xl2)),
                    weight: style.weight.or(Some(Weight::Semibold)),
                    ..style.clone()
                };
                let text = self.said(&props.text, around);
                let heading = self.div();
                self.styled(heading, &base).call(format!("child({text})"))
            }
            NodeKind::Label(props) => {
                let text = self.said(&props.text, around);
                let label = self.div();
                self.styled(label, style).call(format!("child({text})"))
            }
            NodeKind::TextView(props) => {
                self.needs("gpui_kit::component::text", &["TextView"]);
                let text = self.shared(&props.text, around);
                let format = if props.format == TextFormat::Html { "html" } else { "markdown" };
                self.framed(Code::new(format!("TextView::{format}({id}, {text})")).call("selectable(true)"), style)
            }
            NodeKind::Image(props) => {
                self.needs(KIT, &["img", "ObjectFit", "StyledImage as _"]);
                let src = self.shared(&props.src, around);
                let fit = if props.fit == Fit::Contain { "Contain" } else { "Cover" };
                let mut image = Code::new(format!("img({src})")).call("w_full()");
                image = self.styled(image, &StyleTokens { height: style.height, rounded: style.rounded, ..Default::default() });
                image = image.call(format!("object_fit(ObjectFit::{fit})"));
                if props.caption.is_empty() {
                    return self.framed(image, &StyleTokens { height: None, rounded: None, ..style.clone() });
                }
                let caption = self.said(&props.caption, around);
                let text = self.div().call("text_sm()");
                let text = self.muted(text).call(format!("child({caption})"));
                let figure = self.column().call("w_full()").call("gap_1()").child(&image).child(&text);
                self.framed(figure, &StyleTokens { height: None, rounded: None, ..style.clone() })
            }
            NodeKind::Icon(props) => {
                let icon = Code::new(self.icon(&props.name));
                self.framed(icon, style)
            }
            NodeKind::Badge(props) => {
                self.needs("gpui_kit::component::badge", &["Badge"]);
                let badge = if props.dot {
                    Code::new("Badge::new()").call("dot()")
                } else {
                    let count = self.number(&props.count, around);
                    Code::new("Badge::new()").call(format!("count({count} as usize)"))
                };
                let inside = self.row().call("min_h_4()").call("min_w_4()").with_children(&children);
                self.row().child(&badge.child(&inside))
            }
            NodeKind::Tag(props) => {
                self.needs("gpui_kit::component::tag", &["Tag"]);
                let tone = match props.tone {
                    Tone::Neutral => "secondary",
                    tone => tone.name(),
                };
                let text = self.said(&props.text, around);
                let tag = Code::new(format!("Tag::{tone}()")).call_if(props.outline, "outline()").call(format!("child({text})"));
                self.row().child(&tag)
            }
            NodeKind::Marker(props) => {
                self.needs("gpui_kit::component::marker", &["Marker", "MarkerContent", "MarkerVariant"]);
                let look = match props.look {
                    MarkerLook::Plain => "Plain",
                    MarkerLook::Separator => "Separator",
                    MarkerLook::Border => "Border",
                };
                let text = self.shared(&props.text, around);
                let mut marker =
                    Code::new("Marker::new()").call(format!("id({id})")).call(format!("with_variant(MarkerVariant::{look})"));
                if !props.icon.is_empty() {
                    self.needs("gpui_kit::component::marker", &["MarkerIcon"]);
                    let icon = self.icon(&props.icon);
                    marker = marker.call(format!("icon(MarkerIcon::new().child({icon}))"));
                }
                self.framed(marker.call(format!("content(MarkerContent::new().text({text}))")), style)
            }
            NodeKind::Alert(props) => {
                self.needs("gpui_kit::component::alert", &["Alert", "AlertVariant"]);
                let variant = match props.tone {
                    Tone::Neutral => "Default",
                    Tone::Info => "Info",
                    Tone::Success => "Success",
                    Tone::Warning => "Warning",
                    Tone::Danger => "Error",
                };
                let text = self.said(&props.text, around);
                let mut alert =
                    Code::new(format!("Alert::new({id}, {text})")).call(format!("with_variant(AlertVariant::{variant})"));
                if !props.title.is_empty() {
                    let title = self.said(&props.title, around);
                    alert = alert.call(format!("title({title})"));
                }
                self.framed(alert, style)
            }
            NodeKind::Progress(props) => {
                self.needs("gpui_kit::component::progress", &["Progress"]);
                let value = self.number(&props.value, around);
                let mut bar = Code::new(format!("Progress::new({id})")).call(format!("value({value})"));
                if props.label.is_empty() {
                    return self.framed(bar, style);
                }
                let label = self.said(&props.label, around);
                bar = bar.call(format!("accessibility_label({label})"));
                let text = self.div().call("text_sm()").call(format!("child({label})"));
                let column = self.column().call("w_full()").call("gap_1p5()").child(&text).child(&bar);
                self.framed(column, style)
            }
            NodeKind::ProgressCircle(props) => {
                self.needs("gpui_kit::component::progress", &["ProgressCircle"]);
                let value = self.number(&props.value, around);
                let mut row = self
                    .row()
                    .call("gap_2()")
                    .child(&Code::new(format!("ProgressCircle::new({id})")).call("size_8()").call(format!("value({value})")));
                if !props.label.is_empty() {
                    let label = self.said(&props.label, around);
                    row = row.child(&self.div().call("text_sm()").call(format!("child({label})")));
                }
                row
            }
            NodeKind::DescriptionList(props) => {
                self.needs("gpui_kit::component::description_list", &["DescriptionList"]);
                let mut list = Code::new("DescriptionList::new()").call(format!("columns({})", props.columns.unwrap_or(1).clamp(1, 4)));
                for item in &props.items {
                    let (label, value) = (self.said(&item.label, around), self.shared(&item.value, around));
                    list = list.call(format!("item({label}, {value}, 1)"));
                }
                self.framed(list, style)
            }
            NodeKind::Stat(props) => {
                let base = StyleTokens {
                    p: style.p.or(Space::new(4)),
                    gap: style.gap.or(Space::new(1)),
                    border: true,
                    rounded: style.rounded.or(Some(Rounded::Lg)),
                    ..style.clone()
                };
                let (label, value) = (self.said(&props.label, around), self.said(&props.value, around));
                let title = self.div().call("text_sm()");
                let title = self.muted(title).call(format!("child({label})"));
                self.needs(KIT, &["FontWeight"]);
                let number = self
                    .div()
                    .call("text_2xl()")
                    .call("font_weight(FontWeight::SEMIBOLD)")
                    .call(format!("child({value})"));
                let card = self.column().call_if(style.width.is_none(), "w_full()");
                let mut card = self.styled(card, &base).child(&title).child(&number);
                if !props.hint.is_empty() {
                    let hint = self.said(&props.hint, around);
                    let role = match props.tone {
                        Tone::Neutral => ColorRole::MutedForeground,
                        Tone::Info => ColorRole::Info,
                        Tone::Success => ColorRole::Success,
                        Tone::Warning => ColorRole::Warning,
                        Tone::Danger => ColorRole::Danger,
                    };
                    let color = self.color(role);
                    card = card.child(&self.div().call("text_xs()").call(format!("text_color({color})")).call(format!("child({hint})")));
                }
                card
            }
            NodeKind::Button(props) => {
                let button = self.button(&node.id, &props.label, &props.icon, props.look, around);
                let button = button.call_if(props.disabled, "disabled(true)");
                if props.disabled {
                    self.needs(COMPONENT, &["Disableable as _"]);
                }
                let button = self.clicked(button, &node.id.to_string(), props.on_click.as_ref(), around);
                if style.is_empty() { button } else { self.framed(button, style) }
            }
            NodeKind::DataTable(props) => self.table(node, props, around),
            NodeKind::List(props) => {
                let Some((rows, read)) = self.rows_of(props.rows.as_ref()) else {
                    return self.missing("Choose the data to show.");
                };
                self.needs(KIT, &["uniform_list"]);
                let inside = Around { rows: Some(rows), ..around.clone() };
                let title = self.shared(&props.title, &inside);
                let mut line = self.div().call("p_2()").call("truncate()").call(format!("child({title})"));
                if !props.description.is_empty() {
                    let detail = self.shared(&props.description, &inside);
                    let text = self.div().call("text_xs()").call(format!("child({detail})"));
                    line = self.column().call("p_2()").child(&self.div().call(format!("child({title})"))).child(&text);
                }
                let lines = format!(
                    "uniform_list({id}, rows.len(), move |range, _, _| {{\n    \
                     rows[range].iter().map(|item| {}).collect::<Vec<_>>()\n}})\n.h_full()",
                    block(&line.text())
                );
                let list = Code::new(format!("{{\n{}\n}}", indent(&format!("let rows = {read}.clone();\n{lines}"))));
                let height = style.height.or(Some(Height::Md));
                self.framed(list, &StyleTokens { height, ..style.clone() })
            }
            NodeKind::Repeater(props) => {
                let Some((_, read)) = self.rows_of(props.rows.as_ref()) else {
                    return self.missing("Choose the data to repeat over.");
                };
                let card = self.column().call("min_w_0()").call("gap_2()").with_children(&children);
                let grid = self
                    .div()
                    .call("w_full()")
                    .call("grid()")
                    .call(format!("grid_cols({})", props.columns.expanded))
                    .call_if(style.gap.is_none(), "gap_4()");
                let card = card.text();
                let each = if card.contains("{index}") { "iter().enumerate().map(|(index, item)|" } else { "iter().map(|item|" };
                self.styled(grid, style).call(format!("children({read}.{each} {}))", block(&card)))
            }
            NodeKind::Form(props) => {
                self.needs("gpui_kit::component::form", &["v_form"]);
                let columns = props.columns.unwrap_or(1).clamp(1, 4);
                let mut form = Code::new("v_form()").call(format!("columns({columns})"));
                for (child, content) in node.children.iter().filter(|child| !child.hidden).zip(children) {
                    self.needs("gpui_kit::component::form", &["field"]);
                    let mut field = Code::new("field()");
                    let required = |control: Option<&ControlProps>| control.is_some_and(|control| control.required);
                    match &child.kind {
                        NodeKind::Field(settings) => {
                            let label = self.said(&settings.label, around);
                            field = field.call(format!("label({label})"));
                            if !settings.description.is_empty() {
                                let help = self.said(&settings.description, around);
                                field = field.call(format!("description({help})"));
                            }
                            field = field.call_if(child.children.iter().any(|inner| required(inner.kind.control())), "required(true)");
                            field = field.call_if(settings.wide && columns > 1, format!("col_span({columns})"));
                        }
                        kind => {
                            let own = matches!(kind, NodeKind::Checkbox(_) | NodeKind::Switch(_));
                            if let Some(control) = kind.control().filter(|control| !own && !control.label.is_empty()) {
                                let label = self.said(&control.label, around);
                                field = field.call(format!("label({label})"));
                            }
                            field = field.call_if(required(kind.control()), "required(true)");
                            field = field.call_if(kind.control().is_none() && columns > 1, format!("col_span({columns})"));
                        }
                    }
                    form = form.child(&field.child(&content));
                }
                let submit = Template::plain(if props.submit.is_empty() { "Submit".into() } else { props.submit.source().clone() });
                let submit = if props.submit.is_bound() { props.submit.clone() } else { submit };
                let button = self.button(&format!("{}-submit", node.id).into(), &submit, &Text::default(), ButtonLook::Primary, around);
                let button = self.clicked(button, &format!("submit_{}", node.id), props.on_submit.as_ref(), around);
                let buttons = self.row().child(&button);
                let column = self.column().call("w_full()").call_if(style.gap.is_none(), "gap_4()");
                self.styled(column, style).child(&form).child(&buttons)
            }
            NodeKind::Field(_) => self.column().call("w_full()").call("gap_1p5()").with_children(&children),
            NodeKind::Widget(props) => self.missing(&format!("The widget “{}” goes here.", props.name)),
            kind => match (kind.chart(), kind.control()) {
                (Some(chart), _) => self.chart(node, chart),
                (_, Some(control)) => {
                    let control = self.control(node, control, around);
                    self.framed(control, style)
                }
                _ => self.missing("This component cannot be exported."),
            },
        }
    }

    /// What the children of a node have around them.
    fn inner(&self, node: &Node, around: &Around) -> Around {
        match &node.kind {
            NodeKind::Repeater(props) if props.rows.is_some() => {
                Around { rows: props.rows.as_ref().map(Self::binding_name), ..around.clone() }
            }
            _ => around.clone(),
        }
    }

    fn missing(&mut self, why: &str) -> Code {
        let text = self.div().call("text_sm()");
        self.muted(text).call(format!("child({})", literal(why)))
    }

    fn button(&mut self, id: &NodeId, label: &Template, icon: &Text, look: ButtonLook, around: &Around) -> Code {
        self.needs("gpui_kit::component::button", &["Button", "ButtonVariants as _"]);
        let id = match &around.rows {
            Some(_) => {
                self.needs(KIT, &["SharedString"]);
                format!("SharedString::from(format!(\"{id}-{{index}}\"))")
            }
            None => literal(id.as_str()),
        };
        let mut button = Code::new(format!("Button::new({id})")).call(format!("{}()", look.name()));
        if !icon.is_empty() {
            let icon = self.icon(icon);
            button = button.call(format!("icon({icon})"));
        }
        if !label.is_empty() {
            let label = self.said(label, around);
            button = button.call(format!("label({label})"));
        }
        button
    }

    fn tabs(&mut self, node: &Node, look: TabsLook, children: Vec<Code>, around: &Around) -> Code {
        self.needs("gpui_kit::component::tab", &["Tab", "TabBar"]);
        self.needs(KIT, &["prelude::FluentBuilder as _"]);
        self.uses_cx = true;
        let open = self.unique(&format!("{}_open", node.id));
        self.fields.push(Field { name: open.clone(), kind: "usize".into(), start: Code::new("0") });
        let mut bar = Code::new(format!("TabBar::new({})", literal(node.id.as_str())))
            .call(format!("{}()", look.name()))
            .call(format!("selected_index(self.{open})"));
        for tab in node.children.iter().filter(|tab| !tab.hidden) {
            let NodeKind::Tab(props) = &tab.kind else { continue };
            let title = self.said(&props.title, around);
            bar = bar.call(format!("child(Tab::new().label({title}))"));
        }
        bar = bar.call(format!("on_click(cx.listener(|this, index: &usize, _, cx| {{\n    this.{open} = *index;\n    cx.notify();\n}}))"));
        let mut column = self.column().call("w_full()").call("gap_4()").child(&bar);
        for (index, content) in children.iter().enumerate() {
            let shown = Code::new("tabs").child(content);
            column = column.call(format!("when(self.{open} == {index}, |tabs| {})", block(&shown.text())));
        }
        self.framed(column, &node.style)
    }

    fn chart(&mut self, node: &Node, props: &ChartProps) -> Code {
        let Some((rows, read)) = self.rows_of(props.rows.as_ref()) else { return self.missing("Choose the data to chart.") };
        let id = literal(node.id.as_str());
        let kind = node.kind.component();
        let kind: &'static str = crate::component_spec(kind).map_or("LineChart", |spec| spec.name);
        // An area chart without its fill draws several lines on one scale.
        let (drawn, filled) = match kind {
            "LineChart" if props.series.len() > 1 => ("AreaChart", false),
            kind => (kind, true),
        };
        self.needs("gpui_kit::component::chart", &[drawn]);
        self.needs(COMPONENT, &["ActiveTheme as _"]);
        self.uses_cx = true;
        let x = self.row_field(&rows, &props.x, false);
        let label = if props.title.is_empty() { literal(node.spec().label) } else { literal(props.title.source()) };
        let mut chart =
            Code::new(format!("{drawn}::new({read}.clone())")).call(format!("id({id})")).call(format!("accessibility_label({label})"));
        let color = |series: Option<ChartColor>, index: usize| {
            series.unwrap_or(ChartColor::ALL[index % ChartColor::ALL.len()]).name()
        };
        let curve = match props.curve {
            Curve::Natural => "natural()",
            Curve::Linear => "linear()",
            Curve::Step => "step_after()",
        };
        chart = match drawn {
            "PieChart" | "RadarChart" => chart,
            "BarChart" => chart.call(format!("band(|row| row.{x}.clone())")),
            _ => chart.call(format!("x(|row| row.{x}.clone())")).call("y_axis(true)"),
        };
        // Bars and slices show one series; the others show all of them.
        let shown = if matches!(drawn, "BarChart" | "PieChart" | "LineChart") { 1 } else { props.series.len() };
        for (index, series) in props.series.iter().take(shown).enumerate() {
            let value = self.row_field(&rows, &series.field, true);
            let name = literal(if series.label.is_empty() { &series.field } else { &series.label });
            let color = format!("cx.theme().{}", color(series.color, index));
            chart = match drawn {
                "BarChart" => chart
                    .call(format!("name({name})"))
                    .call(format!("value(|row| row.{value})"))
                    .call(format!("fill({{\n    let color = {color};\n    move |_, _, _, _| color\n}})")),
                "PieChart" => chart
                    .call(format!("name({name})"))
                    .call(format!("value(|row| row.{value} as f32)"))
                    .call(format!("tooltip_name(|row| row.{x}.clone())"))
                    .call_if(props.donut, "inner_radius_ratio(0.6)"),
                "RadarChart" => chart
                    .call_if(index == 0, format!("label(|row| row.{x}.clone())"))
                    .call(format!("value(|row| row.{value})"))
                    .call(format!("stroke({color})"))
                    .call(format!("fill({color}.opacity(0.2))"))
                    .call(format!("name({name})")),
                "LineChart" => {
                    chart.call(format!("name({name})")).call(format!("y(|row| row.{value})")).call(format!("stroke({color})")).call(curve)
                }
                _ => chart
                    .call(format!("y(|row| row.{value})"))
                    .call(format!("stroke({color})"))
                    .call(format!("fill({color}.opacity({}))", if filled { "0.25" } else { "0." }))
                    .call(format!("name({name})"))
                    .call(curve),
            };
        }
        if props.series.is_empty() {
            return self.missing("Add a series to the chart.");
        }
        let height = node.style.height.or(Some(Height::Md));
        let frame = self.div().call("w_full()");
        let frame = self.styled(frame, &StyleTokens { height, ..Default::default() }).child(&chart);
        let mut column = self.column().call("w_full()").call("gap_3()");
        if !props.title.is_empty() {
            self.needs(KIT, &["FontWeight"]);
            column = column.child(&self.div().call("font_weight(FontWeight::MEDIUM)").call(format!("child({label})")));
        }
        self.framed(column.child(&frame), &StyleTokens { height: None, ..node.style.clone() })
    }

    fn control(&mut self, node: &Node, props: &ControlProps, around: &Around) -> Code {
        let id = literal(node.id.as_str());
        let field = self.unique(if props.name.is_empty() { node.id.as_str() } else { &props.name });
        let label = if props.label.is_empty() { literal(&props.name) } else { self.said(&props.label, around) };
        let placeholder = (!props.placeholder.is_empty() && !props.placeholder.is_bound()).then(|| literal(props.placeholder.source()));
        let starts = match &props.default {
            Mapping::Literal(value) if !value.is_null() => Some(crate::binding::display(value)),
            _ => None,
        };
        self.needs(KIT, &["SharedString"]);
        let entity = |this: &mut Self, state: Code, start: &str, kind: &str| {
            this.needs(KIT, &["Entity", "AppContext as _"]);
            let body = state.text();
            this.fields.push(Field {
                name: field.clone(),
                kind: format!("Entity<{kind}>"),
                start: Code::new(format!("cx.new(|{start}| {})", block(&body))),
            });
        };
        const INPUT: &str = "gpui_kit::component::input";
        let (component, read) = match &node.kind {
            NodeKind::Input(_) | NodeKind::NumberInput(_) => {
                self.needs(INPUT, &["InputState"]);
                let mut state = Code::new("InputState::new(window, cx)");
                state.calls.extend(placeholder.map(|text| format!("placeholder({text})")));
                if matches!(node.kind, NodeKind::NumberInput(_)) {
                    state.calls.extend(props.min.map(|min| format!("min({})", float(min))));
                    state.calls.extend(props.max.map(|max| format!("max({})", float(max))));
                    state.calls.extend(props.step.map(|step| format!("step({})", float(step))));
                }
                state.calls.extend(starts.map(|text| format!("default_value({})", literal(&text))));
                entity(self, state, "cx", "InputState");
                let input = if matches!(node.kind, NodeKind::Input(_)) {
                    self.needs(INPUT, &["Input"]);
                    Code::new(format!("Input::new(&self.{field})")).call(format!("aria_label({label})"))
                } else {
                    self.needs(INPUT, &["NumberInput"]);
                    Code::new(format!("NumberInput::new(&self.{field})")).call(format!("accessibility_label({label})"))
                };
                (input, format!("self.{field}.read(cx).value()"))
            }
            NodeKind::Textarea(_) => {
                self.needs(INPUT, &["Textarea", "TextareaState"]);
                let mut state = Code::new("TextareaState::new(window, cx)").call(format!("rows({})", props.lines.unwrap_or(4).clamp(2, 30)));
                state.calls.extend(placeholder.map(|text| format!("placeholder({text})")));
                state.calls.extend(starts.map(|text| format!("default_value({})", literal(&text))));
                entity(self, state, "cx", "TextareaState");
                let area = Code::new(format!("Textarea::new(&self.{field})")).call(format!("aria_label({label})"));
                (area, format!("self.{field}.read(cx).value()"))
            }
            NodeKind::Select(_) | NodeKind::Combobox(_) | NodeKind::RadioGroup(_) => {
                let options = self.options(&field, props);
                let chosen = props.options.iter().position(|option| Some(crate::binding::display(&option.value)) == starts);
                let titles = format!("{options}.iter().map(|(_, title)| SharedString::from(*title))");
                let list = format!("{titles}.collect::<Vec<_>>()");
                let index = match chosen {
                    Some(row) if !matches!(node.kind, NodeKind::RadioGroup(_)) => {
                        self.needs(COMPONENT, &["IndexPath"]);
                        format!("IndexPath::default().row({row})")
                    }
                    _ => String::new(),
                };
                let value = |title: String| {
                    format!(
                        "{title}\n    .and_then(|title| {options}.iter().find(|option| option.1 == title.as_ref()))\n    \
                         .map(|option| SharedString::from(option.0))\n    .unwrap_or_default()"
                    )
                };
                match &node.kind {
                    NodeKind::Select(_) => {
                        self.needs("gpui_kit::component::select", &["Select", "SelectState"]);
                        let index = if index.is_empty() { "None".into() } else { format!("Some({index})") };
                        let state = Code::new(format!("SelectState::new(\n    {list},\n    {index},\n    window,\n    cx,\n)"));
                        entity(self, state, "cx", "SelectState<Vec<SharedString>>");
                        let mut select = Code::new(format!("Select::new(&self.{field})")).call(format!("accessibility_label({label})"));
                        select.calls.extend(placeholder.map(|text| format!("placeholder({text})")));
                        (select, value(format!("self.{field}\n    .read(cx)\n    .selected_value()")))
                    }
                    NodeKind::Combobox(_) => {
                        self.needs("gpui_kit::component::combobox", &["Combobox", "ComboboxState"]);
                        self.needs("gpui_kit::component::searchable_list", &["SearchableVec"]);
                        let index = if index.is_empty() { "Vec::new()".into() } else { format!("vec![{index}]") };
                        let state = Code::new(format!(
                            "ComboboxState::new(\n    SearchableVec::new({list}),\n    {index},\n    window,\n    cx,\n)"
                        ))
                        .call("searchable(true)");
                        entity(self, state, "cx", "ComboboxState<SearchableVec<SharedString>>");
                        let combobox = Code::new(format!("Combobox::new(&self.{field})"))
                            .call(format!("placeholder({})", placeholder.unwrap_or(label)));
                        (combobox, value(format!("self.{field}\n    .read(cx)\n    .selected_value()")))
                    }
                    _ => {
                        self.needs("gpui_kit::component::radio", &["RadioGroup"]);
                        self.uses_cx = true;
                        let start = chosen.map_or("None".into(), |index| format!("Some({index})"));
                        self.fields.push(Field { name: field.clone(), kind: "Option<usize>".into(), start: Code::new(start) });
                        let group = Code::new(format!("RadioGroup::vertical({id})"))
                            .call(format!("selected_index(self.{field})"))
                            .call(format!("children({titles})"))
                            .call(format!(
                                "on_change(cx.listener(|this, index: &usize, _, cx| {{\n    this.{field} = Some(*index);\n    cx.notify();\n}}))"
                            ));
                        let read = format!(
                            "self.{field}\n    .and_then(|index| {options}.get(index))\n    \
                             .map(|option| SharedString::from(option.0))\n    .unwrap_or_default()"
                        );
                        (group, read)
                    }
                }
            }
            NodeKind::Checkbox(_) | NodeKind::Switch(_) => {
                self.uses_cx = true;
                let kind = if matches!(node.kind, NodeKind::Checkbox(_)) {
                    self.needs("gpui_kit::component::checkbox", &["Checkbox"]);
                    "Checkbox"
                } else {
                    self.needs("gpui_kit::component::switch", &["Switch"]);
                    "Switch"
                };
                let on = starts.as_deref() == Some("true") || matches!(&props.default, Mapping::Literal(Value::Bool(true)));
                self.fields.push(Field { name: field.clone(), kind: "bool".into(), start: Code::new(on.to_string()) });
                let toggle = Code::new(format!("{kind}::new({id})")).call(format!("checked(self.{field})")).call(format!("label({label})")).call(
                    format!("on_change(cx.listener(|this, on: &bool, _, cx| {{\n    this.{field} = *on;\n    cx.notify();\n}}))"),
                );
                (toggle, format!("SharedString::from(self.{field}.to_string())"))
            }
            NodeKind::DatePicker(_) => {
                self.needs("gpui_kit::component::date_picker", &["DatePicker", "DatePickerState"]);
                entity(self, Code::new("DatePickerState::new(window, cx)"), "cx", "DatePickerState");
                let mut picker = Code::new(format!("DatePicker::new(&self.{field})")).call(format!("accessibility_label({label})")).call("cleanable(true)");
                picker.calls.extend(placeholder.map(|text| format!("placeholder({text})")));
                (picker, format!("SharedString::from(self.{field}.read(cx).date().format(\"%Y-%m-%d\").unwrap_or_default())"))
            }
            NodeKind::TimeField(_) => {
                self.needs("gpui_kit::component::time_field", &["TimeField", "TimeFieldState"]);
                entity(self, Code::new("TimeFieldState::new(window, cx)"), "cx", "TimeFieldState");
                let read = format!("SharedString::from(self.{field}.read(cx).time().strftime(\"%H:%M\").to_string())");
                (Code::new(format!("TimeField::new(&self.{field})")), read)
            }
            _ => {
                self.needs("gpui_kit::component::slider", &["Slider", "SliderState"]);
                let (min, max) = (props.min.unwrap_or(0.), props.max.unwrap_or(100.));
                let start = starts.and_then(|text| text.parse::<f64>().ok()).unwrap_or(min);
                let state = Code::new("SliderState::new()")
                    .call(format!("min({})", float(min)))
                    .call(format!("max({})", float(max)))
                    .call(format!("step({})", float(props.step.unwrap_or(1.))))
                    .call(format!("default_value({})", float(start)));
                entity(self, state, "_", "SliderState");
                let slider = Code::new(format!("Slider::new(&self.{field})")).call(format!("accessibility_label({label})"));
                (slider, format!("SharedString::from(self.{field}.read(cx).value().end().to_string())"))
            }
        };
        self.form_values.insert(props.name.to_string(), read);
        component
    }

    /// The entries of a list, as a constant of `(value, title)` pairs.
    fn options(&mut self, field: &str, props: &ControlProps) -> String {
        let name = format!("{}_OPTIONS", field.to_ascii_uppercase());
        let mut code = String::new();
        if props.option_rows.is_some() {
            code.push_str("// The page fills these from its data. Replace them, or set the items of the control's state.\n");
        }
        let _ = write!(code, "const {name}: &[(&str, &str)] = &[");
        for option in &props.options {
            let value = crate::binding::display(&option.value);
            let title = if option.label.is_empty() { value.clone() } else { option.label.to_string() };
            let _ = write!(code, "\n    ({}, {}),", literal(&value), literal(&title));
        }
        code.push_str(if props.options.is_empty() { "];" } else { "\n];" });
        self.constants.push(code);
        name
    }

    fn table(&mut self, node: &Node, props: &crate::DataTableProps, around: &Around) -> Code {
        let Some((rows, read)) = self.rows_of(props.rows.as_ref()) else { return self.missing("Choose the data to show.") };
        const TABLE: &str = "gpui_kit::component::table";
        self.needs(TABLE, &["Column", "DataTable", "TableDelegate", "TableState"]);
        self.needs(KIT, &["Entity", "AppContext as _", "WeakEntity", "px"]);
        let row_type = self.rows.get(&rows).map(|row| row.name.clone()).unwrap_or_default();
        let (view, delegate) = (self.name.clone(), format!("{}Table", pascal(node.id.as_str())));
        let field = self.unique(node.id.as_str());
        let inside = Around { rows: Some(rows.clone()), ..around.clone() };

        let mut columns = String::new();
        let mut cells = String::new();
        for (index, column) in props.columns.iter().enumerate() {
            let name = if column.label.is_empty() { &column.field } else { &column.label };
            let width = column.width.and_then(Width::rems).unwrap_or(11.) * 16.;
            let mut code = Code::new(format!("Column::new({}, {})", literal(&column.field), literal(name)))
                .call(format!("width(px({}))", float(f64::from(width))));
            if matches!(column.align, Some(TextAlign::Right)) || (column.align.is_none() && column.format == ColumnFormat::Number) {
                code = code.call("text_right()");
            }
            let _ = write!(columns, "\n{},", indent(&code.text()));
            let path = Template::parse(format!("{{{{ item.{} }}}}", column.field)).unwrap_or_default();
            let text = self.shared(&path, &inside);
            let cell = if column.format == ColumnFormat::Tag {
                self.needs("gpui_kit::component::tag", &["Tag"]);
                format!("Tag::secondary().child({text}).into_any_element()")
            } else {
                self.needs(KIT, &["div"]);
                format!("div().truncate().child({text}).into_any_element()")
            };
            let _ = write!(cells, "\n    {index} => {cell},");
        }
        let actions: Vec<(usize, &ActionItem)> = props.row_actions.iter().enumerate().collect();
        let mut last = String::from("div().into_any_element()");
        if !actions.is_empty() {
            let _ = write!(columns, "\n    Column::new(\"actions\", \"\").width(px({}.)),", 96 * actions.len());
            let mut buttons = self.row().call("gap_1()");
            for (index, item) in actions {
                let button_id: NodeId = format!("{}-row-{index}", node.id).into();
                let mut button = self.button(&button_id, &item.label, &item.icon, item.look, &inside);
                if let Some(action) = &item.on_click {
                    let method = self.action(&format!("{}_row_{index}", node.id), action, &inside, &row_type);
                    button = button.call(format!(
                        "on_click({{\n    let (view, item) = (self.view.clone(), item.clone());\n    \
                         move |_, window, cx| {{\n        view.update(cx, |view, cx| view.{method}(&item, window, cx)).ok();\n    }}\n}})"
                    ));
                }
                buttons = buttons.child(&button);
            }
            last = format!("{{\n{}\n}}", indent(&format!("{}\n    .into_any_element()", buttons.text())));
        }
        let index = if last.contains("{index}") { "index" } else { "row" };
        let row = if cells.contains("item.") || last.contains("item") {
            format!("let Some(item) = self.rows.get({index}) else {{ return div().into_any_element() }};\n")
        } else {
            String::new()
        };
        self.needs(KIT, &["div"]);
        let view_field = if last.contains("self.view") { format!("    view: WeakEntity<{view}>,\n") } else { String::new() };
        let view_start = if view_field.is_empty() {
            String::new()
        } else {
            self.needs(KIT, &["WeakEntity"]);
            "view: cx.weak_entity(), ".to_owned()
        };
        if view_field.is_empty() && !self.items.iter().any(|item| item.contains("WeakEntity"))
            && let Some(names) = self.uses.get_mut(KIT) {
                names.remove("WeakEntity");
            }
        let last = last.replace('\n', "\n    ");
        let body = format!("{row}match column {{{cells}\n    _ => {last}\n}}", last = if last.ends_with('}') { last } else { last + "," });
        // Selecting rows and arranging columns is work of the page's own table, which an exported screen
        // does without: it only depends on GPUI Kit.
        let left_out = if props.selectable || !props.bulk_actions.is_empty() {
            let names: Vec<String> = props.bulk_actions.iter().map(|item| format!("`{}`", one_line(item.label.source()))).collect();
            let of = if names.is_empty() { String::new() } else { format!(" and what can be done with them: {}", names.join(", ")) };
            format!("///\n/// Not exported: selecting rows{of}. `TableState::multiple` is a start for it.\n")
        } else {
            String::new()
        };
        self.items.push(format!(
            "/// The rows of the table `{id}`. Only the rows in view are drawn.\n{left_out}struct {delegate} {{\n{view_field}    rows: Vec<{row_type}>,\n    \
             columns: Vec<Column>,\n}}\n\nimpl TableDelegate for {delegate} {{\n    \
             fn columns_count(&self, _: &App) -> usize {{\n        self.columns.len()\n    }}\n\n    \
             fn rows_count(&self, _: &App) -> usize {{\n        self.rows.len()\n    }}\n\n    \
             fn column(&self, index: usize, _: &App) -> Column {{\n        self.columns[index].clone()\n    }}\n\n    \
             fn render_td(\n        &mut self, {index}: usize, column: usize, _: &mut Window, _: &mut Context<TableState<Self>>,\n    \
             ) -> impl IntoElement {{\n{body}\n    }}\n}}",
            id = one_line(node.id.as_str()),
            body = indent(&indent(&body)),
        ));
        self.needs(KIT, &["App"]);
        let start = format!(
            "{{\n    let table = {delegate} {{\n        {view_start}rows: Vec::new(),\n        columns: vec![{}\n        ],\n    }};\n    \
             cx.new(|cx| TableState::new(table, window, cx))\n}}",
            columns.lines().map(|line| if line.is_empty() { String::new() } else { format!("        {line}") }).collect::<Vec<_>>().join("\n")
        );
        self.fields.push(Field { name: field.clone(), kind: format!("Entity<TableState<{delegate}>>"), start: Code::new(start) });
        self.fill_tables(&field, &read);

        let label = if props.title.is_empty() { "Data table".to_owned() } else { props.title.source().to_string() };
        let table = Code::new(format!("DataTable::new(&self.{field})")).call("bordered(true)").call(format!("accessibility_label({})", literal(&label)));
        let height = StyleTokens { height: node.style.height.or(Some(Height::Lg)), ..Default::default() };
        let frame = self.div().call("w_full()");
        let frame = self.styled(frame, &height).child(&table);
        let mut column = self.column().call("w_full()").call("gap_3()");
        if !props.title.is_empty() || !props.toolbar.is_empty() {
            self.needs(KIT, &["FontWeight"]);
            let title = self.said(&props.title, around);
            let title = self.div().call("flex_1()").call("font_weight(FontWeight::MEDIUM)").call(format!("child({title})"));
            let mut bar = self.row().call("gap_2()").child(&title);
            for (index, item) in props.toolbar.iter().enumerate() {
                let button = self.button(&format!("{}-toolbar-{index}", node.id).into(), &item.label, &item.icon, item.look, around);
                let button = self.clicked(button, &format!("{}_toolbar_{index}", node.id), item.on_click.as_ref(), around);
                bar = bar.child(&button);
            }
            column = column.child(&bar);
        }
        self.framed(column.child(&frame), &StyleTokens { height: None, ..node.style.clone() })
    }

    /// Notes that a table shows rows of the page's data, for `set_data`.
    fn fill_tables(&mut self, table: &str, read: &str) {
        self.methods.push(format!(
            "@fill self.{table}.update(cx, |table, cx| {{\n    table.delegate_mut().rows = {read}.clone();\n    table.refresh(cx);\n}});"
        ));
    }

    // Actions.

    fn clicked(&mut self, button: Code, name: &str, action: Option<&ActionRef>, around: &Around) -> Code {
        let Some(action) = action else { return button };
        self.uses_cx = true;
        match around.rows.clone() {
            Some(rows) => {
                let row_type = self.rows.get(&rows).map(|row| row.name.clone()).unwrap_or_default();
                let method = self.action(name, action, around, &row_type);
                button.call(format!(
                    "on_click({{\n    let item = item.clone();\n    \
                     cx.listener(move |this, _, window, cx| this.{method}(&item, window, cx))\n}})"
                ))
            }
            None => {
                let method = self.action(name, action, around, "");
                button.call(format!("on_click(cx.listener(|this, _, window, cx| this.{method}(window, cx)))"))
            }
        }
    }

    /// The input of a workflow as `(name, value)` pairs.
    fn input(&mut self, input: &Mapping, around: &Around) -> String {
        let Mapping::Object(fields) = input else { return "Vec::new()".into() };
        let mut pairs = String::new();
        for (name, value) in fields.iter() {
            let value = match value {
                Mapping::Template(template) => self.shared(template, around),
                value => {
                    self.needs(KIT, &["SharedString"]);
                    format!("SharedString::from({})", literal(&crate::binding::display(&value.to_json())))
                }
            };
            let _ = write!(pairs, "\n    ({}, {}),", literal(name), value.replace('\n', "\n    "));
        }
        format!("vec![{pairs}\n]")
    }

    /// Writes the method that does an action, and returns its name.
    fn action(&mut self, name: &str, action: &ActionRef, around: &Around, row_type: &str) -> String {
        let method = self.unique(name);
        self.needs(KIT, &["Context", "Window"]);
        let (doc, body) = match action {
            ActionRef::Workflow { workflow, input, confirm, then } => {
                self.uses_host = true;
                self.needs(COMPONENT, &["WindowExt as _"]);
                self.needs("gpui_kit::component::notification", &["NotificationType"]);
                let full = if workflow.namespace.is_empty() {
                    workflow.name.to_string()
                } else {
                    format!("{}/{}", workflow.namespace, workflow.name)
                };
                let input = self.input(input, around);
                let effects: Vec<String> = then.iter().map(|effect| self.effect(effect, around)).collect();
                let done = if effects.is_empty() { "{},".to_owned() } else { format!("{{\n{}\n}}", indent(&effects.join("\n"))) };
                let run = format!(
                    "let run = self.host.run({}, input, window, cx);\n\
                     cx.spawn_in(window, async move |this, cx| {{\n    let result = run.await;\n    \
                     this.update_in(cx, |{this}, window, cx| match result {{\n        Ok(()) => {done}\n        \
                     Err(message) => window.push_notification((NotificationType::Error, message), cx),\n    }})\n    .ok();\n}})\n.detach();",
                    literal(&full),
                    this = if done.contains("this.") { "this" } else { "_" },
                    done = done.replace('\n', "\n        "),
                );
                let body = match confirm {
                    None => format!("let input = {input};\n{run}"),
                    Some(question) => {
                        let confirmed = self.unique(&format!("{method}_confirmed"));
                        self.methods.push(format!(
                            "fn {confirmed}(\n    &mut self, input: Vec<(&'static str, SharedString)>, window: &mut Window, \
                             cx: &mut Context<Self>,\n) {{\n{}\n}}",
                            indent(&run)
                        ));
                        let question = self.shared(question, around);
                        format!(
                            "let input = {input};\nlet question = {question};\nlet view = cx.entity();\n\
                             window.open_alert_dialog(cx, move |alert, _, _| {{\n    let (view, input) = (view.clone(), input.clone());\n    \
                             alert.confirm().title(question.clone()).on_ok(move |_, window, cx| {{\n        \
                             view.update(cx, |view, cx| view.{confirmed}(input.clone(), window, cx));\n        true\n    }})\n}});"
                        )
                    }
                };
                (format!("Runs the workflow `{full}`."), body)
            }
            ActionRef::Open { overlay } => {
                let content = self.overlay_names.get(overlay).cloned().unwrap_or_default();
                let (kind, title) = self.overlay_kinds.get(overlay).cloned().unwrap_or((OverlayKind::Dialog, Template::default()));
                self.needs(COMPONENT, &["WindowExt as _"]);
                let title = literal(title.source());
                let open = if kind == OverlayKind::Sheet { "sheet" } else { "dialog" };
                let body = format!(
                    "let view = cx.entity();\nwindow.open_{open}(cx, move |{open}, window, cx| {{\n    \
                     {open}.title({title}).child(view.update(cx, |view, cx| view.{content}(window, cx)))\n}});"
                );
                (format!("Opens the {open} `{overlay}`."), body)
            }
            ActionRef::Close => {
                self.needs(COMPONENT, &["WindowExt as _"]);
                ("Closes what this is in.".into(), self.close(around))
            }
            ActionRef::Navigate { to } => {
                self.uses_host = true;
                let to = self.shared(to, around);
                ("Goes to another screen.".into(), format!("self.host.navigate({to}, window, cx);"))
            }
            ActionRef::SetState { key, value } => {
                let body = self.set_state(key, value, around, "self");
                (format!("Keeps `{key}`."), body)
            }
            ActionRef::Refresh { sources } => {
                self.uses_host = true;
                ("Loads data again.".into(), format!("self.host.refresh({}, window, cx);", names(sources)))
            }
        };
        let item = if row_type.is_empty() { String::new() } else { format!(" {}: &{row_type},", if body.contains("item.") { "item" } else { "_" }) };
        let window = if body.contains("window") { "window" } else { "_" };
        let cx = if body.contains("cx") { "cx" } else { "_" };
        self.methods.push(format!(
            "/// {}\nfn {method}(&mut self,{item} {window}: &mut Window, {cx}: &mut Context<Self>) {{\n{}\n}}",
            one_line(&doc),
            indent(&body)
        ));
        method
    }

    fn close(&self, around: &Around) -> String {
        let sheet = around
            .overlay
            .as_ref()
            .and_then(|id| self.overlay_kinds.get(id))
            .is_some_and(|(kind, _)| *kind == OverlayKind::Sheet);
        format!("window.close_{}(cx);", if sheet { "sheet" } else { "dialog" })
    }

    fn set_state(&mut self, key: &Text, value: &Mapping, around: &Around, this: &str) -> String {
        let field = snake(&format!("state_{key}"));
        self.data.entry(field.clone()).or_insert_with(|| "SharedString".into());
        let value = match value {
            Mapping::Template(template) => self.shared(template, around),
            value => {
                self.needs(KIT, &["SharedString"]);
                format!("SharedString::from({})", literal(&crate::binding::display(&value.to_json())))
            }
        };
        let value = if this == "self" { value } else { value.replace("self.", &format!("{this}.")) };
        format!("{this}.data.{field} = {value};\ncx.notify();")
    }

    /// What happens after a workflow, inside `update_in` with the view as `this`.
    fn effect(&mut self, effect: &Effect, around: &Around) -> String {
        // The row is not there any more when the workflow is done.
        let later = Around { rows: None, ..around.clone() };
        let on_this = |code: String| code.replace("self.", "this.");
        match effect {
            Effect::Refresh { sources } => format!("this.host.refresh({}, window, cx);", names(sources)),
            Effect::Notify { message, tone } => {
                let kind = match tone {
                    Tone::Neutral | Tone::Info => "Info",
                    Tone::Success => "Success",
                    Tone::Warning => "Warning",
                    Tone::Danger => "Error",
                };
                let message = on_this(self.shared(message, &later));
                format!("window.push_notification((NotificationType::{kind}, {message}), cx);")
            }
            Effect::ShowOutput { title } => {
                format!("// Show what the workflow returned here.\nwindow.push_notification((NotificationType::Success, {}), cx);", literal(if title.is_empty() { "Done" } else { title.source() }))
            }
            Effect::Close => self.close(around),
            Effect::Navigate { to } => {
                let to = on_this(self.shared(to, &later));
                format!("this.host.navigate({to}, window, cx);")
            }
            Effect::SetState { key, value } => self.set_state(key, value, &later, "this"),
            Effect::ResetForm => "// Put the form back to its starting values here.\ncx.notify();".into(),
        }
    }

    // The file.

    fn finish(mut self, page: &PageDocument, body: Code, overlays: &[(String, Code)]) -> String {
        let name = self.name.clone();
        let mut parts: Vec<String> = std::mem::take(&mut self.constants);
        let rows: Vec<RowType> = std::mem::take(&mut self.rows).into_values().filter(|row| !row.name.is_empty()).collect();
        for row in rows {
            let mut code = format!("/// One row of data.\n#[derive(Clone, Debug, Default)]\npub struct {} {{", row.name);
            for (field, number) in &row.fields {
                if !number {
                    self.needs(KIT, &["SharedString"]);
                }
                let _ = write!(code, "\n    pub {field}: {},", if *number { "f64" } else { "SharedString" });
            }
            code.push_str(if row.fields.is_empty() { "}" } else { "\n}" });
            parts.push(code);
        }
        self.needs(KIT, &["IntoElement", "Window"]);
        let everything = format!("{}{}", body.text(), overlays.iter().map(|(_, code)| code.text()).collect::<String>());
        let styled = [".gap_", ".w_", ".h_", ".p_", ".px_", ".text_", ".rounded", ".flex_", ".grid", ".items_", ".min_", ".size_", ".h(", ".w("];
        let code_of_items = self.items.concat();
        if styled.iter().any(|call| everything.contains(call) || code_of_items.contains(call) || code_of_items.contains(".truncate()")) {
            self.needs(KIT, &["Styled as _"]);
        }
        if everything.contains(".child(") || everything.contains(".children(") || code_of_items.contains(".child(") {
            self.needs(KIT, &["ParentElement as _"]);
        }
        let mut data = String::new();
        for (field, kind) in &self.data {
            let _ = write!(data, "\n    pub {field}: {kind},");
        }
        let methods = std::mem::take(&mut self.methods);
        let (fills, methods): (Vec<String>, Vec<String>) = methods.into_iter().partition(|method| method.starts_with("@fill "));
        parts.append(&mut self.items);
        if self.stateful {
            self.needs(KIT, &["Context", "Render"]);
            parts.push(self.view(&name, &data, &fills, methods, &body, overlays));
        } else {
            self.needs(KIT, &["App", "RenderOnce"]);
            let cx = if self.uses_cx { "cx" } else { "_" };
            let derive = "#[derive(Clone, Default, IntoElement)]";
            let fields = if data.is_empty() { ";".into() } else { format!(" {{{data}\n}}") };
            parts.push(format!(
                "/// {}\n{derive}\npub struct {name}{fields}\n\nimpl RenderOnce for {name} {{\n    \
                 fn render(self, _: &mut Window, {cx}: &mut App) -> impl IntoElement {{\n{}\n    }}\n}}",
                one_line(&page.name),
                indent(&indent(&body.text())),
            ));
        }
        let mut file = format!("//! {}, exported from its page document.\n\n", one_line(&page.name));
        for (module, names) in &self.uses {
            let names: Vec<&str> = names.iter().copied().collect();
            let line = names.join(", ");
            if names.len() == 1 {
                let _ = writeln!(file, "use {module}::{line};");
            } else if module.len() + line.len() + 9 <= LINE {
                let _ = writeln!(file, "use {module}::{{{line}}};");
            } else {
                let _ = writeln!(file, "use {module}::{{\n    {},\n}};", names.join(",\n    "));
            }
        }
        file.push('\n');
        file.push_str(&parts.join("\n\n"));
        file.push('\n');
        file
    }

    fn view(
        &mut self, name: &str, data: &str, fills: &[String], mut methods: Vec<String>, body: &Code, overlays: &[(String, Code)],
    ) -> String {
        let mut out = String::new();
        if self.uses_host {
            self.needs(KIT, &["App", "SharedString", "Task"]);
            self.needs("std::rc", &["Rc"]);
            let _ = write!(
                out,
                "/// What the page asks of the app it is in.\npub trait {name}Host {{\n    \
                 /// Runs a workflow. The error is shown to whoever started it.\n    \
                 fn run(\n        &self, workflow: &str, input: Vec<(&'static str, SharedString)>, window: &mut Window, cx: &mut App,\n    \
                 ) -> Task<Result<(), SharedString>>;\n    \
                 /// Loads data sources again, or all of them when none is named.\n    \
                 fn refresh(&self, sources: &[&str], window: &mut Window, cx: &mut App);\n    \
                 /// Goes to another screen.\n    \
                 fn navigate(&self, to: SharedString, window: &mut Window, cx: &mut App);\n}}\n\n"
            );
        }
        if !data.is_empty() {
            let _ = write!(out, "/// What the page shows. The app fills it.\n#[derive(Clone, Default)]\npub struct {name}Data {{{data}\n}}\n\n");
        }
        let _ = write!(out, "pub struct {name} {{");
        if self.uses_host {
            let _ = write!(out, "\n    host: Rc<dyn {name}Host>,");
        }
        if !data.is_empty() {
            let _ = write!(out, "\n    data: {name}Data,");
        }
        for field in &self.fields {
            let _ = write!(out, "\n    {}: {},", field.name, field.kind);
        }
        out.push_str("\n}\n\n");
        let starts: String = self.fields.iter().map(|field| format!("\n    let {} = {};", field.name, field.start.text().replace('\n', "\n    "))).collect();
        let host = if self.uses_host { format!("host: Rc<dyn {name}Host>, ") } else { String::new() };
        let window = if starts.contains("window") { "window" } else { "_" };
        let cx = if starts.contains("cx") { "cx" } else { "_" };
        let mut kept: Vec<String> = Vec::new();
        kept.extend(self.uses_host.then(|| "host".to_owned()));
        kept.extend((!data.is_empty()).then(|| format!("data: {name}Data::default()")));
        kept.extend(self.fields.iter().map(|field| field.name.clone()));
        let made = if kept.join(", ").len() < 80 { format!("Self {{ {} }}", kept.join(", ")) } else { format!("Self {{\n    {},\n}}", kept.join(",\n    ")) };
        let made = if kept.is_empty() { "Self {}".to_owned() } else { made };
        let new = format!(
            "pub fn new({host}{window}: &mut Window, {cx}: &mut Context<Self>) -> Self {{{}\n{}\n}}",
            starts,
            indent(&made)
        );
        let mut all = vec![new];
        if !data.is_empty() {
            let fills: String = fills.iter().map(|fill| format!("\n{}", indent(&fill["@fill ".len()..]))).collect();
            all.push(format!(
                "/// Shows new data.\npub fn set_data(&mut self, data: {name}Data, cx: &mut Context<Self>) {{\n    self.data = data;{fills}\n    cx.notify();\n}}"
            ));
        }
        all.append(&mut methods);
        for (method, code) in overlays {
            self.needs(KIT, &["AnyElement"]);
            let text = code.text();
            let cx = if text.contains("cx.") || text.contains("(cx)") { "cx" } else { "_" };
            let mut content = code.clone();
            content.calls.push("into_any_element()".into());
            all.push(format!(
                "fn {method}(&mut self, _: &mut Window, {cx}: &mut Context<Self>) -> AnyElement {{\n{}\n}}",
                indent(&content.text())
            ));
        }
        let _ = write!(out, "impl {name} {{\n{}\n}}\n\n", all.iter().map(|method| indent(method)).collect::<Vec<_>>().join("\n\n"));
        let text = body.text();
        let cx = if text.contains("cx.") || text.contains("(cx)") { "cx" } else { "_" };
        let _ = write!(
            out,
            "impl Render for {name} {{\n    fn render(&mut self, _: &mut Window, {cx}: &mut Context<Self>) -> impl IntoElement {{\n{}\n    }}\n}}",
            indent(&indent(&text))
        );
        out
    }
}

fn names(sources: &[Text]) -> String {
    format!("&[{}]", sources.iter().map(|source| literal(source)).collect::<Vec<_>>().join(", "))
}

/// A closure's body, in braces when it takes several lines.
fn block(text: &str) -> String {
    if text.contains('\n') { format!("{{\n{}\n}}", indent(text)) } else { text.to_owned() }
}
