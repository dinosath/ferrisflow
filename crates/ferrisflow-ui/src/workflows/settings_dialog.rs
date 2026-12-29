//! A workflow's settings: version, display, hardware button, input view and REST API.
//!
//! Most of these live in the definition's metadata, so applying the dialog rewrites the
//! definition text through the helpers in `ferrisflow_client::meta`.

use ferrisflow_client::Backend;
use std::rc::Rc;
use crate::parts::{self, ChoiceState};
use ferrisflow_client::meta::{Access, Display, InputView, RestApi};
use gpui_kit::base::TestTextExt as _;
use gpui_kit::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    Styled as _, Window, div,
    component::{
        ActiveTheme as _,
        form::{Field, Form},
        input::{Input, InputState, Textarea, TextareaState},
        scroll::ScrollableElement as _,
        select::Select,
        switch::Switch,
        v_flex,
    },
};

const ICON_MODES: &[(&str, &str)] = &[("default", "Default icon"), ("custom", "Custom icon")];
const HARDWARE: &[(&str, &str)] = &[
    ("", "None"),
    ("button-1", "Button 1"),
    ("button-2", "Button 2"),
    ("button-3", "Button 3"),
    ("button-4", "Button 4"),
];
const VIEWS: &[(&str, &str)] = &[("json", "JSON"), ("form", "Generated form"), ("custom", "Custom form")];
const METHODS: &[(&str, &str)] =
    &[("GET", "GET"), ("POST", "POST"), ("PUT", "PUT"), ("PATCH", "PATCH"), ("DELETE", "DELETE")];

pub struct SettingsDialog {
    version: Entity<InputState>,
    show_text: bool,
    show_icon: bool,
    icon_mode: ChoiceState,
    icon: Entity<InputState>,
    hardware: ChoiceState,
    view_type: ChoiceState,
    schema: Entity<TextareaState>,
    config: Entity<TextareaState>,
    rest_enabled: bool,
    method: ChoiceState,
    path: Entity<InputState>,
    access: Access,
}

fn text(window: &mut Window, cx: &mut Context<SettingsDialog>, value: &str) -> Entity<InputState> {
    let value = value.to_owned();
    cx.new(|cx| {
        let mut state = InputState::new(window, cx);
        state.set_value(value, window, cx);
        state
    })
}

fn area(window: &mut Window, cx: &mut Context<SettingsDialog>, value: &str) -> Entity<TextareaState> {
    let value = value.to_owned();
    cx.new(|cx| {
        let mut state = TextareaState::new(window, cx).rows(6);
        state.set_value(value, window, cx);
        state
    })
}

impl SettingsDialog {
    pub fn new(
        backend: Rc<dyn Backend>, definition_json: &str, version: i32, workflow_id: i32, window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        if let Access::Plugin(uid) = Access::read(definition_json) {
            let own = Access::own(definition_json);
            cx.spawn(async move |this, cx| {
                if backend.plugin(&uid).await.is_ok_and(|plugin| plugin.manifest["builtin"] == true) {
                    this.update(cx, |this, cx| {
                        this.access = own;
                        cx.notify();
                    })
                    .ok();
                }
            })
            .detach();
        }
        let display = Display::read(definition_json);
        let view = InputView::read(definition_json);
        let rest = RestApi::read(definition_json, Some(workflow_id));
        Self {
            version: text(window, cx, &version.to_string()),
            show_text: display.show_text,
            show_icon: display.show_icon,
            icon_mode: parts::choice_state(ICON_MODES, &display.icon_mode, window, cx),
            icon: text(window, cx, &display.icon),
            hardware: parts::choice_state(HARDWARE, &display.hardware_button, window, cx),
            view_type: parts::choice_state(VIEWS, &view.view_type, window, cx),
            schema: area(window, cx, &view.schema),
            config: area(window, cx, &view.config),
            rest_enabled: rest.enabled,
            method: parts::choice_state(METHODS, &rest.method, window, cx),
            path: text(window, cx, &rest.path),
            access: Access::read(definition_json),
        }
    }

    fn selected(state: &ChoiceState, cx: &gpui_kit::App) -> String {
        state.read(cx).selected_value().map(|value| value.to_string()).unwrap_or_default()
    }

    /// Write the settings into `definition_json`. The error says what to fix.
    pub fn apply(&self, definition_json: &str, cx: &gpui_kit::App) -> Result<(String, i32), String> {
        let version: i32 = self
            .version
            .read(cx)
            .value()
            .trim()
            .parse()
            .ok()
            .filter(|version| *version > 0)
            .ok_or("Version must be a whole number above zero.")?;
        let path = self.path.read(cx).value().trim().to_owned();
        if self.rest_enabled && !path.starts_with('/') {
            return Err("The REST API path must start with a slash, like /api/hello.".into());
        }
        let view = InputView {
            schema: self.schema.read(cx).value().to_string(),
            view_type: Self::selected(&self.view_type, cx),
            config: self.config.read(cx).value().to_string(),
        };
        let with_view = view.apply(definition_json)?;
        let display = Display {
            show_text: self.show_text,
            show_icon: self.show_icon,
            icon_mode: Self::selected(&self.icon_mode, cx),
            icon: self.icon.read(cx).value().trim().to_owned(),
            hardware_button: Self::selected(&self.hardware, cx),
        };
        let with_display = display.apply(&with_view);
        let rest = RestApi { enabled: self.rest_enabled, method: Self::selected(&self.method, cx), path };
        Ok((self.access.apply(&rest.apply(&with_display)), version))
    }
}

impl Render for SettingsDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let access = match &self.access {
            Access::Own { public } => v_flex()
                .gap_1()
                .child(Switch::new("workflow-public").label("Public").checked(*public).on_change(cx.listener(
                    |this, checked, _, cx| {
                        this.access = Access::Own { public: *checked };
                        cx.notify();
                    },
                )))
                .child(div().text_sm().text_color(muted).child(
                    "Anyone can read this workflow, and what its GET route answers, without signing in. Changing it still needs a sign-in.",
                )),
            Access::Plugin(plugin) => {
                let note = format!("This workflow follows its plugin, {plugin}. Change who can view it on the plugin’s screen.");
                v_flex().child(div().text_sm().text_color(muted).child(note.clone()).test_text(note))
            }
        };
        let heading = |title: &'static str| div().pt_2().text_sm().text_color(muted).child(title);
        v_flex()
            .id("workflow-settings")
            .gap_3()
            .max_h(gpui_kit::px(440.))
            .overflow_y_scrollbar()
            .child(Form::vertical().child(Field::new().label("Version").child(Input::new(&self.version))))
            .child(heading("Access"))
            .child(access)
            .child(heading("Display"))
            .child(
                Form::vertical()
                    .child(
                        Field::new().label_indent(false).child(
                            Switch::new("show-text").label("Show the name").checked(self.show_text).on_change(
                                cx.listener(|this, checked, _, cx| {
                                    this.show_text = *checked;
                                    cx.notify();
                                }),
                            ),
                        ),
                    )
                    .child(
                        Field::new().label_indent(false).child(
                            Switch::new("show-icon").label("Show an icon").checked(self.show_icon).on_change(
                                cx.listener(|this, checked, _, cx| {
                                    this.show_icon = *checked;
                                    cx.notify();
                                }),
                            ),
                        ),
                    )
                    .child(Field::new().label("Icon").child(Select::new(&self.icon_mode)))
                    .child(Field::new().label("Icon name").child(Input::new(&self.icon)))
                    .child(Field::new().label("Hardware button").child(Select::new(&self.hardware))),
            )
            .child(heading("Input"))
            .child(
                Form::vertical()
                    .child(Field::new().label("Input view").child(Select::new(&self.view_type)))
                    .child(Field::new().label("Input schema (JSON)").child(Textarea::new(&self.schema).aria_label("Input schema")))
                    .child(
                        Field::new()
                            .label("Custom view configuration (JSON)")
                            .child(Textarea::new(&self.config).aria_label("Custom view configuration")),
                    ),
            )
            .child(heading("REST API"))
            .child(
                Form::vertical()
                    .child(
                        Field::new().label_indent(false).child(
                            Switch::new("rest-enabled")
                                .label("Expose as a REST route")
                                .checked(self.rest_enabled)
                                .on_change(cx.listener(|this, checked, _, cx| {
                                    this.rest_enabled = *checked;
                                    cx.notify();
                                })),
                        ),
                    )
                    .child(Field::new().label("Method").child(Select::new(&self.method)))
                    .child(Field::new().label("Path").child(Input::new(&self.path))),
            )
    }
}
