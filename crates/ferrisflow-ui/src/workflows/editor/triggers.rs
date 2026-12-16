//! Database triggers of a workflow: they start it when rows change in a table. Each one is listed
//! above the canvas and edited in a dialog, which can also listen for one test event.

use super::WorkflowEditor;
use crate::parts;
use ferrisflow_client::ows_canvas as oc;
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    dialog::DialogButtonProps,
    form::Field,
    h_flex,
    input::{Input, InputState},
    switch::Switch,
    v_flex,
};
use gpui_kit::{
    AnyElement, AppContext as _, Context, IntoElement, ParentElement as _, SharedString,
    Styled as _, Window, div, px,
};
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The row events a database trigger can start on.
const EVENTS: [&str; 3] = ["INSERT", "UPDATE", "DELETE"];

impl WorkflowEditor {
    /// The triggers, each with its controls, and the button that adds one.
    pub(super) fn render_triggers(&self, cx: &mut Context<Self>) -> AnyElement {
        let text = self.definition.read(cx).value().to_string();
        let Ok(doc) = oc::parse(&text) else { return div().into_any_element() };
        let muted = cx.theme().muted_foreground;
        let mut column = v_flex().gap_2().child(
            h_flex().gap_2().items_center().child(
                Button::new("add-database-trigger")
                    .outline()
                    .icon(IconName::Plus)
                    .label("Database trigger")
                    .tooltip("Start this workflow when rows change in a table")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.edit_canvas(window, cx, |doc| Ok(oc::add_database_trigger(doc)));
                    })),
            ),
        );
        for (index, trigger) in oc::triggers(&doc).iter().enumerate() {
            let name = trigger["name"].as_str().unwrap_or("Database Trigger").to_owned();
            let table = trigger["table"].as_str().unwrap_or_default().to_owned();
            let summary = if table.is_empty() { "No table chosen".to_owned() } else { format!("on {table}") };
            column = column.child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().text_sm().font_weight(gpui_kit::FontWeight::SEMIBOLD).child(name.clone()))
                    .child(div().text_sm().text_color(muted).child(summary))
                    .child(
                        Button::new(SharedString::from(format!("edit-trigger-{index}")))
                            .ghost()
                            .icon(IconName::Settings)
                            .tooltip(format!("Edit trigger {name}"))
                            .on_click(cx.listener(move |this, _, window, cx| this.open_trigger_settings(index, window, cx))),
                    )
                    .child(
                        Button::new(SharedString::from(format!("remove-trigger-{index}")))
                            .ghost()
                            .icon(IconName::Trash)
                            .tooltip(format!("Remove trigger {name}"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.edit_canvas(window, cx, move |doc| oc::remove_trigger(doc, index));
                            })),
                    ),
            );
        }
        column.into_any_element()
    }

    /// The dialog for one trigger: its name, the table, the events, and a test listen.
    fn open_trigger_settings(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.definition.read(cx).value().to_string();
        let Some(trigger) = oc::parse(&text).ok().and_then(|doc| oc::triggers(&doc).get(index).cloned()) else {
            window.push_notification(
                (gpui_kit::component::notification::NotificationType::Error, "That trigger is not in the definition."),
                cx,
            );
            return;
        };
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Name"));
        name.update(cx, |state, cx| {
            state.set_value(trigger["name"].as_str().unwrap_or("Database Trigger").to_owned(), window, cx)
        });
        let table = cx.new(|cx| InputState::new(window, cx).placeholder("Table"));
        table.update(cx, |state, cx| {
            state.set_value(trigger["table"].as_str().unwrap_or_default().to_owned(), window, cx)
        });
        let chosen: Vec<bool> = EVENTS
            .iter()
            .map(|event| {
                trigger["events"]
                    .as_array()
                    .map_or(true, |events| events.iter().any(|value| value.as_str() == Some(event)))
            })
            .collect();
        let flags: Rc<Vec<Rc<Cell<bool>>>> = Rc::new(chosen.iter().map(|on| Rc::new(Cell::new(*on))).collect());
        let output: Rc<RefCell<String>> = Rc::new(RefCell::new(String::new()));
        // The tables of the connected database, offered as choices. They arrive after the dialog opens.
        let tables: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
        let backend = self.backend.clone();
        let loaded = tables.clone();
        self._tables_task = Some(cx.spawn_in(window, async move |this, cx| {
            let found = backend.database_tables().await.map(|found| found.tables).unwrap_or_default();
            *loaded.borrow_mut() = found;
            this.update_in(cx, |_, window, cx| {
                window.refresh();
                cx.notify();
            })
            .ok();
        }));
        let muted = cx.theme().muted_foreground;
        let editor = cx.entity();
        window.open_dialog(cx, move |dialog, _, _| {
            let (editor, name, table, flags, output, muted, tables) =
                (editor.clone(), name.clone(), table.clone(), flags.clone(), output.clone(), muted, tables.clone());
            let mut events = h_flex().gap_4().flex_wrap();
            for (position, event) in EVENTS.iter().enumerate() {
                let flag = flags[position].clone();
                events = events.child(
                    Switch::new(SharedString::from(format!("trigger-{event}")))
                        .label(*event)
                        .accessibility_label(*event)
                        .checked(flag.get())
                        .on_change(move |checked: &bool, _, _| flag.set(*checked)),
                );
            }
            let listen_table = table.clone();
            let listen_output = output.clone();
            dialog
                .title("Database trigger")
                .w(px(560.))
                .child(
                    v_flex()
                        .gap_4()
                        .child(Field::new().label("Trigger name").child(Input::new(&name).aria_label("Trigger name")))
                        .child(Field::new().label("Table").child(Input::new(&table).aria_label("Trigger table")))
                        .child(
                            h_flex().gap_1().flex_wrap().children(tables.borrow().iter().map(|choice| {
                                let (choice_text, table) = (choice.clone(), table.clone());
                                Button::new(SharedString::from(format!("use-table-{choice}")))
                                    .outline()
                                    .label(format!("Use {choice}"))
                                    .on_click(move |_, window, cx| {
                                        let choice_text = choice_text.clone();
                                        table.update(cx, |state, cx| state.set_value(choice_text, window, cx));
                                    })
                            })),
                        )
                        .child(Field::new().label("Events").child(events))
                        .child(
                            v_flex()
                                .gap_2()
                                .child(
                                    Button::new("listen-trigger")
                                        .outline()
                                        .label("Listen for test event")
                                        .on_click({
                                            let editor = editor.clone();
                                            move |_, window, cx| {
                                                let table = listen_table.read(cx).value().trim().to_owned();
                                                let output = listen_output.clone();
                                                editor.update(cx, |this, cx| {
                                                    this.listen_for_trigger(table, output, window, cx)
                                                });
                                            }
                                        }),
                                )
                                .child(div().text_sm().text_color(muted).child(output.borrow().clone())),
                        ),
                )
                .button_props(DialogButtonProps::default().ok_text("Apply"))
                .footer(parts::confirm_footer("Apply"))
                .on_ok(move |_, window, cx| {
                    let chosen: Vec<&str> = EVENTS
                        .iter()
                        .enumerate()
                        .filter(|(position, _)| flags[*position].get())
                        .map(|(_, event)| *event)
                        .collect();
                    let trigger = json!({
                        "type": "database",
                        "name": name.read(cx).value().trim(),
                        "table": table.read(cx).value().trim(),
                        "events": chosen,
                    });
                    editor.update(cx, |this, cx| {
                        this.edit_canvas(window, cx, move |doc| oc::set_trigger(doc, index, trigger.clone()))
                    })
                })
        });
    }

    /// Listens for one change to the table and shows what came back in the dialog.
    fn listen_for_trigger(
        &mut self, table: String, output: Rc<RefCell<String>>, window: &mut Window, cx: &mut Context<Self>,
    ) {
        if table.is_empty() {
            window.push_notification(
                (gpui_kit::component::notification::NotificationType::Warning, "Choose a table to listen to."),
                cx,
            );
            return;
        }
        *output.borrow_mut() = "Waiting for a database change…".into();
        let backend = self.backend.clone();
        self._listen_task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = backend.listen_for_database_event(&table).await;
            let text = match result {
                Ok(Some(event)) => serde_json::to_string_pretty(&event).unwrap_or_else(|_| event.to_string()),
                Ok(None) => "No change arrived before the listen window expired.".to_owned(),
                Err(error) => format!("Could not listen: {}", error.message()),
            };
            *output.borrow_mut() = text;
            this.update_in(cx, |_, window, cx| {
                // The dialog is drawn from the shared text, so a redraw shows the result.
                window.refresh();
                cx.notify();
            })
            .ok();
        }));
    }
}
