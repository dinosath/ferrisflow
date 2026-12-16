//! The workflows table of the data tables screen, as a board by status and as a form per record.

use crate::nav::{Navigate, Route};
use ferrisflow_client::{Backend, Workflow, WorkflowDraft, format::{pretty_json, timestamp}};
use gpui_kit::{
    AppContext as _, Context, Entity, EventEmitter, IntoElement, ParentElement as _, Render, Styled as _, Window, div,
    component::{
        ActiveTheme as _, Disableable as _, WindowExt as _,
        button::{Button, ButtonVariants as _},
        form::{Field, Form},
        h_flex,
        input::{Input, InputState, Textarea, TextareaState},
        notification::NotificationType,
        switch::Switch,
        v_flex,
    },
};
use std::rc::Rc;

/// Whether a workflow matches what was typed in the search box. Name and description count.
pub fn matches_query(workflow: &Workflow, query: &str) -> bool {
    let query = query.trim().to_lowercase();
    query.is_empty()
        || workflow.name.to_lowercase().contains(&query)
        || workflow.description.as_deref().unwrap_or_default().to_lowercase().contains(&query)
}

/// The matching workflows, split into the ones that run on their triggers and the paused ones.
pub fn split_by_status<'a>(workflows: &'a [Workflow], query: &str) -> (Vec<&'a Workflow>, Vec<&'a Workflow>) {
    workflows.iter().filter(|workflow| matches_query(workflow, query)).partition(|workflow| workflow.active)
}

/// A version number typed into the form: a whole number of 1 or more.
pub fn parse_version(text: &str) -> Result<i32, String> {
    match text.trim().parse::<i32>() {
        Ok(version) if version >= 1 => Ok(version),
        _ => Err("The version must be a whole number of 1 or more.".to_owned()),
    }
}

/// Two columns of cards. A card opens the workflow.
pub fn board<T: 'static>(
    workflows: &[Workflow], query: &str, cx: &mut Context<T>,
) -> impl IntoElement + use<T>
where
    T: EventEmitter<Navigate>,
{
    let (active, paused) = split_by_status(workflows, query);
    h_flex()
        .gap_4()
        .items_start()
        .child(column("Active", &active, cx))
        .child(column("Paused", &paused, cx))
}

fn column<T: EventEmitter<Navigate> + 'static>(
    title: &'static str, workflows: &[&Workflow], cx: &mut Context<T>,
) -> impl IntoElement + use<T> {
    let theme = cx.theme();
    let (border, muted, card) = (theme.border, theme.muted_foreground, theme.secondary);
    let cards: Vec<_> = workflows
        .iter()
        .map(|workflow| {
            let id = workflow.id;
            v_flex()
                .gap_1()
                .p_3()
                .rounded_md()
                .border_1()
                .border_color(border)
                .bg(card)
                .child(
                    Button::new(("board-card", id as usize))
                        .ghost()
                        .label(workflow.name.clone())
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(Navigate(Route::WorkflowDetail(id))))),
                )
                .child(div().text_sm().text_color(muted).child(
                    workflow.description.clone().unwrap_or_else(|| "No description".to_owned()),
                ))
                .child(
                    div()
                        .text_sm()
                        .text_color(muted)
                        .child(format!("v{} · Updated {}", workflow.version, timestamp(&workflow.last_updated))),
                )
        })
        .collect();
    v_flex()
        .flex_1()
        .min_w_0()
        .gap_2()
        .child(div().font_weight(gpui_kit::FontWeight::SEMIBOLD).child(format!("{title} ({})", workflows.len())))
        .children(cards)
}

/// The record's values were saved.
pub struct Saved;

/// One workflow's fields as a form. The definition is shown, not edited: the editor is for that.
pub struct RecordForm {
    backend: Rc<dyn Backend>,
    workflow: Workflow,
    name: Entity<InputState>,
    description: Entity<InputState>,
    version: Entity<InputState>,
    active: bool,
    definition: Entity<TextareaState>,
    saving: bool,
}

impl EventEmitter<Saved> for RecordForm {}

impl RecordForm {
    pub fn new(backend: Rc<dyn Backend>, workflow: Workflow, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let text = |value: String, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| {
                let mut state = InputState::new(window, cx);
                state.set_value(value, window, cx);
                state
            })
        };
        let name = text(workflow.name.clone(), window, cx);
        let description = text(workflow.description.clone().unwrap_or_default(), window, cx);
        let version = text(workflow.version.to_string(), window, cx);
        let definition = cx.new(|cx| {
            let mut state = TextareaState::new(window, cx).rows(10);
            state.set_value(pretty_json(&workflow.definition_json), window, cx);
            state
        });
        let active = workflow.active;
        Self { backend, workflow, name, description, version, active, definition, saving: false }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let name = self.name.read(cx).value().trim().to_owned();
        if name.is_empty() {
            window.push_notification((NotificationType::Warning, "Name the workflow to save it."), cx);
            return;
        }
        let version = match parse_version(self.version.read(cx).value().as_ref()) {
            Ok(version) => version,
            Err(message) => {
                window.push_notification((NotificationType::Error, format!("Couldn’t save. {message}")), cx);
                return;
            }
        };
        let description = self.description.read(cx).value().trim().to_owned();
        let draft = WorkflowDraft {
            name,
            description: (!description.is_empty()).then_some(description),
            active: self.active,
            version,
            definition_json: self.workflow.definition_json.clone(),
        };
        self.saving = true;
        cx.notify();
        let (backend, id) = (self.backend.clone(), self.workflow.id);
        cx.spawn_in(window, async move |this, cx| {
            let result = backend.update_workflow(id, &draft).await;
            this.update_in(cx, |this, window, cx| {
                this.saving = false;
                match result {
                    Ok(saved) => {
                        this.workflow = saved;
                        window.push_notification((NotificationType::Success, "Saved the record."), cx);
                        cx.emit(Saved);
                    }
                    Err(error) => window.push_notification(
                        (NotificationType::Error, format!("Couldn’t save. {}", error.message())),
                        cx,
                    ),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

impl Render for RecordForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        v_flex()
            .flex_1()
            .min_w_0()
            .gap_3()
            .child(
                h_flex()
                    .justify_between()
                    .child(div().text_color(muted).child(format!("Record #{}", self.workflow.id)))
                    .child(
                        Button::new("save-record")
                            .primary()
                            .label(if self.saving { "Saving…" } else { "Save record" })
                            .disabled(self.saving)
                            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                    ),
            )
            .child(
                Form::vertical()
                    .child(Field::new().label("Name").child(Input::new(&self.name).aria_label("Record name")))
                    .child(
                        Field::new()
                            .label("Description")
                            .child(Input::new(&self.description).aria_label("Record description")),
                    )
                    .child(Field::new().label("Version").child(Input::new(&self.version).aria_label("Record version")))
                    .child(
                        Field::new().label_indent(false).child(
                            Switch::new("record-active")
                                .label("Run on its triggers and schedule")
                                .checked(self.active)
                                .on_change(cx.listener(|this, checked, _, cx| {
                                    this.active = *checked;
                                    cx.notify();
                                })),
                        ),
                    )
                    .child(
                        Field::new()
                            .label("OWS definition")
                            .child(Textarea::new(&self.definition).readonly(true).aria_label("OWS definition")),
                    ),
            )
    }
}

/// One entry of the form's record list.
pub fn record_option(workflow: &Workflow, selected: bool) -> Button {
    let button = Button::new(("record-option", workflow.id as usize)).label(workflow.name.clone()).w_full().justify_start();
    if selected { button.outline() } else { button.ghost() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workflow(id: i32, name: &str, description: Option<&str>, active: bool) -> Workflow {
        Workflow {
            id,
            name: name.into(),
            description: description.map(str::to_owned),
            active,
            version: 1,
            definition_json: "{}".into(),
            created_at: String::new(),
            last_updated: String::new(),
        }
    }

    #[test]
    fn the_board_splits_by_status_and_filters_by_name_or_description() {
        let all = vec![
            workflow(1, "Nightly sync", Some("copies rows"), true),
            workflow(2, "Report", None, false),
            workflow(3, "Cleanup", Some("Nightly cleanup"), false),
        ];
        let (active, paused) = split_by_status(&all, "");
        assert_eq!(active.iter().map(|w| w.id).collect::<Vec<_>>(), vec![1]);
        assert_eq!(paused.iter().map(|w| w.id).collect::<Vec<_>>(), vec![2, 3]);

        let (active, paused) = split_by_status(&all, "  NIGHTLY ");
        assert_eq!(active.iter().map(|w| w.id).collect::<Vec<_>>(), vec![1]);
        assert_eq!(paused.iter().map(|w| w.id).collect::<Vec<_>>(), vec![3]);
    }

    #[test]
    fn versions_are_whole_numbers_of_one_or_more() {
        assert_eq!(parse_version(" 3 "), Ok(3));
        for bad in ["0", "-2", "1.5", "", "abc"] {
            assert!(parse_version(bad).is_err(), "{bad:?} should be refused");
        }
    }
}
