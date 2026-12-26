//! What the node editor asks of its host: validation, runs, their history, and the dialogs for
//! importing a definition and setting the run input.

use super::WorkflowEditor;
use crate::parts;
use ferrisflow_client::{Execution, ExecutionStep, RunOutcome, format};
use gpui_kit::component::{
    WindowExt as _,
    dialog::DialogButtonProps,
    input::{Textarea, TextareaState},
    notification::NotificationType,
};
use gpui_kit::{AppContext as _, Context, ParentElement as _, Styled as _, Window, div, px};
use ows_gpui_editor::{
    EditorEvent, ValidationState, WorkflowExecution, WorkflowExecutionRecord, WorkflowExecutionStep,
};
use serde_json::Value;

/// What a dialog's text is used for once it is applied.
#[derive(Clone, Copy)]
enum TextFor {
    Import,
    RunInput,
}

fn steps(logs: &[ExecutionStep]) -> Vec<WorkflowExecutionStep> {
    logs.iter()
        .map(|step| WorkflowExecutionStep {
            name: step.name.clone(),
            status: step.status.clone(),
            duration_ms: step.duration_ms,
            input_json: step.input_json.clone(),
            output_json: step.output_json.clone(),
        })
        .collect()
}

fn record(execution: &Execution) -> WorkflowExecutionRecord {
    WorkflowExecutionRecord {
        execution_id: execution.execution_id.clone(),
        status: execution.status.clone(),
        started_at: execution.started_at.clone(),
        duration_ms: execution.duration_ms,
        input_json: execution.input_json.clone(),
        output_json: execution.output_json.clone(),
        error: execution.error.clone(),
        steps: steps(&execution.logs),
    }
}

fn finished(run: &RunOutcome, input: String) -> WorkflowExecution {
    WorkflowExecution {
        running: false,
        execution_id: Some(run.execution_id.clone()),
        status: Some(run.status.clone()),
        started_at: None,
        duration_ms: Some(run.duration_ms),
        input_json: Some(input),
        output: run.output.as_ref().map(|output| format::pretty_json(&output.to_string())),
        error: run.error.clone(),
        steps: steps(&run.logs),
    }
}

impl WorkflowEditor {
    pub(super) fn on_editor_event(&mut self, event: &EditorEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            EditorEvent::Change(text) => {
                self.validate(text.clone(), cx);
                cx.notify();
            }
            EditorEvent::Validate(text) => self.validate(text.clone(), cx),
            EditorEvent::Execute => self.run(window, cx),
            EditorEvent::Import => self.open_text(TextFor::Import, window, cx),
            EditorEvent::ConfigureInput => self.open_text(TextFor::RunInput, window, cx),
            EditorEvent::SelectExample(id) => {
                let example = ows_gpui_editor::core_node_workflows().into_iter().find(|(name, _)| name == id);
                if let Some((_, definition)) = example {
                    self.set_definition(format::pretty_json(&definition), window, cx);
                }
            }
            EditorEvent::ListenDatabaseEvent(table) => self.listen(table.clone(), cx),
            // The editor shows these itself. Sending a single request and looking up database
            // names are not offered, so their buttons are never enabled.
            EditorEvent::Announce(_) | EditorEvent::SendRequest { .. } | EditorEvent::ListDatabase { .. } => {}
        }
    }

    /// Checks the definition on the backend. A newer check replaces one still in flight.
    pub(super) fn validate(&mut self, definition: String, cx: &mut Context<Self>) {
        self.nodes.update(cx, |nodes, cx| {
            nodes.set_validation(ValidationState { checking: true, valid: false, errors: Vec::new() }, cx)
        });
        let backend = self.backend.clone();
        self._validate_task = Some(cx.spawn(async move |this, cx| {
            let state = match backend.validate_workflow(&definition).await {
                Ok(validation) => ValidationState {
                    checking: false,
                    valid: validation.valid,
                    errors: validation.errors.into_iter().filter_map(|issue| issue.message).collect(),
                },
                Err(error) => ValidationState { checking: false, valid: false, errors: vec![error.message().to_owned()] },
            };
            this.update(cx, |this, cx| this.nodes.update(cx, |nodes, cx| nodes.set_validation(state, cx))).ok();
        }));
    }

    fn set_notice(&mut self, notice: Option<String>, cx: &mut Context<Self>) {
        self.nodes.update(cx, |nodes, cx| nodes.set_notice(notice, cx));
    }

    /// Runs the saved workflow with the run input.
    fn run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.running {
            return;
        }
        if self.is_dirty(cx) {
            self.set_notice(Some("Save your changes to run them.".to_owned()), cx);
            return;
        }
        let input: Value = match serde_json::from_str(&self.run_input) {
            Ok(input) => input,
            Err(error) => return self.set_notice(Some(format!("Run input must be valid JSON: {error}")), cx),
        };
        self.running = true;
        self.set_notice(None, cx);
        let input_json = self.run_input.clone();
        self.nodes.update(cx, |nodes, cx| {
            let running = WorkflowExecution {
                running: true,
                status: Some("running".to_owned()),
                input_json: Some(input_json.clone()),
                ..Default::default()
            };
            nodes.set_execution(running, cx)
        });
        let (backend, id) = (self.backend.clone(), self.id);
        cx.spawn_in(window, async move |this, cx| {
            let result = backend.run_workflow(id, Some(input)).await;
            this.update(cx, |this, cx| {
                this.running = false;
                let execution = match &result {
                    Ok(run) => finished(run, input_json),
                    Err(error) => WorkflowExecution {
                        status: Some("failed".to_owned()),
                        error: Some(error.message().to_owned()),
                        ..Default::default()
                    },
                };
                let error = execution.error.clone();
                this.nodes.update(cx, |nodes, cx| nodes.set_execution(execution, cx));
                this.set_notice(error, cx);
                this.load_history(cx);
            })
            .ok();
        })
        .detach();
    }

    /// The earlier runs of this workflow, for the Executions tab.
    pub(super) fn load_history(&mut self, cx: &mut Context<Self>) {
        let (backend, id) = (self.backend.clone(), self.id);
        self._history_task = Some(cx.spawn(async move |this, cx| {
            let Ok(executions) = backend.executions().await else { return };
            let history: Vec<_> =
                executions.iter().filter(|execution| execution.workflow_id == Some(id)).map(record).collect();
            this.update(cx, |this, cx| {
                this.nodes.update(cx, |nodes, cx| nodes.set_execution_history(history, cx))
            })
            .ok();
        }));
    }

    /// The tables of the connected database, offered by the database trigger's settings.
    pub(super) fn load_tables(&mut self, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        self._tables_task = Some(cx.spawn(async move |this, cx| {
            let Ok(found) = backend.database_tables().await else { return };
            this.update(cx, |this, cx| {
                this.database = (found.backend, found.tables);
                this.show_database(false, None, cx);
            })
            .ok();
        }));
    }

    fn show_database(&mut self, listening: bool, event: Option<String>, cx: &mut Context<Self>) {
        let (backend, tables) = self.database.clone();
        self.nodes.update(cx, |nodes, cx| nodes.set_database(backend, tables, listening, event, cx));
    }

    /// Waits for one change to the table and shows what came back.
    fn listen(&mut self, table: String, cx: &mut Context<Self>) {
        self.show_database(true, None, cx);
        let backend = self.backend.clone();
        self._listen_task = Some(cx.spawn(async move |this, cx| {
            let text = match backend.listen_for_database_event(&table).await {
                Ok(Some(event)) => format::pretty_json(&event.to_string()),
                Ok(None) => "No change arrived before the listen window expired.".to_owned(),
                Err(error) => format!("Could not listen: {}", error.message()),
            };
            this.update(cx, |this, cx| this.show_database(false, Some(text), cx)).ok();
        }));
    }

    /// A dialog with one text box: a definition to import, or the input of a run.
    fn open_text(&mut self, purpose: TextFor, window: &mut Window, cx: &mut Context<Self>) {
        let (title, label, value) = match purpose {
            TextFor::Import => ("Import workflow", "Workflow definition (JSON)", String::new()),
            TextFor::RunInput => ("Run input", "Run input (JSON)", self.run_input.clone()),
        };
        let text = cx.new(|cx| TextareaState::new(window, cx).rows(10));
        text.update(cx, |state, cx| state.set_value(value, window, cx));
        let editor = cx.entity();
        window.open_dialog(cx, move |dialog, _, _| {
            let (editor, value) = (editor.clone(), text.clone());
            dialog
                .title(title)
                .w(px(560.))
                .child(div().w_full().child(Textarea::new(&text).aria_label(label)))
                .button_props(DialogButtonProps::default().ok_text("Apply"))
                .footer(parts::confirm_footer("Apply"))
                .on_ok(move |_, window, cx| {
                    let text = value.read(cx).value().to_string();
                    if let Err(error) = serde_json::from_str::<Value>(&text) {
                        window.push_notification((NotificationType::Error, format!("Invalid JSON: {error}")), cx);
                        return false;
                    }
                    editor.update(cx, |this, cx| match purpose {
                        TextFor::Import => this.set_definition(format::pretty_json(&text), window, cx),
                        TextFor::RunInput => this.run_input = text,
                    });
                    true
                })
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_is_shown_with_its_steps_and_input() {
        let run: RunOutcome = serde_json::from_value(serde_json::json!({
            "success": true,
            "execution_id": "run-1",
            "status": "succeeded",
            "duration_ms": 12,
            "output": { "ok": true },
            "logs": [{ "name": "first", "status": "succeeded", "duration_ms": 3 }],
        }))
        .unwrap();

        let shown = finished(&run, "{}".to_owned());

        assert!(!shown.running);
        assert_eq!(shown.input_json.as_deref(), Some("{}"));
        assert_eq!(shown.output.as_deref(), Some("{\n  \"ok\": true\n}"));
        assert_eq!(shown.steps[0].name, "first");
        assert_eq!(shown.steps[0].duration_ms, Some(3));
    }
}
