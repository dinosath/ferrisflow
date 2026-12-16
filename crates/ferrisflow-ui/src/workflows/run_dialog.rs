//! Starting a workflow with input, and reading what came back.
//!
//! The input is either a form generated from the workflow's input schema or raw JSON,
//! depending on the workflow's input view.

use ferrisflow_client::{Backend, RunOutcome, Workflow, format, meta::RunForm};
use gpui_kit::assets::IconName;
use gpui_kit::component::Disableable as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, Styled as _, Window, div,
    component::{
        ActiveTheme as _,
        alert::Alert,
        button::{Button, ButtonVariants as _},
        form::{Field, Form},
        h_flex,
        input::{Input, InputState, Textarea, TextareaState},
        scroll::ScrollableElement as _,
        v_flex,
    },
};
use std::rc::Rc;

pub struct RunDialog {
    backend: Rc<dyn Backend>,
    workflow: Workflow,
    /// `Some` when the workflow asks for a generated form.
    form: Option<RunForm>,
    fields: Vec<(String, Entity<InputState>)>,
    raw: Entity<TextareaState>,
    output: Entity<TextareaState>,
    running: bool,
    error: Option<SharedString>,
    result: Option<RunOutcome>,
}

impl RunDialog {
    pub fn new(backend: Rc<dyn Backend>, workflow: Workflow, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let form = RunForm::read(&workflow.definition_json);
        let fields = form
            .iter()
            .flat_map(|form| form.fields.iter())
            .map(|field| {
                let placeholder = field.placeholder.clone();
                (field.name.clone(), cx.new(|cx| InputState::new(window, cx).placeholder(placeholder)))
            })
            .collect();
        let raw = cx.new(|cx| {
            let mut state = TextareaState::new(window, cx).rows(8);
            state.set_value("{}", window, cx);
            state
        });
        let output = cx.new(|cx| TextareaState::new(window, cx).rows(10));
        Self { backend, workflow, form, fields, raw, output, running: false, error: None, result: None }
    }

    /// The input the person typed, or why it can't be used yet.
    fn input(&self, cx: &Context<Self>) -> Result<serde_json::Value, String> {
        match &self.form {
            Some(form) => {
                let values: Vec<(String, String)> = self
                    .fields
                    .iter()
                    .map(|(name, state)| (name.clone(), state.read(cx).value().to_string()))
                    .collect();
                form.input_from(&values)
            }
            None => serde_json::from_str(self.raw.read(cx).value().as_ref())
                .map_err(|error| format!("The input must be valid JSON: {error}")),
        }
    }

    fn run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.running {
            return;
        }
        let input = match self.input(cx) {
            Ok(input) => input,
            Err(message) => {
                self.error = Some(message.into());
                cx.notify();
                return;
            }
        };
        self.running = true;
        self.error = None;
        self.result = None;
        cx.notify();
        let (backend, id) = (self.backend.clone(), self.workflow.id);
        cx.spawn_in(window, async move |this, cx| {
            let result = backend.run_workflow(id, Some(input)).await;
            this.update_in(cx, |this, window, cx| {
                this.running = false;
                match result {
                    Ok(run) => {
                        let shown = run
                            .output
                            .as_ref()
                            .map(|output| serde_json::to_string_pretty(output).unwrap_or_else(|_| output.to_string()))
                            .unwrap_or_default();
                        this.output.update(cx, |state, cx| state.set_value(shown, window, cx));
                        this.result = Some(run);
                    }
                    Err(error) => this.error = Some(error.message().to_owned().into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn render_result(&self, run: &RunOutcome, cx: &Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        v_flex()
            .gap_2()
            .child(
                h_flex()
                    .gap_2()
                    .child(if run.success { IconName::CircleCheck } else { IconName::CircleX })
                    .child(format!(
                        "{} in {}",
                        if run.success { "Succeeded" } else { "Failed" },
                        format::duration(run.duration_ms)
                    )),
            )
            .when_some(run.error.clone(), |column, error| column.child(Alert::error("run-error", error).title("It failed with")))
            .when(!run.logs.is_empty(), |column| {
                column.child(
                    v_flex().gap_1().child(div().text_sm().text_color(muted).child("Steps")).children(
                        run.logs.iter().enumerate().map(|(index, step)| {
                            h_flex()
                                .id(("run-step", index))
                                .gap_2()
                                .child(if step.status == "succeeded" { IconName::CircleCheck } else { IconName::CircleX })
                                .child(step.name.clone())
                                .when_some(step.duration_ms, |row, ms| {
                                    row.child(div().text_color(muted).child(format::duration(ms)))
                                })
                        }),
                    ),
                )
            })
            .when(run.output.is_some(), |column| {
                column.child(
                    v_flex()
                        .gap_1()
                        .child(div().text_sm().text_color(muted).child("Output"))
                        .child(Textarea::new(&self.output).readonly(true).aria_label("Run output")),
                )
            })
    }
}

impl Render for RunDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let input: gpui_kit::AnyElement = match &self.form {
            Some(form) => v_flex()
                .gap_3()
                .when_some(form.title.clone(), |column, title| {
                    column.child(div().font_weight(gpui_kit::FontWeight::SEMIBOLD).child(title))
                })
                .when_some(form.description.clone(), |column, text| column.child(div().text_color(muted).child(text)))
                .child(
                    Form::vertical().children(form.fields.iter().zip(&self.fields).map(|(field, (_, state))| {
                        Field::new()
                            .label(if field.required { format!("{} *", field.label) } else { field.label.clone() })
                            .child(Input::new(state))
                    })),
                )
                .into_any_element(),
            None => Field::new()
                .label("Input (JSON)")
                .child(Textarea::new(&self.raw).aria_label("Workflow input"))
                .into_any_element(),
        };
        v_flex()
            .id("run-dialog")
            .gap_4()
            .max_h(gpui_kit::rems(34.))
            .overflow_y_scrollbar()
            .child(div().text_color(muted).child(format!("Run “{}” with this starting input.", self.workflow.name)))
            .child(input)
            .when_some(self.error.clone(), |column, message| {
                column.child(Alert::error("run-input-error", message).title("Can’t run yet"))
            })
            .child(
                h_flex().child(
                    Button::new("start-run")
                        .primary()
                        .icon(IconName::Play)
                        .label("Run")
                        .loading(self.running)
                        .disabled(self.running)
                        .on_click(cx.listener(|this, _, window, cx| this.run(window, cx))),
                ),
            )
            .when_some(self.result.clone(), |column, run| column.child(self.render_result(&run, cx)))
    }
}
