//! Chat with the AI assistant about the workflow being edited.
//!
//! The assistant sees the definition as it is in the editor, including unsaved edits.
//! When it proposes a change, the editor applies it to the form; nothing is saved
//! until the person saves.

use ferrisflow_client::{Backend, ChatTurn};
use gpui_kit::component::Disableable as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AppContext as _, Context, Entity, EventEmitter, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Subscription, Window, div,
    component::{
        ActiveTheme as _,
        alert::Alert,
        button::Button,
        h_flex,
        input::{Input, InputEvent, InputState},
        spinner::Spinner,
        v_flex,
    },
};
use std::rc::Rc;

/// What the panel asks the editor to do.
pub enum AssistantEvent {
    /// The assistant replaced the definition; show it in the editor.
    Proposed(String),
}

impl EventEmitter<AssistantEvent> for AssistantPanel {}

pub struct AssistantPanel {
    backend: Rc<dyn Backend>,
    /// The node editor, whose definition is read when a question is sent.
    editor: Entity<ows_gpui_editor::WorkflowEditor>,
    prompt: Entity<InputState>,
    history: Vec<ChatTurn>,
    waiting: bool,
    error: Option<SharedString>,
    _enter: Subscription,
}

impl AssistantPanel {
    pub fn new(
        backend: Rc<dyn Backend>,
        editor: Entity<ows_gpui_editor::WorkflowEditor>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let prompt = cx.new(|cx| InputState::new(window, cx).placeholder("Ask for a change, e.g. “add a step that waits 5 seconds”"));
        let enter = cx.subscribe_in(&prompt, window, |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.send(window, cx);
            }
        });
        Self { backend, editor, prompt, history: Vec::new(), waiting: false, error: None, _enter: enter }
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.prompt.read(cx).value().trim().to_owned();
        if text.is_empty() || self.waiting {
            return;
        }
        let definition = self.editor.read(cx).definition().to_owned();
        let history = self.history.clone();
        self.history.push(ChatTurn { role: "user".into(), content: text.clone() });
        self.prompt.update(cx, |state, cx| state.set_value("", window, cx));
        self.waiting = true;
        self.error = None;
        let backend = self.backend.clone();
        cx.spawn_in(window, async move |this, cx| {
            let reply = backend.workflow_chat(&text, &definition, &history).await;
            this.update_in(cx, |this, window, cx| {
                this.waiting = false;
                match reply {
                    Ok(reply) => {
                        this.history.push(ChatTurn { role: "assistant".into(), content: reply.reply });
                        if let Some(definition) = reply.definition_json {
                            cx.emit(AssistantEvent::Proposed(definition));
                        }
                    }
                    // Keep the question so the person doesn't have to retype it.
                    Err(error) => {
                        this.history.pop();
                        this.prompt.update(cx, |state, cx| state.set_value(text.clone(), window, cx));
                        this.error = Some(error.message().to_owned().into());
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

impl Render for AssistantPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        v_flex()
            .gap_2()
            .child(div().font_weight(gpui_kit::FontWeight::SEMIBOLD).child("Assistant"))
            .children(self.history.iter().map(|turn| {
                let you = turn.role == "user";
                v_flex()
                    .gap_0p5()
                    .child(div().text_sm().text_color(muted).child(if you { "You" } else { "Assistant" }))
                    .child(div().child(turn.content.clone()))
            }))
            .when(self.waiting, |column| {
                column.child(h_flex().gap_2().text_color(muted).child(Spinner::new()).child("Thinking…"))
            })
            .children(
                self.error
                    .clone()
                    .map(|message| Alert::error("assistant-error", message).title("The assistant couldn’t answer")),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(div().flex_1().child(Input::new(&self.prompt)))
                    .child(
                        Button::new("send-to-assistant")
                            .label("Send")
                            .disabled(self.waiting)
                            .on_click(cx.listener(|this, _, window, cx| this.send(window, cx))),
                    ),
            )
    }
}
