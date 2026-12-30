//! The nodes of a page: one kind per GPUI Kit component, with typed settings.

use crate::style::{Columns, StyleTokens, TextAlign, Width, tokens};
use crate::{ActionRef, Binding, Condition, Mapping, NodeId, ScopeSet, Template, Text, Tone};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::sync::Arc;

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

/// Declares a component's settings. Settings equal to their default are left out of the JSON.
macro_rules! props {
    ($(#[$meta:meta])* $name:ident { $($(#[$field_meta:meta])* $field:ident: $type:ty),* $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
        #[serde(default, rename_all = "camelCase", deny_unknown_fields)]
        #[non_exhaustive]
        pub struct $name { $($(#[$field_meta])* #[serde(skip_serializing_if = "is_default")] pub $field: $type),* }
    };
}

tokens! {
    ButtonLook {
        Secondary => "secondary", Primary => "primary", Danger => "danger", Outline => "outline", Ghost => "ghost",
        Link => "link",
    }
}
tokens! {
    Direction { Horizontal => "horizontal", Vertical => "vertical" }
}
tokens! {
    TextFormat { Markdown => "markdown", Html => "html" }
}
tokens! {
    Fit { Cover => "cover", Contain => "contain" }
}
tokens! {
    MarkerLook { Plain => "plain", Separator => "separator", Border => "border" }
}
tokens! {
    BoxLook { Outline => "outline", Fill => "fill", Normal => "normal" }
}
tokens! {
    TabsLook { Underline => "underline", Segmented => "segmented", Pill => "pill" }
}
tokens! {
    ColumnFormat { Text => "text", Number => "number", Boolean => "boolean", Tag => "tag" }
}
tokens! {
    Curve { Natural => "natural", Linear => "linear", Step => "step" }
}
tokens! {
    /// A colour of the theme's chart palette.
    ChartColor {
        Chart1 => "chart_1", Chart2 => "chart_2", Chart3 => "chart_3", Chart4 => "chart_4", Chart5 => "chart_5",
    }
}

macro_rules! first_is_default {
    ($($name:ident => $variant:ident),+ $(,)?) => {
        $(impl Default for $name { fn default() -> Self { Self::$variant } })+
    };
}
first_is_default! {
    ButtonLook => Secondary, Direction => Horizontal, TextFormat => Markdown, Fit => Cover, MarkerLook => Plain,
    BoxLook => Outline, TabsLook => Underline, ColumnFormat => Text, Curve => Natural,
}

props! {
    /// Settings of a node that has none.
    NoProps {}
}
props! { GridProps { columns: Columns } }
props! { TitledProps { title: Template, look: BoxLook } }
props! { TabsProps { look: TabsLook } }
props! {
    /// One tab, one accordion section, or a collapsible.
    SectionProps { title: Template, icon: Text, open: bool }
}
props! { ResizableProps { direction: Direction } }
props! { DividerProps { label: Template, direction: Direction } }
props! { SpacerProps { size: Option<crate::Space> } }
props! { LabelProps { text: Template } }
props! { TextViewProps { text: Template, format: TextFormat } }
props! { ImageProps { src: Template, alt: Template, caption: Template, fit: Fit } }
props! { IconProps { name: Text } }
props! {
    /// A count or dot on whatever is inside it.
    BadgeProps { count: Mapping, dot: bool }
}
props! { TagProps { text: Template, tone: Tone, outline: bool } }
props! { MarkerProps { text: Template, icon: Text, look: MarkerLook } }
props! { AlertProps { title: Template, text: Template, tone: Tone } }
props! { ProgressProps { value: Mapping, label: Template } }
props! { DetailItem { label: Template, value: Template } }
props! {
    DescriptionListProps { items: Vec<DetailItem>, columns: Option<u8> }
}
props! {
    /// One number that matters, with what it is and how it changed.
    StatProps { label: Template, value: Template, hint: Template, icon: Text, tone: Tone }
}
props! { ChartSeries { field: Text, label: Text, color: Option<ChartColor> } }
props! {
    /// Settings shared by every chart. A pie chart uses the first series.
    ChartProps {
        title: Template, rows: Option<Binding>, x: Text, series: Vec<ChartSeries>, curve: Curve, hide_legend: bool,
        hide_grid: bool, donut: bool, empty: Template,
    }
}
props! {
    /// Something to press that belongs to a table: in its toolbar or on each row.
    ActionItem { label: Template, icon: Text, look: ButtonLook, on_click: Option<ActionRef> }
}
props! {
    TableColumn {
        field: Text, label: Text, format: ColumnFormat, width: Option<Width>, align: Option<TextAlign>, sortable: bool,
    }
}
props! {
    DataTableProps {
        title: Template, rows: Option<Binding>, columns: Vec<TableColumn>, searchable: bool, toolbar: Vec<ActionItem>,
        row_actions: Vec<ActionItem>, on_row_click: Option<ActionRef>, empty: Template,
        /// Adds a checkbox to every row. Bulk actions do so too.
        selectable: bool,
        /// What can be done with the selected rows. An action reads them as `{{ item.rows }}`, and how many
        /// there are as `{{ item.count }}`. A workflow without an input gets `{ "rows": [ … ] }`.
        bulk_actions: Vec<ActionItem>,
        /// The field that tells rows apart, so that a selection outlives a reload. `id` when it is empty.
        row_key: Text,
    }
}
props! {
    ListProps {
        rows: Option<Binding>, title: Template, description: Template, searchable: bool, on_click: Option<ActionRef>,
        empty: Template,
    }
}
props! {
    /// Draws its children once for every row. `{{ item.… }}` reads the row.
    RepeaterProps { rows: Option<Binding>, columns: Columns, empty: Template }
}
props! {
    FormProps {
        columns: Option<u8>, submit: Template, on_submit: Option<ActionRef>,
    }
}
props! {
    /// A label, help and room for a message around one control.
    FieldProps { label: Template, description: Template, wide: bool }
}
props! { ChoiceOption { value: Value, label: Text } }
props! {
    /// Settings shared by every form control. The ones a control has no use for are ignored.
    ControlProps {
        /// The key of its value in `{{ form.… }}`.
        name: Text,
        /// What it is for. The label of the field around it when empty.
        label: Template,
        placeholder: Template,
        default: Mapping,
        required: bool,
        min: Option<f64>,
        max: Option<f64>,
        step: Option<f64>,
        min_length: Option<u32>,
        max_length: Option<u32>,
        lines: Option<u8>,
        options: Vec<ChoiceOption>,
        /// Rows to choose from, instead of `options`.
        option_rows: Option<Binding>,
        option_value: Text,
        option_label: Text,
        /// Runs when the value changes. `{{ value }}` is the new value.
        on_change: Option<ActionRef>,
    }
}
props! { ButtonProps { label: Template, icon: Text, look: ButtonLook, disabled: bool, on_click: Option<ActionRef> } }
props! {
    /// A widget from the host's registry, drawn from its template.
    WidgetProps { name: Text, inputs: Map<String, Value> }
}

/// What may go inside a component.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Accepts {
    Nothing,
    Anything,
    /// Only this component.
    Only(&'static str),
}

tokens! {
    /// The groups of the component palette.
    Category { Layout => "Layout", Charts => "Dashboard and charts", Data => "Data", Forms => "Forms", Display => "Display" }
}

/// What the palette and the navigator say about a component.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ComponentSpec {
    pub name: &'static str,
    pub label: &'static str,
    pub category: Category,
    /// The icon's file name in GPUI Kit's set.
    pub icon: &'static str,
    pub accepts: Accepts,
    /// The only component it can be placed in, if there is one.
    pub inside: Option<&'static str>,
}

macro_rules! components {
    ($($variant:ident($props:ty) = $name:literal, $label:literal, $category:ident, $icon:literal, $accepts:expr, $inside:expr;)+) => {
        /// A component and its settings.
        #[derive(Clone, Debug, PartialEq)]
        #[non_exhaustive]
        pub enum NodeKind { $($variant($props)),+ }

        /// Every component, in palette order.
        pub const COMPONENTS: &[ComponentSpec] = &[$(ComponentSpec {
            name: $name, label: $label, category: Category::$category, icon: $icon, accepts: $accepts, inside: $inside,
        }),+];

        impl NodeKind {
            /// Reads a component by name. `Ok(None)` when there is no component with that name.
            fn read(component: &str, props: Value) -> Result<Option<Self>, serde_json::Error> {
                Ok(Some(match component {
                    $($name => Self::$variant(serde_json::from_value(props)?),)+
                    _ => return Ok(None),
                }))
            }

            /// The component's name in JSON, which is its name in GPUI Kit.
            pub fn component(&self) -> &'static str {
                match self { $(Self::$variant(_) => $name),+ }
            }

            /// Its settings as JSON, without the ones left at their default.
            pub fn props_json(&self) -> Value {
                match self { $(Self::$variant(props) => serde_json::to_value(props)),+ }
                    .unwrap_or_else(|_| Value::Object(Map::new()))
            }
        }
    };
}

components! {
    VFlex(NoProps) = "v_flex", "Column", Layout, "rows-3", Accepts::Anything, None;
    HFlex(NoProps) = "h_flex", "Row", Layout, "columns-3", Accepts::Anything, None;
    Grid(GridProps) = "grid", "Grid", Layout, "layout-grid", Accepts::Anything, None;
    GroupBox(TitledProps) = "GroupBox", "Group box", Layout, "square", Accepts::Anything, None;
    Tabs(TabsProps) = "Tabs", "Tabs", Layout, "panel-top", Accepts::Only("Tab"), None;
    Tab(SectionProps) = "Tab", "Tab", Layout, "panel-top", Accepts::Anything, Some("Tabs");
    Resizable(ResizableProps) = "Resizable", "Split panes", Layout, "panel-left", Accepts::Anything, None;
    Accordion(NoProps) = "Accordion", "Accordion", Layout, "list-collapse", Accepts::Only("AccordionItem"), None;
    AccordionItem(SectionProps) = "AccordionItem", "Section", Layout, "list-collapse", Accepts::Anything, Some("Accordion");
    Collapsible(SectionProps) = "Collapsible", "Collapsible", Layout, "chevrons-up-down", Accepts::Anything, None;
    Divider(DividerProps) = "divider", "Divider", Layout, "minus", Accepts::Nothing, None;
    Spacer(SpacerProps) = "spacer", "Spacer", Layout, "move-vertical", Accepts::Nothing, None;
    Stat(StatProps) = "Stat", "Stat card", Charts, "gauge", Accepts::Nothing, None;
    AreaChart(ChartProps) = "AreaChart", "Area chart", Charts, "chart-area", Accepts::Nothing, None;
    BarChart(ChartProps) = "BarChart", "Bar chart", Charts, "chart-column", Accepts::Nothing, None;
    LineChart(ChartProps) = "LineChart", "Line chart", Charts, "chart-line", Accepts::Nothing, None;
    PieChart(ChartProps) = "PieChart", "Pie chart", Charts, "chart-pie", Accepts::Nothing, None;
    RadarChart(ChartProps) = "RadarChart", "Radar chart", Charts, "radar", Accepts::Nothing, None;
    DataTable(DataTableProps) = "DataTable", "Data table", Data, "table", Accepts::Nothing, None;
    List(ListProps) = "List", "List", Data, "list", Accepts::Nothing, None;
    Repeater(RepeaterProps) = "Repeater", "Repeater", Data, "copy", Accepts::Anything, None;
    DescriptionList(DescriptionListProps) = "DescriptionList", "Details", Data, "list-tree", Accepts::Nothing, None;
    Form(FormProps) = "Form", "Form", Forms, "clipboard-list", Accepts::Anything, None;
    Field(FieldProps) = "Field", "Field", Forms, "text-cursor-input", Accepts::Anything, None;
    Input(ControlProps) = "Input", "Text input", Forms, "text-cursor-input", Accepts::Nothing, None;
    Textarea(ControlProps) = "Textarea", "Text area", Forms, "pilcrow", Accepts::Nothing, None;
    NumberInput(ControlProps) = "NumberInput", "Number input", Forms, "hash", Accepts::Nothing, None;
    Select(ControlProps) = "Select", "Select", Forms, "chevrons-up-down", Accepts::Nothing, None;
    Combobox(ControlProps) = "Combobox", "Combobox", Forms, "search", Accepts::Nothing, None;
    Checkbox(ControlProps) = "Checkbox", "Checkbox", Forms, "square-check", Accepts::Nothing, None;
    Switch(ControlProps) = "Switch", "Switch", Forms, "toggle-left", Accepts::Nothing, None;
    RadioGroup(ControlProps) = "RadioGroup", "Radio group", Forms, "circle-dot", Accepts::Nothing, None;
    DatePicker(ControlProps) = "DatePicker", "Date picker", Forms, "calendar", Accepts::Nothing, None;
    TimeField(ControlProps) = "TimeField", "Time field", Forms, "clock", Accepts::Nothing, None;
    Slider(ControlProps) = "Slider", "Slider", Forms, "sliders-horizontal", Accepts::Nothing, None;
    Button(ButtonProps) = "Button", "Button", Forms, "mouse-pointer-click", Accepts::Nothing, None;
    Heading(LabelProps) = "heading", "Heading", Display, "heading", Accepts::Nothing, None;
    Label(LabelProps) = "text", "Text", Display, "type", Accepts::Nothing, None;
    TextView(TextViewProps) = "TextView", "Rich text", Display, "file-text", Accepts::Nothing, None;
    Image(ImageProps) = "image", "Image", Display, "image", Accepts::Nothing, None;
    Icon(IconProps) = "Icon", "Icon", Display, "star", Accepts::Nothing, None;
    Badge(BadgeProps) = "Badge", "Badge", Display, "bell-dot", Accepts::Anything, None;
    Tag(TagProps) = "Tag", "Tag", Display, "tag", Accepts::Nothing, None;
    Marker(MarkerProps) = "Marker", "Marker", Display, "bookmark", Accepts::Nothing, None;
    Alert(AlertProps) = "Alert", "Alert", Display, "triangle-alert", Accepts::Nothing, None;
    Progress(ProgressProps) = "Progress", "Progress", Display, "loader", Accepts::Nothing, None;
    ProgressCircle(ProgressProps) = "ProgressCircle", "Progress circle", Display, "loader-circle", Accepts::Nothing, None;
    Widget(WidgetProps) = "Widget", "Widget", Display, "puzzle", Accepts::Anything, None;
    Slot(NoProps) = "Slot", "Slot", Layout, "square-dashed", Accepts::Nothing, None;
}

/// Looks a component up by its JSON name.
pub fn component_spec(name: &str) -> Option<&'static ComponentSpec> {
    COMPONENTS.iter().find(|spec| spec.name == name)
}

/// Why a node could not be read, and which one.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{node}: {reason}")]
pub struct NodeError {
    pub node: Text,
    pub reason: String,
}

/// One node: a component, its look, and what is inside it. Children are shared, so an edited copy of
/// a page only copies the nodes from the root to the edit.
#[derive(Clone, Debug)]
pub struct Node {
    pub id: NodeId,
    /// What the navigator calls it, when someone named it.
    pub name: Text,
    /// Hidden nodes stay in the page but are not drawn.
    pub hidden: bool,
    pub visible_when: Option<Condition>,
    pub style: StyleTokens,
    pub kind: NodeKind,
    pub children: Vec<Arc<Node>>,
}

/// Two versions of a page share the nodes that did not change, so those are not looked into.
impl PartialEq for Node {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
            && self.name == other.name
            && self.hidden == other.hidden
            && self.visible_when == other.visible_when
            && self.style == other.style
            && self.kind == other.kind
            && self.children.len() == other.children.len()
            && self.children.iter().zip(&other.children).all(|(a, b)| Arc::ptr_eq(a, b) || a == b)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawNode {
    #[serde(default)]
    id: Option<String>,
    component: String,
    #[serde(default)]
    name: Text,
    #[serde(default)]
    hidden: bool,
    #[serde(default)]
    visible_when: Option<Condition>,
    #[serde(default)]
    style: StyleTokens,
    #[serde(default)]
    props: Map<String, Value>,
    #[serde(default)]
    children: Vec<Value>,
}

impl Node {
    pub fn new(id: impl Into<NodeId>, kind: NodeKind) -> Self {
        Self {
            id: id.into(),
            name: Text::default(),
            hidden: false,
            visible_when: None,
            style: StyleTokens::default(),
            kind,
            children: Vec::new(),
        }
    }

    /// Reads a node and everything in it. A node without an id gets one from its place in the tree,
    /// so it is the same every time the page loads.
    pub fn from_json(value: Value) -> Result<Self, NodeError> {
        Self::read(value, "node")
    }

    pub(crate) fn read(value: Value, place: &str) -> Result<Self, NodeError> {
        let given = value.get("id").and_then(Value::as_str).unwrap_or(place).to_owned();
        let fail = |reason: String| NodeError { node: given.as_str().into(), reason };
        let raw: RawNode = serde_json::from_value(value).map_err(|error| fail(error.to_string()))?;
        let kind = NodeKind::read(&raw.component, Value::Object(raw.props))
            .map_err(|error| fail(error.to_string()))?
            .ok_or_else(|| fail(format!("there is no component '{}'", raw.component)))?;
        let children = raw
            .children
            .into_iter()
            .enumerate()
            .map(|(index, child)| Self::read(child, &format!("{place}-{index}")).map(Arc::new))
            .collect::<Result<_, _>>()?;
        Ok(Self {
            id: raw.id.filter(|id| !id.is_empty()).unwrap_or_else(|| place.to_owned()).into(),
            name: raw.name,
            hidden: raw.hidden,
            visible_when: raw.visible_when,
            style: raw.style,
            kind,
            children,
        })
    }

    pub fn to_json(&self) -> Value {
        let mut map = Map::new();
        map.insert("id".into(), self.id.as_str().into());
        map.insert("component".into(), self.kind.component().into());
        if !self.name.is_empty() {
            map.insert("name".into(), self.name.as_str().into());
        }
        if self.hidden {
            map.insert("hidden".into(), true.into());
        }
        if let Some(condition) = &self.visible_when {
            map.insert("visibleWhen".into(), serde_json::to_value(condition).unwrap_or_default());
        }
        if !self.style.is_empty() {
            map.insert("style".into(), serde_json::to_value(&self.style).unwrap_or_default());
        }
        let props = self.kind.props_json();
        if props.as_object().is_some_and(|props| !props.is_empty()) {
            map.insert("props".into(), props);
        }
        if !self.children.is_empty() {
            map.insert("children".into(), self.children.iter().map(|child| child.to_json()).collect());
        }
        Value::Object(map)
    }

    pub fn spec(&self) -> &'static ComponentSpec {
        component_spec(self.kind.component()).unwrap_or(&COMPONENTS[0])
    }

    /// What to call the node: its own name, else what it says, else its component.
    pub fn title(&self) -> Text {
        if !self.name.is_empty() {
            return self.name.clone();
        }
        let said = match &self.kind {
            NodeKind::Heading(props) | NodeKind::Label(props) => props.text.source().clone(),
            NodeKind::Button(props) => props.label.source().clone(),
            NodeKind::GroupBox(props) => props.title.source().clone(),
            NodeKind::Tab(props) | NodeKind::AccordionItem(props) | NodeKind::Collapsible(props) => {
                props.title.source().clone()
            }
            NodeKind::Stat(props) => props.label.source().clone(),
            NodeKind::Field(props) => props.label.source().clone(),
            NodeKind::Widget(props) => props.name.clone(),
            NodeKind::DataTable(props) => props.title.source().clone(),
            kind => match (kind.chart(), kind.control()) {
                (Some(chart), _) => chart.title.source().clone(),
                (_, Some(control)) => control.name.clone(),
                _ => Text::default(),
            },
        };
        if said.trim().is_empty() { self.spec().label.into() } else { said }
    }

    /// Calls `visit` for this node and everything in it, parents first.
    pub fn walk<'a>(self: &'a Arc<Self>, visit: &mut dyn FnMut(&'a Arc<Node>)) {
        visit(self);
        for child in &self.children {
            child.walk(visit);
        }
    }

    /// Whether `component` can be placed directly in this node.
    pub fn accepts(&self, component: &str) -> bool {
        let inside = component_spec(component).and_then(|spec| spec.inside);
        match self.spec().accepts {
            Accepts::Nothing => false,
            Accepts::Only(only) => only == component,
            Accepts::Anything => inside.is_none_or(|parent| parent == self.kind.component()),
        }
    }
}

impl NodeKind {
    /// Reads a component by name with the given settings.
    pub fn from_parts(component: &str, props: Value) -> Result<Self, String> {
        Self::read(component, props)
            .map_err(|error| error.to_string())?
            .ok_or_else(|| format!("there is no component '{component}'"))
    }

    /// The settings of a form control, when this is one.
    pub fn control(&self) -> Option<&ControlProps> {
        match self {
            Self::Input(props)
            | Self::Textarea(props)
            | Self::NumberInput(props)
            | Self::Select(props)
            | Self::Combobox(props)
            | Self::Checkbox(props)
            | Self::Switch(props)
            | Self::RadioGroup(props)
            | Self::DatePicker(props)
            | Self::TimeField(props)
            | Self::Slider(props) => Some(props),
            _ => None,
        }
    }

    pub fn chart(&self) -> Option<&ChartProps> {
        match self {
            Self::AreaChart(props)
            | Self::BarChart(props)
            | Self::LineChart(props)
            | Self::PieChart(props)
            | Self::RadarChart(props) => Some(props),
            _ => None,
        }
    }

    /// The rows this repeats over or charts.
    pub fn rows(&self) -> Option<&Binding> {
        match self {
            Self::DataTable(props) => props.rows.as_ref(),
            Self::List(props) => props.rows.as_ref(),
            Self::Repeater(props) => props.rows.as_ref(),
            kind => match kind.control() {
                Some(control) => control.option_rows.as_ref(),
                None => kind.chart()?.rows.as_ref(),
            },
        }
    }

    /// Whether drawing it needs a value that lives as long as the node: a control, table or chart.
    pub fn is_stateful(&self) -> bool {
        self.control().is_some()
            || self.chart().is_some()
            || matches!(
                self,
                Self::DataTable(_)
                    | Self::List(_)
                    | Self::Repeater(_)
                    | Self::Tabs(_)
                    | Self::Accordion(_)
                    | Self::Collapsible(_)
                    | Self::Form(_)
            )
    }

    /// Every action, with the name of the setting that holds it.
    pub fn actions(&self) -> Vec<(ActionSlot, &ActionRef)> {
        fn one(slot: ActionSlot, action: &Option<ActionRef>) -> Vec<(ActionSlot, &ActionRef)> {
            action.iter().map(|action| (slot, action)).collect()
        }
        fn items(slot: fn(u16) -> ActionSlot, items: &[ActionItem]) -> impl Iterator<Item = (ActionSlot, &ActionRef)> {
            items.iter().enumerate().filter_map(move |(index, item)| Some((slot(index as u16), item.on_click.as_ref()?)))
        }
        match self {
            Self::Button(props) => one(ActionSlot::Click, &props.on_click),
            Self::Form(props) => one(ActionSlot::Submit, &props.on_submit),
            Self::List(props) => one(ActionSlot::Click, &props.on_click),
            Self::DataTable(props) => items(ActionSlot::Toolbar, &props.toolbar)
                .chain(items(ActionSlot::Row, &props.row_actions))
                .chain(items(ActionSlot::Bulk, &props.bulk_actions))
                .chain(props.on_row_click.iter().map(|action| (ActionSlot::Click, action)))
                .collect(),
            kind => kind.control().map(|control| one(ActionSlot::Change, &control.on_change)).unwrap_or_default(),
        }
    }

    pub fn action(&self, slot: ActionSlot) -> Option<&ActionRef> {
        self.actions().into_iter().find(|(found, _)| *found == slot).map(|(_, action)| action)
    }

    /// Calls `visit` for every text that is drawn, with a name that is unique in the node.
    ///
    /// The texts of a list are left out: it draws one per row and keeps those itself.
    pub fn visit_templates<'a>(&'a self, visit: &mut dyn FnMut(FieldKey, &'a Template)) {
        let mut one = |name: &'static str, template: &'a Template| visit(FieldKey(name, 0), template);
        match self {
            Self::GroupBox(props) => one("title", &props.title),
            Self::Tab(props) | Self::AccordionItem(props) | Self::Collapsible(props) => one("title", &props.title),
            Self::Divider(props) => one("label", &props.label),
            Self::Heading(props) | Self::Label(props) => one("text", &props.text),
            Self::TextView(props) => one("text", &props.text),
            Self::Image(props) => {
                one("src", &props.src);
                one("alt", &props.alt);
                one("caption", &props.caption);
            }
            Self::Tag(props) => one("text", &props.text),
            Self::Marker(props) => one("text", &props.text),
            Self::Alert(props) => {
                one("title", &props.title);
                one("text", &props.text);
            }
            Self::Progress(props) | Self::ProgressCircle(props) => one("label", &props.label),
            Self::DescriptionList(props) => {
                for (index, item) in props.items.iter().enumerate() {
                    visit(FieldKey("item_label", index as u16), &item.label);
                    visit(FieldKey("item_value", index as u16), &item.value);
                }
            }
            Self::Stat(props) => {
                one("label", &props.label);
                one("value", &props.value);
                one("hint", &props.hint);
            }
            Self::DataTable(props) => {
                one("title", &props.title);
                one("empty", &props.empty);
                for (index, item) in props.toolbar.iter().enumerate() {
                    visit(FieldKey("toolbar", index as u16), &item.label);
                }
                for (index, item) in props.row_actions.iter().enumerate() {
                    visit(FieldKey("row_action", index as u16), &item.label);
                }
                for (index, item) in props.bulk_actions.iter().enumerate() {
                    visit(FieldKey("bulk_action", index as u16), &item.label);
                }
            }
            Self::List(props) => one("empty", &props.empty),
            Self::Repeater(props) => one("empty", &props.empty),
            Self::Form(props) => one("submit", &props.submit),
            Self::Field(props) => {
                one("label", &props.label);
                one("description", &props.description);
            }
            Self::Button(props) => one("label", &props.label),
            kind => {
                if let Some(chart) = kind.chart() {
                    one("title", &chart.title);
                    one("empty", &chart.empty);
                } else if let Some(control) = kind.control() {
                    one("label", &control.label);
                    one("placeholder", &control.placeholder);
                }
            }
        }
    }

    /// The number this shows, when it shows one.
    pub fn number(&self) -> Option<&Mapping> {
        match self {
            Self::Badge(props) => Some(&props.count),
            Self::Progress(props) | Self::ProgressCircle(props) => Some(&props.value),
            _ => None,
        }
    }

    /// The scopes that what this draws depends on.
    pub fn drawn_scopes(&self) -> ScopeSet {
        let mut set = self.number().map(Mapping::scopes).unwrap_or_default();
        self.visit_templates(&mut |_, template| set = set.union(template.scopes()));
        set
    }
}

/// Names one text of a node: its setting, and which one when the setting is a list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FieldKey(pub &'static str, pub u16);

/// Which of a node's actions is meant.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ActionSlot {
    Click,
    Submit,
    Change,
    Toolbar(u16),
    Row(u16),
    /// On the selected rows of a table.
    Bulk(u16),
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::HashSet;

    #[test]
    fn every_component_reads_without_settings_and_writes_itself_back() {
        for spec in COMPONENTS {
            let node = json!({ "id": "a", "component": spec.name });
            let parsed = Node::from_json(node.clone()).unwrap();
            assert_eq!(parsed.spec().name, spec.name);
            // Grids and repeaters have columns by default, which are not written either.
            assert_eq!(parsed.to_json(), node, "{}", spec.name);
        }
        let names: HashSet<&str> = COMPONENTS.iter().map(|spec| spec.name).collect();
        assert_eq!(names.len(), COMPONENTS.len());
    }

    #[test]
    fn mistakes_name_the_node() {
        let error = |node: Value| Node::from_json(node).unwrap_err().to_string();
        assert_eq!(error(json!({ "id": "a", "component": "Marquee" })), "a: there is no component 'Marquee'");
        let nested = json!({ "component": "v_flex", "children": [{ "component": "Button", "props": { "onclick": 1 } }] });
        assert!(error(nested).starts_with("node-0: unknown field `onclick`"));
        assert!(error(json!({ "id": "b", "component": "text", "props": { "text": "{{ nope }}" } })).contains("nope"));
    }

    #[test]
    fn nodes_without_ids_get_the_same_ones_every_time() {
        let page = json!({ "component": "v_flex", "children": [{ "component": "text" }, { "component": "text" }] });
        let first = Node::from_json(page.clone()).unwrap();
        assert_eq!(first, Node::from_json(page).unwrap());
        assert_eq!(first.children[1].id.as_str(), "node-1");
    }

    #[test]
    fn structure_is_enforced() {
        let node = |component: &str| Node::from_json(json!({ "component": component })).unwrap();
        assert!(node("Tabs").accepts("Tab"));
        assert!(!node("Tabs").accepts("text"));
        assert!(!node("v_flex").accepts("Tab"));
        assert!(node("v_flex").accepts("DataTable"));
        assert!(!node("Button").accepts("text"));
    }

    #[test]
    fn a_table_lists_all_its_actions() {
        let table = Node::from_json(json!({ "component": "DataTable", "props": {
            "toolbar": [{ "label": "New", "onClick": { "type": "open", "overlay": "new" } }],
            "rowActions": [{ "label": "Off" }, { "label": "Delete", "onClick": { "type": "close" } }],
            "bulkActions": [{ "label": "Archive", "onClick": { "type": "refresh" } }],
            "onRowClick": { "type": "refresh" },
        } }))
        .unwrap();
        let slots: Vec<ActionSlot> = table.kind.actions().into_iter().map(|(slot, _)| slot).collect();
        assert_eq!(slots, [ActionSlot::Toolbar(0), ActionSlot::Row(1), ActionSlot::Bulk(0), ActionSlot::Click]);
        assert_eq!(table.kind.action(ActionSlot::Row(1)), Some(&ActionRef::Close));
        assert_eq!(table.kind.action(ActionSlot::Row(0)), None);
    }
}
