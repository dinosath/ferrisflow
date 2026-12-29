//! Which key protects the stored secrets, and a way to replace it.

use ferrisflow_client::{Backend, EncryptionStatus, Remote, secrets};
use gpui_kit::base::TestTextExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, IntoElement, ParentElement as _, Render, SharedString, Styled as _, Task, Window, div,
    component::{
        ActiveTheme as _, Sizable as _, WindowExt as _,
        button::{Button, ButtonVariant, ButtonVariants as _},
        h_flex,
        notification::NotificationType,
        v_flex,
    },
};
use std::rc::Rc;

pub struct EncryptionBar {
    backend: Rc<dyn Backend>,
    status: Remote<EncryptionStatus>,
    rotating: bool,
    _load: Option<Task<()>>,
}

impl EncryptionBar {
    pub fn new(backend: Rc<dyn Backend>, cx: &mut Context<Self>) -> Self {
        let mut this = Self { backend, status: Remote::default(), rotating: false, _load: None };
        this.reload(cx);
        this
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let revision = self.status.begin();
        let backend = self.backend.clone();
        self._load = Some(cx.spawn(async move |this, cx| {
            let result = backend.encryption_status().await;
            this.update(cx, |this, cx| {
                this.status.finish(revision, result);
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn confirm_rotate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let view = view.clone();
            alert
                .title("Replace the encryption key?")
                .description(
                    "A new key is made and every stored secret and run is sealed again under it. The old key is kept in a .old file beside the new one: back both up, and keep the old one as long as a backup made with it may be restored.",
                )
                .confirm()
                .ok_text("Replace key")
                .ok_variant(ButtonVariant::Danger)
                .show_cancel(true)
                .on_ok(move |_, window, cx| {
                    view.update(cx, |this, cx| this.rotate(window, cx));
                    true
                })
        });
    }

    fn rotate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.rotating {
            return;
        }
        self.rotating = true;
        cx.notify();
        let backend = self.backend.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = backend.rotate_encryption_key().await;
            this.update_in(cx, |this, window, cx| {
                this.rotating = false;
                match result {
                    Ok(rotation) => window.push_notification(
                        (NotificationType::Success, format!("Key replaced. {} stored values were sealed again.", rotation.resealed)),
                        cx,
                    ),
                    Err(error) => window.push_notification((NotificationType::Error, error.message().to_owned()), cx),
                }
                this.reload(cx);
            })
            .ok();
        })
        .detach();
    }
}

impl Render for EncryptionBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(status) = self.status.value() else {
            return div().into_any_element();
        };
        let line: SharedString = secrets::key_line(status).into();
        let note = status.note.clone();
        let can_rotate = status.can_rotate;
        v_flex()
            .gap_1()
            .px_6()
            .pt_4()
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(
                        div()
                            .text_sm()
                            .text_color(if status.key_id.is_some() {
                                cx.theme().muted_foreground
                            } else {
                                cx.theme().danger
                            })
                            .child(line.clone())
                            .test_text(line),
                    )
                    .when(can_rotate, |row| {
                        row.child(
                            Button::new("rotate-key")
                                .small()
                                .ghost()
                                .label("Replace key…")
                                .loading(self.rotating)
                                .on_click(cx.listener(|this, _, window, cx| this.confirm_rotate(window, cx))),
                        )
                    }),
            )
            .when_some(note, |column, note| {
                column.child(div().text_xs().text_color(cx.theme().muted_foreground).child(note))
            })
            .into_any_element()
    }
}
