//! AI providers the workflow assistant can use.

use crate::{parts, records};
use ferrisflow_client::Remote;
use ferrisflow_client::{AiProvider, AiProviderDraft, Backend};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::component::Disableable as _;
use gpui_kit::{
    AppContext as _, Context, Entity, EventEmitter, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, Task, WeakEntity, Window,
    component::{
        IndexPath, WindowExt as _,
        alert::Alert,
        button::{Button, ButtonVariants as _},
        form::{Field, Form},
        h_flex,
        input::{Input, InputState},
        select::{Select, SelectEvent, SelectItem, SelectState},
        switch::Switch,
        v_flex,
    },
};
use gpui_kit_json::render::table::{RecordColumn, RecordTableSpec, RecordTableState, RowAction};
use gpui_kit_json::table::Wording;
use std::rc::Rc;

/// Providers the API accepts, with the endpoint each one usually uses.
const KINDS: [Kind; 4] = [
    Kind { id: "openai", title: "OpenAI", base_url: "https://api.openai.com/v1" },
    Kind { id: "openrouter", title: "OpenRouter", base_url: "https://openrouter.ai/api/v1" },
    Kind { id: "ollama", title: "Ollama", base_url: "http://localhost:11434/v1" },
    Kind { id: "custom", title: "Custom (OpenAI-compatible)", base_url: "" },
];

#[derive(Clone, Copy)]
struct Kind {
    id: &'static str,
    title: &'static str,
    base_url: &'static str,
}

impl Kind {
    fn find(id: &str) -> usize {
        KINDS.iter().position(|kind| kind.id == id).unwrap_or(KINDS.len() - 1)
    }

    /// Ollama runs locally and needs no key.
    fn needs_key(self) -> bool {
        self.id != "ollama"
    }
}

impl SelectItem for Kind {
    type Value = SharedString;

    fn title(&self) -> SharedString {
        self.title.into()
    }

    fn value(&self) -> &Self::Value {
        // The ids are 'static, so a leaked-free lookup table keeps `value` borrowable.
        static IDS: [SharedString; 4] = [
            SharedString::new_static("openai"),
            SharedString::new_static("openrouter"),
            SharedString::new_static("ollama"),
            SharedString::new_static("custom"),
        ];
        &IDS[Kind::find(self.id)]
    }
}

pub struct AiProviders {
    backend: Rc<dyn Backend>,
    providers: Remote<Vec<AiProvider>>,
    table: Entity<RecordTableState<AiProvider>>,
    _load: Option<Task<()>>,
}

impl AiProviders {
    pub fn new(backend: Rc<dyn Backend>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let spec = table_spec(&backend, cx.weak_entity());
        let table = cx.new(|cx| RecordTableState::new(spec, window, cx));
        let mut this = Self { backend, providers: Remote::default(), table, _load: None };
        this.reload(cx);
        this
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let revision = self.providers.begin();
        let backend = self.backend.clone();
        self._load = Some(cx.spawn(async move |this, cx| {
            let result = backend.ai_providers().await;
            this.update(cx, |this, cx| {
                if this.providers.finish(revision, result)
                    && let Some(providers) = this.providers.value().cloned()
                {
                    this.table.update(cx, |table, cx| table.set_rows(providers, cx));
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Open the form in a sheet, empty for a new provider or filled for an existing one.
    fn edit(&mut self, provider: Option<AiProvider>, window: &mut Window, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        let form = cx.new(|cx| ProviderForm::new(backend, provider.clone(), window, cx));
        cx.subscribe_in(&form, window, |this, _, event: &FormEvent, window, cx| {
            window.close_sheet(cx);
            if matches!(event, FormEvent::Saved) {
                this.reload(cx);
            }
        })
        .detach();
        let title = if provider.is_some() { "Edit AI provider" } else { "New AI provider" };
        window.open_sheet(cx, move |sheet, _, _| sheet.title(title).child(form.clone()));
    }

}

fn table_spec(backend: &Rc<dyn Backend>, view: WeakEntity<AiProviders>) -> RecordTableSpec<AiProvider> {
    let delete = records::delete(
        Wording::delete("AI provider", "AI providers"),
        "The saved API key is removed with it.",
        backend,
        view.clone(),
        |backend, provider: Rc<AiProvider>| async move { backend.delete_ai_provider(provider.id).await },
        |this, _, cx| this.reload(cx),
    );
    let columns = vec![
        RecordColumn::new("name", "Name", |provider: &AiProvider| provider.name.clone()).grow().width(14.),
        RecordColumn::new("provider", "Provider", |provider: &AiProvider| KINDS[Kind::find(&provider.provider)].title).width(12.),
        RecordColumn::new("model", "Model", |provider: &AiProvider| provider.model.clone())
            .width(14.)
            .cell(records::quiet(|provider: &AiProvider| provider.model.clone())),
        RecordColumn::new("status", "Status", |provider: &AiProvider| if provider.active { "In use" } else { "" }).width(8.),
        RecordColumn::new("address", "Address", |provider: &AiProvider| provider.base_url.clone()).width(18.).hidden(),
    ];
    RecordTableSpec::new("AI providers", |provider: &AiProvider| provider.id.to_string(), |provider| provider.name.clone(), columns)
        .layout(records::layout(backend, "ai-providers"))
        .row_action(
            RowAction::new("edit", "Edit…", move |provider: &Rc<AiProvider>, window, cx| {
                let provider = (**provider).clone();
                view.update(cx, |this, cx| this.edit(Some(provider), window, cx)).ok();
            })
            .icon(IconName::Pencil)
            .primary(),
        )
        .row_action(RowAction::from_bulk(delete.clone()))
        .bulk_action(delete)
}

impl Render for AiProviders {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let add = Button::new("add-first-provider")
            .label("Add provider…")
            .on_click(cx.listener(|this, _, window, cx| this.edit(None, window, cx)));
        let table = records::table(&self.table, &self.providers, "providers-error", cx.listener(|this, _, _, cx| this.reload(cx)))
            .empty(records::nothing_yet(
                "No AI provider yet",
                "Add one to get help writing workflows from the editor.",
                Some(add),
            ));
        v_flex()
            .size_full()
            .child(parts::page_header(
                "AI providers",
                Button::new("add-provider")
                    .icon(IconName::Plus)
                    .label("Add provider…")
                    .on_click(cx.listener(|this, _, window, cx| this.edit(None, window, cx))),
                cx,
            ))
            .child(v_flex().flex_1().min_h_0().p_6().child(table))
    }
}

/// How a [`ProviderForm`] ended.
enum FormEvent {
    Saved,
    Cancelled,
}

/// The create/edit form shown in the sheet.
struct ProviderForm {
    backend: Rc<dyn Backend>,
    /// Present when editing; its key is kept unless a new one is typed.
    existing: Option<AiProvider>,
    name: Entity<InputState>,
    kind: Entity<SelectState<Vec<Kind>>>,
    base_url: Entity<InputState>,
    model: Entity<InputState>,
    api_key: Entity<InputState>,
    active: bool,
    saving: bool,
    error: Option<SharedString>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<FormEvent> for ProviderForm {}

impl ProviderForm {
    fn new(
        backend: Rc<dyn Backend>, existing: Option<AiProvider>, window: &mut Window, cx: &mut Context<Self>,
    ) -> Self {
        let kind_ix = existing.as_ref().map_or(0, |provider| Kind::find(&provider.provider));
        let text = |value: Option<&str>, placeholder: &'static str, window: &mut Window, cx: &mut Context<Self>| {
            let value = value.unwrap_or_default().to_owned();
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder).default_value(value))
        };
        let name = text(existing.as_ref().map(|p| p.name.as_str()), "Name", window, cx);
        let base_url = text(
            Some(existing.as_ref().map_or(KINDS[kind_ix].base_url, |p| p.base_url.as_str())),
            "https://",
            window,
            cx,
        );
        let model = text(existing.as_ref().map(|p| p.model.as_str()), "Model, for example gpt-4o-mini", window, cx);
        let key_hint = if existing.as_ref().is_some_and(|p| p.api_key_set) { "Leave empty to keep the saved key" } else { "API key" };
        let api_key = cx.new(|cx| InputState::new(window, cx).placeholder(key_hint).masked(true));
        let kind = cx.new(|cx| {
            SelectState::new(KINDS.to_vec(), Some(IndexPath::default().row(kind_ix)), window, cx)
        });
        // Picking a provider offers its usual endpoint, unless the person already typed one.
        let fill_endpoint = cx.subscribe_in(&kind, window, |this, _, event: &SelectEvent<Vec<Kind>>, window, cx| {
            if let SelectEvent::Confirm(Some(id)) = event {
                let kind = KINDS[Kind::find(id.as_ref())];
                let current = this.base_url.read(cx).value().to_string();
                if current.is_empty() || KINDS.iter().any(|known| known.base_url == current) {
                    this.base_url.update(cx, |state, cx| state.set_value(kind.base_url, window, cx));
                }
                cx.notify();
            }
        });
        let active = existing.as_ref().is_some_and(|provider| provider.active);
        Self {
            backend,
            existing,
            name,
            kind,
            base_url,
            model,
            api_key,
            active,
            saving: false,
            error: None,
            _subscriptions: vec![fill_endpoint],
        }
    }

    fn selected_kind(&self, cx: &Context<Self>) -> Kind {
        self.kind
            .read(cx)
            .selected_value()
            .map_or(KINDS[0], |id| KINDS[Kind::find(id.as_ref())])
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let key = self.api_key.read(cx).value().trim().to_owned();
        let draft = AiProviderDraft {
            name: self.name.read(cx).value().trim().to_owned(),
            provider: self.selected_kind(cx).id.to_owned(),
            base_url: self.base_url.read(cx).value().trim().to_owned(),
            model: self.model.read(cx).value().trim().to_owned(),
            api_key: (!key.is_empty()).then_some(key),
            active: self.active,
        };
        self.saving = true;
        self.error = None;
        cx.notify();
        let backend = self.backend.clone();
        let id = self.existing.as_ref().map(|provider| provider.id);
        cx.spawn_in(window, async move |this, cx| {
            let result = match id {
                Some(id) => backend.update_ai_provider(id, &draft).await,
                None => backend.create_ai_provider(&draft).await,
            };
            this.update(cx, |this, cx| {
                this.saving = false;
                match result {
                    Ok(_) => cx.emit(FormEvent::Saved),
                    Err(error) => this.error = Some(error.message().to_owned().into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

impl Render for ProviderForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let kind = self.selected_kind(cx);
        v_flex()
            .gap_4()
            .when_some(self.error.clone(), |column, message| {
                column.child(Alert::error("provider-error", message))
            })
            .child(
                Form::new()
                    .child(Field::new().label("Name").child(Input::new(&self.name)))
                    .child(Field::new().label("Provider").child(Select::new(&self.kind)))
                    .child(Field::new().label("Base URL").child(Input::new(&self.base_url)))
                    .child(Field::new().label("Model").child(Input::new(&self.model)))
                    .when(kind.needs_key(), |form| {
                        form.child(Field::new().label("API key").child(Input::new(&self.api_key).mask_toggle()))
                    })
                    .child(
                        Field::new().label_indent(false).child(
                            Switch::new("provider-active")
                                .label("Use for the workflow assistant")
                                .checked(self.active)
                                .on_change(cx.listener(|this, checked, _, cx| {
                                    this.active = *checked;
                                    cx.notify();
                                })),
                        ),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("save-provider")
                            .primary()
                            .label("Save")
                            .loading(self.saving)
                            .disabled(self.saving)
                            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                    )
                    .child(
                        Button::new("cancel-provider")
                            .label("Cancel")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(FormEvent::Cancelled))),
                    ),
            )
    }
}
