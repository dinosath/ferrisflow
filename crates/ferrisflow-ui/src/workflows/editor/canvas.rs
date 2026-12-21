//! The node canvas of a workflow: its tasks as cards, the links between them, and the controls
//! that add, move, connect, duplicate, switch off and delete them.
//!
//! Every change is written back into the definition text, so the JSON view, Check and Save see
//! exactly what the canvas did. The rules live in `ferrisflow_client::ows_canvas`.

use super::node_form::NodeForm;
use super::{EditorView, WorkflowEditor};
use crate::parts;
use ferrisflow_client::ows_canvas::{self as oc, TASK_KINDS};
use gpui_kit::assets::IconName;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::{
    ActiveTheme as _, WindowExt as _,
    alert::Alert,
    button::{Button, ButtonVariants as _},
    dialog::DialogButtonProps,
    form::Field,
    h_flex,
    input::{Input, InputState, Textarea, TextareaState},
    notification::NotificationType,
    scroll::ScrollableElement as _,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AppContext as _, Context, DragMoveEvent, InteractiveElement as _, IntoElement, ParentElement as _,
    PathBuilder, PinchEvent, ScrollEvent, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    canvas, div, point, px,
};
use serde_json::Value;

/// Size of one node card on the canvas, in pixels.
const NODE_WIDTH: f64 = 168.0;
const NODE_HEIGHT: f64 = 96.0;
/// The canvas is never smaller than this, so there is room to drop a node anywhere.
const MIN_WIDTH: f64 = 900.0;
const MIN_HEIGHT: f64 = 360.0;

/// The payload of a node being dragged to a new place on the canvas.
#[derive(Clone)]
pub(super) struct DraggedNode(pub String);

/// What the pointer carries while a node moves: a small label of the node's name.
pub(super) struct NodeChip(pub String);

impl gpui_kit::Render for NodeChip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded_md()
            .bg(cx.theme().background)
            .border_1()
            .border_color(cx.theme().border)
            .text_sm()
            .child(self.0.clone())
    }
}

impl WorkflowEditor {
    /// Ctrl (or Cmd) with the wheel over the canvas zooms it. It is a capture listener on the whole
    /// editor, registered before the page body: the body scrolls on a wheel event and would
    /// otherwise consume it before the canvas saw it. Pinch is handled on the canvas itself.
    pub(super) fn zoom_gesture_layer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let board = self.board_bounds.clone();
        let editor = cx.entity();
        canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                let (board, editor) = (board.clone(), editor.clone());
                window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                    if !phase.capture() || !(event.modifiers.control || event.modifiers.platform) {
                        return;
                    }
                    let Some(bounds) = board.get() else { return };
                    if !bounds.contains(&window.mouse_position()) {
                        return;
                    }
                    let up = f32::from(event.delta.pixel_delta(px(16.)).y);
                    if up == 0.0 {
                        return;
                    }
                    let change = if up > 0.0 { ZOOM_STEP } else { -ZOOM_STEP };
                    editor.update(cx, |this, cx| {
                        this.zoom = zoomed(this.zoom, change);
                        cx.notify();
                    });
                    cx.stop_propagation();
                });
            },
        )
        .absolute()
        .size_full()
    }

    /// The Definition field: the canvas or the JSON, whichever the person picked.
    pub(super) fn render_definition(&self, narrow: bool, cx: &mut Context<Self>) -> Field {
        // Painting the canvas records where it is; if it is not shown, no zoom should land on it.
        self.board_bounds.set(None);
        let canvas_selected = self.view == EditorView::Canvas;
        let picker = h_flex()
            .gap_2()
            .child(
                Button::new("definition-canvas")
                    .label("Canvas")
                    .when(canvas_selected, |button| button.primary())
                    .when(!canvas_selected, |button| button.outline())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.view = EditorView::Canvas;
                        cx.notify();
                    })),
            )
            .child(
                Button::new("definition-json")
                    .label("JSON")
                    .when(!canvas_selected, |button| button.primary())
                    .when(canvas_selected, |button| button.outline())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.view = EditorView::Json;
                        cx.notify();
                    })),
            );
        let body = if canvas_selected {
            self.render_canvas(narrow, cx)
        } else {
            super::code(cx, Textarea::new(&self.definition).aria_label("Workflow definition")).into_any_element()
        };
        Field::new().label("Definition").child(v_flex().gap_3().w_full().child(picker).child(body))
    }

    /// The canvas, its add buttons, the pending link, and the list of links.
    fn render_canvas(&self, narrow: bool, cx: &mut Context<Self>) -> AnyElement {
        let text = self.definition.read(cx).value().to_string();
        let doc = match oc::parse(&text) {
            Ok(doc) => doc,
            Err(message) => {
                return Alert::error("canvas-error", format!("{message} Fix the JSON, or use the JSON view."))
                    .into_any_element();
            }
        };
        let nodes = oc::nodes(&doc);
        let links = oc::connections(&doc);
        let muted = cx.theme().muted_foreground;

        let mut add = h_flex().flex_wrap().gap_1();
        for kind in TASK_KINDS {
            add = add.child(
                Button::new(SharedString::from(format!("add-node-{kind}")))
                    .outline()
                    .label(format!("+ {kind}"))
                    .tooltip(oc::node_description(kind))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        // A pending insert takes the kind; otherwise the node is added on its own.
                        match this.inserting.take() {
                            Some((from, to)) => {
                                this.edit_canvas(window, cx, move |doc| {
                                    oc::insert_node(doc, kind, &from, &to).map(|(doc, _)| doc)
                                });
                            }
                            None => {
                                this.edit_canvas(window, cx, |doc| oc::add_node(doc, kind).map(|(doc, _)| doc));
                            }
                        }
                    })),
            );
        }

        let mut column = v_flex().gap_3().w_full().child(add).child(self.render_triggers(cx));
        // Search finds nodes by name; each match opens that node's settings.
        let query = self.node_search.read(cx).value().trim().to_lowercase();
        column = column.child(Input::new(&self.node_search).w_64().aria_label("Search nodes"));
        if !query.is_empty() {
            let matches: Vec<&oc::Node> = nodes.iter().filter(|node| node.name.to_lowercase().contains(&query)).collect();
            if matches.is_empty() {
                column = column.child(div().text_sm().text_color(muted).child("No node has that name."));
            }
            let mut row = h_flex().gap_1().flex_wrap();
            for node in matches {
                let name = node.name.clone();
                row = row.child(
                    Button::new(SharedString::from(format!("open-node-{name}")))
                        .outline()
                        .label(format!("Open {name}"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_node_settings(name.clone(), window, cx)
                        })),
                );
            }
            column = column.child(row);
        }
        if let Some((from, to)) = self.inserting.clone() {
            column = column.child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().text_sm().text_color(muted).child(format!(
                        "Choose a kind above to put it between {from} and {to}."
                    )))
                    .child(
                        Button::new("cancel-insert")
                            .outline()
                            .label("Cancel")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.inserting = None;
                                cx.notify();
                            })),
                    ),
            );
        }
        if let Some(from) = self.connecting_from.clone() {
            column = column.child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().text_sm().text_color(muted).child(format!(
                        "Connecting from {from}. Press Connect on the node it should feed."
                    )))
                    .child(
                        Button::new("cancel-connection")
                            .outline()
                            .label("Cancel")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.connecting_from = None;
                                cx.notify();
                            })),
                    ),
            );
        }

        if !links.is_empty() {
            let mut list = v_flex().gap_1().child(div().text_sm().text_color(muted).child("Connections"));
            for (from, to) in &links {
                list = list.child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(div().text_sm().child(format!("{from} → {to}")))
                        .child({
                            let (from_owned, to_owned) = (from.clone(), to.clone());
                            Button::new(SharedString::from(format!("insert-link-{from}-{to}")))
                                .ghost()
                                .icon(IconName::Plus)
                                .tooltip(format!("Insert a node into {from} → {to}"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.inserting = Some((from_owned.clone(), to_owned.clone()));
                                    cx.notify();
                                }))
                        })
                        .child({
                            let (from_owned, to_owned) = (from.clone(), to.clone());
                            Button::new(SharedString::from(format!("delete-link-{from}-{to}")))
                                .ghost()
                                .icon(IconName::Unlink)
                                .tooltip(format!("Delete connection {from} → {to}"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let (from, to) = (from_owned.clone(), to_owned.clone());
                                    this.edit_canvas(window, cx, move |doc| Ok(oc::disconnect(doc, &from, &to)));
                                }))
                        }),
                );
            }
            column = column.child(list);
        }
        if !nodes.is_empty() {
            column = column.child(
                h_flex()
                    .gap_1()
                    .items_center()
                    .child(
                        Button::new("zoom-out")
                            .outline()
                            .label("Zoom out")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.zoom = (this.zoom - ZOOM_STEP).max(MIN_ZOOM);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("zoom-in")
                            .outline()
                            .label("Zoom in")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.zoom = (this.zoom + ZOOM_STEP).min(MAX_ZOOM);
                                cx.notify();
                            })),
                    )
                    .child({
                        let fit = fit_zoom(&nodes);
                        Button::new("fit-workflow")
                            .outline()
                            .label("Fit workflow")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.zoom = fit;
                                cx.notify();
                            }))
                    })
                    .child(
                        Button::new("reset-view")
                            .ghost()
                            .label("Reset view")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.zoom = 100;
                                cx.notify();
                            })),
                    )
                    .child({
                        // Recorded for the end-to-end tests, which read the zoom level as text.
                        let level = format!("{}%", self.zoom);
                        div().text_sm().text_color(muted).child(level.clone()).test_text(level)
                    }),
            );
        }
        if nodes.is_empty() {
            return column
                .child(div().text_sm().text_color(muted).child("No nodes yet. Add one above to start the workflow."))
                .into_any_element();
        }

        // A phone has no room to drag nodes about, so the steps are a list to edit one by one.
        if narrow {
            return column.child(self.steps_list(&nodes, cx)).into_any_element();
        }

        let scale = self.zoom as f64 / 100.0;
        let (width, height) = canvas_size(&nodes);
        let positions: Vec<(String, (f64, f64))> = nodes
            .iter()
            .map(|node| {
                let at = match &self.moving {
                    // A preview only counts while a drag is in progress; a drop elsewhere leaves none behind.
                    Some((name, position)) if *name == node.name && cx.has_active_drag() => *position,
                    _ => node.position,
                };
                (node.name.clone(), at)
            })
            .collect();
        let segments: Vec<((f32, f32), (f32, f32))> = links
            .iter()
            .filter_map(|(from, to)| {
                let source = position_of(&positions, oc::split_connection_source(from).0)?;
                let target = position_of(&positions, to)?;
                Some((
                    (((source.0 + NODE_WIDTH) * scale) as f32, ((source.1 + NODE_HEIGHT / 2.0) * scale) as f32),
                    ((target.0 * scale) as f32, ((target.1 + NODE_HEIGHT / 2.0) * scale) as f32),
                ))
            })
            .collect();
        let line_color = cx.theme().muted_foreground;

        let board_bounds = self.board_bounds.clone();
        let mut board = div()
            .id("ows-canvas")
            .relative()
            .w(px((width * scale) as f32))
            .h(px((height * scale) as f32))
            .rounded_md()
            .bg(cx.theme().muted)
            .on_drag_move(cx.listener(move |this, event: &DragMoveEvent<DraggedNode>, _, cx| {
                let name = event.drag(cx).0.clone();
                let bounds = event.bounds.origin;
                let x = f32::from(event.event.position.x - bounds.x) as f64 / scale - NODE_WIDTH / 2.0;
                let y = f32::from(event.event.position.y - bounds.y) as f64 / scale - NODE_HEIGHT / 2.0;
                this.moving = Some((name, (x.max(0.0), y.max(0.0))));
                cx.notify();
            }))
            .on_drop(cx.listener(|this, dragged: &DraggedNode, window, cx| {
                let position = this.moving.take().map(|(_, position)| position);
                if let Some(position) = position {
                    let name = dragged.0.clone();
                    this.edit_canvas(window, cx, move |doc| Ok(oc::move_node(doc, &name, position)));
                }
            }))
            .on_pinch(cx.listener(|this, event: &PinchEvent, _, cx| {
                this.zoom = zoomed(this.zoom, (this.zoom as f32 * event.delta).round() as i32);
                cx.notify();
            }))
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, _| {
                        board_bounds.set(Some(bounds));
                        for (start, end) in &segments {
                            let path = link_path(*start, *end, bounds.origin);
                            if let Some(path) = path {
                                window.paint_path(path, line_color);
                            }
                        }
                    },
                )
                .absolute()
                .size_full(),
            );

        for (index, node) in nodes.iter().enumerate() {
            let (x, y) = positions[index].1;
            board = board.child(self.node_card(node, x * scale, y * scale, scale, cx));
        }

        column = column.child(
            div()
                .id("ows-canvas-scroll")
                .w_full()
                .h(px(420.))
                .overflow_scrollbar()
                .child(board),
        );

        column.into_any_element()
    }

    /// The steps as a list for a narrow window: each with its kind, its problem if the last check
    /// found one, and the controls to edit or delete it.
    fn steps_list(&self, nodes: &[oc::Node], cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        v_flex()
            .gap_2()
            .child(
                div()
                    .text_sm()
                    .text_color(muted)
                    .child("Steps. Open a wider window to arrange them on the canvas.")
                    .test_text("Steps. Open a wider window to arrange them on the canvas."),
            )
            .children(nodes.iter().map(|node| {
                let name = node.name.clone();
                let (edit, delete) = (name.clone(), name.clone());
                let issue = self.node_issues.get(&name).cloned();
                h_flex()
                    .id(SharedString::from(format!("step-{name}")))
                    .justify_between()
                    .gap_2()
                    .p_3()
                    .rounded(cx.theme().radius)
                    .border_1()
                    .border_color(if issue.is_some() { cx.theme().danger } else { cx.theme().border })
                    .child(
                        v_flex()
                            .min_w_0()
                            .child(div().font_weight(gpui_kit::FontWeight::SEMIBOLD).child(ferrisflow_client::runs::humanize(&name)))
                            .child(div().text_xs().text_color(muted).child(node.kind.clone()))
                            .when_some(issue, |column, issue| {
                                column.child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().danger)
                                        .child(issue.clone())
                                        .test_text(format!("Problem in {name}: {issue}")),
                                )
                            }),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .child(
                                Button::new(SharedString::from(format!("edit-step-{edit}")))
                                    .outline()
                                    .icon(IconName::Settings)
                                    .tooltip(format!("Edit {edit}"))
                                    .on_click(cx.listener({
                                        let edit = edit.clone();
                                        move |this, _, window, cx| this.open_node_settings(edit.clone(), window, cx)
                                    })),
                            )
                            .child(
                                Button::new(SharedString::from(format!("delete-step-{delete}")))
                                    .outline()
                                    .icon(IconName::Trash)
                                    .tooltip(format!("Delete {delete}"))
                                    .on_click(cx.listener({
                                        let delete = delete.clone();
                                        move |this, _, window, cx| {
                                            let target = delete.clone();
                                            this.edit_canvas(window, cx, move |doc| oc::delete_node(doc, &target));
                                        }
                                    })),
                            ),
                    )
            }))
            .into_any_element()
    }

    /// One node card: its name and kind, a handle to move it, and its controls.
    fn node_card(&self, node: &oc::Node, x: f64, y: f64, scale: f64, cx: &mut Context<Self>) -> AnyElement {
        let name = node.name.clone();
        let muted = cx.theme().muted_foreground;
        let connecting = self.connecting_from.clone();
        let is_source = connecting.as_deref() == Some(name.as_str());

        let mut actions = h_flex().gap_1().child(
            Button::new(SharedString::from(format!("drag-node-{name}")))
                .ghost()
                .icon(IconName::GripVertical)
                .tooltip(format!("Drag {name}")),
        );
        actions = actions.child({
            let target = name.clone();
            let (label, tooltip) = match &connecting {
                Some(from) if !is_source => (IconName::Link, format!("Connect {from} to {target}")),
                Some(_) => (IconName::Link, format!("Cancel connection from {target}")),
                None => (IconName::Link, format!("Connect {target}")),
            };
            Button::new(SharedString::from(format!("connect-node-{name}")))
                .ghost()
                .icon(label)
                .tooltip(tooltip)
                .on_click(cx.listener(move |this, _, window, cx| match this.connecting_from.clone() {
                    None => {
                        this.connecting_from = Some(target.clone());
                        cx.notify();
                    }
                    Some(from) if from == target => {
                        this.connecting_from = None;
                        cx.notify();
                    }
                    Some(from) => {
                        this.connecting_from = None;
                        let to = target.clone();
                        this.edit_canvas(window, cx, move |doc| oc::connect(doc, &from, &to));
                    }
                }))
        });
        actions = actions.child({
            let target = name.clone();
            Button::new(SharedString::from(format!("edit-node-{name}")))
                .ghost()
                .icon(IconName::Settings)
                .tooltip(format!("Edit {name}"))
                .on_click(cx.listener(move |this, _, window, cx| this.open_node_settings(target.clone(), window, cx)))
        });
        actions = actions.child({
            let target = name.clone();
            Button::new(SharedString::from(format!("duplicate-node-{name}")))
                .ghost()
                .icon(IconName::Copy)
                .tooltip(format!("Duplicate {name}"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    let target = target.clone();
                    this.edit_canvas(window, cx, move |doc| oc::duplicate_node(doc, &target).map(|(doc, _)| doc));
                }))
        });
        actions = actions.child({
            let target = name.clone();
            let (icon, tooltip, disabled) = if node.disabled {
                (IconName::Power, format!("Activate {name}"), false)
            } else {
                (IconName::CircleOff, format!("Deactivate {name}"), true)
            };
            Button::new(SharedString::from(format!("toggle-node-{name}")))
                .ghost()
                .icon(icon)
                .tooltip(tooltip)
                .on_click(cx.listener(move |this, _, window, cx| {
                    let target = target.clone();
                    this.edit_canvas(window, cx, move |doc| Ok(oc::set_disabled(doc, &target, disabled)));
                }))
        });
        actions = actions.child({
            let target = name.clone();
            Button::new(SharedString::from(format!("delete-node-{name}")))
                .ghost()
                .icon(IconName::Trash)
                .tooltip(format!("Delete {name}"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    let target = target.clone();
                    this.edit_canvas(window, cx, move |doc| oc::delete_node(doc, &target));
                }))
        });

        let issue = self.node_issues.get(&name).cloned();
        let drag_name = name.clone();
        let chip_name = name.clone();
        // The card says what the node was last, and whether it is switched off.
        let last = self
            .last_run
            .as_ref()
            .and_then(|run| run.logs.iter().find(|step| step.name == name))
            .map(|step| if super::logs::step_succeeded(&step.status) { " · ok" } else { " · failed" });
        let mut kind = node.kind.clone();
        if node.disabled {
            kind.push_str(" · off");
        }
        kind.push_str(last.unwrap_or_default());
        div()
            .id(SharedString::from(format!("ows-node-{name}")))
            .absolute()
            .left(px(x as f32))
            .top(px(y as f32))
            .w(px((NODE_WIDTH * scale) as f32))
            .h(px((NODE_HEIGHT * scale) as f32))
            .p_2()
            .rounded_md()
            .border_1()
            .border_color(if issue.is_some() {
                cx.theme().danger
            } else if is_source {
                cx.theme().primary
            } else {
                cx.theme().border
            })
            .bg(cx.theme().background)
            .on_drag(DraggedNode(drag_name), move |_, _, _, cx| {
                cx.new(|_| NodeChip(chip_name.clone()))
            })
            .child(
                div()
                    .text_sm()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .overflow_hidden()
                    .child(ferrisflow_client::runs::humanize(&name)),
            )
            .child(div().text_xs().text_color(muted).child(kind))
            .when_some(issue, |card, issue| {
                card.child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().danger)
                        .overflow_hidden()
                        .child(issue.clone())
                        .test_text(format!("Problem in {name}: {issue}")),
                )
            })
            .child(actions)
            .into_any_element()
    }

    /// Changes the definition through the canvas rules. Returns whether the change was made;
    /// a refused change says why.
    pub(super) fn edit_canvas(
        &mut self, window: &mut Window, cx: &mut Context<Self>,
        edit: impl FnOnce(&Value) -> Result<Value, String>,
    ) -> bool {
        let text = self.definition.read(cx).value().to_string();
        let applied = match oc::parse(&text) {
            Err(message) => {
                window.push_notification((NotificationType::Error, message), cx);
                false
            }
            Ok(doc) => match edit(&doc) {
                Ok(next) => {
                    let text = oc::to_text(&next);
                    self.definition.update(cx, |state, cx| state.set_value(text, window, cx));
                    true
                }
                Err(message) => {
                    window.push_notification((NotificationType::Warning, message), cx);
                    false
                }
            },
        };
        cx.notify();
        applied
    }

    /// Opens the settings of one node: its name, a form over its task, and the whole definition
    /// as JSON for anything the form leaves out.
    fn open_node_settings(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.definition.read(cx).value().to_string();
        // A node's definition is `{ kind: body, ...siblings }`, kept whole so nothing is lost on apply.
        let whole = oc::parse(&text)
            .ok()
            .and_then(|doc| oc::node_definition_text(&doc, &name))
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .and_then(|value| match value {
                Value::Object(object) => Some(object),
                _ => None,
            });
        let Some(whole) = whole else {
            window.push_notification((NotificationType::Error, "That node is not in the definition."), cx);
            return;
        };
        let node_name = cx.new(|cx| InputState::new(window, cx).placeholder("Name"));
        node_name.update(cx, |state, cx| state.set_value(name.clone(), window, cx));
        let form = NodeForm::new(&whole, window, cx);
        let original = serde_json::to_string_pretty(&Value::Object(whole)).unwrap_or_default();
        let advanced = cx.new(|cx| TextareaState::new(window, cx).rows(8));
        advanced.update(cx, |state, cx| state.set_value(original.clone(), window, cx));
        let mono = cx.theme().mono_font_family.clone();
        let editor = cx.entity();
        window.open_dialog(cx, move |dialog, _, _| {
            let (editor, node_name, advanced, form, old, mono, original) = (
                editor.clone(),
                node_name.clone(),
                advanced.clone(),
                form.clone(),
                name.clone(),
                mono.clone(),
                original.clone(),
            );
            dialog
                .title("Node settings")
                .w(px(560.))
                .child(
                    v_flex()
                        .gap_4()
                        .child(Field::new().label("Node name").child(Input::new(&node_name).aria_label("Node name")))
                        .child(form.render())
                        .child(
                            Field::new().label("Advanced JSON").child(
                                div().font_family(mono.clone()).child(Textarea::new(&advanced).aria_label("Node definition")),
                            ),
                        ),
                )
                .button_props(DialogButtonProps::default().ok_text("Apply"))
                .footer(parts::confirm_footer("Apply"))
                .on_ok(move |_, window, cx| {
                    let new_name = node_name.read(cx).value().trim().to_owned();
                    let edited = advanced.read(cx).value().to_string();
                    // Edits to the JSON win; otherwise the form decides the settings.
                    let definition = if edited.trim() == original.trim() {
                        form.collect(cx)
                    } else {
                        serde_json::from_str::<Value>(&edited).map_err(|error| format!("Invalid JSON: {error}"))
                    };
                    match definition {
                        Ok(definition) => {
                            editor.update(cx, |this, cx| this.apply_node_settings(&old, &new_name, definition, window, cx))
                        }
                        Err(message) => {
                            window.push_notification((NotificationType::Error, message), cx);
                            false
                        }
                    }
                })
        });
    }

    /// Renames the node if asked, then replaces its definition. Returns whether it was applied.
    fn apply_node_settings(
        &mut self, old: &str, new_name: &str, definition: Value, window: &mut Window, cx: &mut Context<Self>,
    ) -> bool {
        if !definition.is_object() {
            window.push_notification((NotificationType::Error, "The node definition must be a JSON object."), cx);
            return false;
        }
        let (old, new_name) = (old.to_owned(), new_name.to_owned());
        self.edit_canvas(window, cx, move |doc| {
            let renamed = oc::rename_node(doc, &old, &new_name)?;
            oc::set_node_definition(&renamed, &new_name, definition)
        })
    }
}

/// The area the canvas needs to show every node.
fn canvas_size(nodes: &[oc::Node]) -> (f64, f64) {
    let width = nodes.iter().map(|node| node.position.0 + NODE_WIDTH + 80.0).fold(MIN_WIDTH, f64::max);
    let height = nodes.iter().map(|node| node.position.1 + NODE_HEIGHT + 80.0).fold(MIN_HEIGHT, f64::max);
    (width, height)
}

fn position_of(positions: &[(String, (f64, f64))], name: &str) -> Option<(f64, f64)> {
    positions.iter().find(|(node, _)| node == name).map(|(_, position)| *position)
}

/// A smooth link from one port to another, drawn as a short polyline.
fn link_path(start: (f32, f32), end: (f32, f32), origin: gpui_kit::Point<gpui_kit::Pixels>) -> Option<gpui_kit::Path> {
    let (dx, _) = (end.0 - start.0, end.1 - start.1);
    let control = (dx.abs() * 0.45).max(35.0);
    let mut path = PathBuilder::stroke(px(2.));
    let offset = |x: f32, y: f32| point(origin.x + px(x), origin.y + px(y));
    path.move_to(offset(start.0, start.1));
    const STEPS: usize = 24;
    for step in 1..=STEPS {
        let t = step as f32 / STEPS as f32;
        let u = 1.0 - t;
        // Cubic Bézier from start to end, with horizontal handles.
        let c1 = (start.0 + control, start.1);
        let c2 = (end.0 - control, end.1);
        let x = u * u * u * start.0 + 3.0 * u * u * t * c1.0 + 3.0 * u * t * t * c2.0 + t * t * t * end.0;
        let y = u * u * u * start.1 + 3.0 * u * u * t * c1.1 + 3.0 * u * t * t * c2.1 + t * t * t * end.1;
        path.line_to(offset(x, y));
    }
    path.build().ok()
}

/// Zoom limits and the steps the buttons take, in percent.
const MIN_ZOOM: i32 = 40;
const MAX_ZOOM: i32 = 150;
const ZOOM_STEP: i32 = 10;
/// The part of the window the canvas is fitted into at its scroll area's size.
const VIEW_HEIGHT: f64 = 420.0;

/// The zoom after a change of `change` percent, kept within the limits.
fn zoomed(zoom: i32, change: i32) -> i32 {
    (zoom + change).clamp(MIN_ZOOM, MAX_ZOOM)
}

/// The zoom, in percent, that shows every node in the view without enlarging them.
fn fit_zoom(nodes: &[oc::Node]) -> i32 {
    if nodes.is_empty() {
        return 100;
    }
    let left = nodes.iter().map(|node| node.position.0).fold(f64::MAX, f64::min);
    let top = nodes.iter().map(|node| node.position.1).fold(f64::MAX, f64::min);
    let right = nodes.iter().map(|node| node.position.0 + NODE_WIDTH).fold(f64::MIN, f64::max);
    let bottom = nodes.iter().map(|node| node.position.1 + NODE_HEIGHT).fold(f64::MIN, f64::max);
    let width = (right - left + 80.0).max(360.0);
    let height = (bottom - top + 80.0).max(240.0);
    let zoom = (MIN_WIDTH / width).min(VIEW_HEIGHT / height).min(1.0) * 100.0;
    (zoom.round() as i32).clamp(MIN_ZOOM, 100)
}

#[cfg(test)]
mod zoom_tests {
    use super::*;

    fn node(x: f64, y: f64) -> oc::Node {
        oc::Node { name: format!("n{x}-{y}"), kind: "set".into(), disabled: false, position: (x, y) }
    }

    #[test]
    fn a_small_workflow_is_not_enlarged_to_fit() {
        assert_eq!(fit_zoom(&[node(40.0, 60.0)]), 100);
        assert_eq!(fit_zoom(&[]), 100);
    }

    #[test]
    fn a_spread_out_workflow_is_shrunk_to_fit_the_view() {
        let zoom = fit_zoom(&[node(40.0, 60.0), node(4000.0, 60.0)]);
        assert!((MIN_ZOOM..100).contains(&zoom), "got {zoom}");
        let tall = fit_zoom(&[node(40.0, 60.0), node(40.0, 3000.0)]);
        assert_eq!(tall, MIN_ZOOM, "the tallest workflow stops at the minimum zoom");
    }

    #[test]
    fn zooming_stops_at_the_limits() {
        assert_eq!(zoomed(100, ZOOM_STEP), 110);
        assert_eq!(zoomed(100, -ZOOM_STEP), 90);
        assert_eq!(zoomed(MAX_ZOOM, ZOOM_STEP), MAX_ZOOM);
        assert_eq!(zoomed(MIN_ZOOM, -ZOOM_STEP), MIN_ZOOM);
    }
}
