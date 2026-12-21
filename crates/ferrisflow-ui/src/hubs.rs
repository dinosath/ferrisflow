//! Two hubs that group screens under one rail item: Keys (credentials and variables) and
//! Settings (general, appearance, AI providers and account).

use crate::{
    account::Account,
    nav::{KeysTab, Navigate, Route, SettingsTab},
    resources::Resource,
    settings::ai_providers::AiProviders,
    theme,
};
use ferrisflow_client::design::{Catalogue, DESIGN_PREFERENCE, Design};
use ferrisflow_client::theme_palette::{THEME_PREFERENCE, ThemeChoice};
use ferrisflow_client::{Backend, Principal};
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::{
    ActiveTheme as _,
    button::{Button, ButtonVariants as _},
    h_flex, menu::{DropdownMenu as _, PopupMenuItem}, v_flex,
};
use gpui_kit::{
    AppContext as _, Context, Entity, EventEmitter, IntoElement, ParentElement as _,
    Render, SharedString, Styled as _, Task, Window, div,
};
use std::rc::Rc;
use std::sync::Arc;

/// The workspaces the General tab can switch between. Only the label changes for now.
pub const TENANTS: [(&str, &str); 3] =
    [("Ferrisflow", "Personal workspace"), ("Platform", "Engineering team"), ("Operations", "Operations team")];

/// Shows a segmented choice of tabs. The chosen tab is outlined; the others are ghost buttons.
fn tab_row<T: Copy + PartialEq + 'static>(
    tabs: &[(T, &'static str, &'static str)], current: T, cx: &mut Context<impl Render + EventEmitter<Navigate>>,
    to: impl Fn(T) -> Route + 'static + Clone,
) -> impl IntoElement {
    let mut row = h_flex().gap_1().flex_wrap();
    for (tab, label, id) in tabs.iter().copied() {
        let target = to.clone();
        let button = Button::new(id).label(label);
        let button = if tab == current { button.outline() } else { button.ghost() };
        row = row.child(button.on_click(cx.listener(move |_, _, _, cx| {
            cx.emit(Navigate(target(tab)));
        })));
    }
    row
}

/// Credentials and variables as two tabs.
pub struct KeysPage {
    tab: KeysTab,
}

impl EventEmitter<Navigate> for KeysPage {}

impl KeysPage {
    pub fn new(tab: KeysTab) -> Self {
        Self { tab }
    }
}

impl Render for KeysPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tabs = [
            (KeysTab::Credentials, "Credentials", "keys-credentials"),
            (KeysTab::Variables, "Variables", "keys-variables"),
        ];
        let body = match self.tab {
            KeysTab::Credentials => Resource::credentials().into_any_element(),
            KeysTab::Variables => Resource::variables().into_any_element(),
        };
        v_flex()
            .size_full()
            .child(h_flex().px_6().pt_4().child(tab_row(&tabs, self.tab, cx, Route::Keys)))
            .child(body)
    }
}

/// The settings hub. Its tab is a screen of its own, built when the tab is opened.
pub struct SettingsPage {
    tab: SettingsTab,
    body: SettingsBody,
}

enum SettingsBody {
    General(Entity<General>),
    Appearance(Entity<Appearance>),
    AiProviders(Entity<AiProviders>),
    Account(Entity<Account>),
}

impl EventEmitter<Navigate> for SettingsPage {}

impl SettingsPage {
    pub fn new(
        backend: Rc<dyn Backend>, principal: Principal, tab: SettingsTab, window: &mut Window, cx: &mut Context<Self>,
    ) -> Self {
        let body = match tab {
            SettingsTab::General => SettingsBody::General(cx.new(|_| General::new(principal))),
            SettingsTab::Appearance => SettingsBody::Appearance(cx.new(|cx| Appearance::new(backend, cx))),
            SettingsTab::AiProviders => SettingsBody::AiProviders(cx.new(|cx| AiProviders::new(backend, window, cx))),
            SettingsTab::Account => {
                SettingsBody::Account(cx.new(|cx| Account::new(backend, principal, window, cx)))
            }
        };
        Self { tab, body }
    }
}

impl Render for SettingsPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tabs = [
            (SettingsTab::General, "General", "settings-general"),
            (SettingsTab::Appearance, "Appearance", "settings-appearance"),
            (SettingsTab::AiProviders, "AI providers", "settings-ai"),
            (SettingsTab::Account, "Account", "settings-account"),
        ];
        let body = match &self.body {
            SettingsBody::General(entity) => entity.clone().into_any_element(),
            SettingsBody::Appearance(entity) => entity.clone().into_any_element(),
            SettingsBody::AiProviders(entity) => entity.clone().into_any_element(),
            SettingsBody::Account(entity) => entity.clone().into_any_element(),
        };
        v_flex()
            .size_full()
            .child(h_flex().px_6().pt_4().child(tab_row(&tabs, self.tab, cx, Route::Settings)))
            .child(div().flex_1().min_h_0().child(body))
    }
}

/// The workspace and who is signed in. The workspace switcher only changes the label for now.
pub struct General {
    principal: Principal,
    tenant: SharedString,
}

impl General {
    fn new(principal: Principal) -> Self {
        Self { principal, tenant: TENANTS[0].0.into() }
    }
}

impl Render for General {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let current = self.tenant.clone();
        let view = cx.entity();
        let switcher = Button::new("tenant-switcher")
            .outline()
            .label(self.tenant.clone())
            .dropdown_menu(move |menu, window, _| {
                let view = view.clone();
                let mut menu = menu.item(PopupMenuItem::label("Workspaces"));
                for (name, subtitle) in TENANTS {
                    let selected = current.as_ref() == name;
                    let target: SharedString = name.into();
                    menu = menu.item(
                        PopupMenuItem::new(format!("{name} · {subtitle}"))
                            .checked(selected)
                            .on_click(window.listener_for(&view, move |this, _, _, cx| {
                                this.tenant = target.clone();
                                cx.notify();
                            })),
                    );
                }
                menu.separator().item(PopupMenuItem::label("Only the label changes for now."))
            });
        v_flex()
            .gap_4()
            .p_6()
            .child(div().font_weight(gpui_kit::FontWeight::SEMIBOLD).child("Workspace"))
            .child(div().text_sm().text_color(muted).child("The workspace shown in the rail."))
            .child(switcher)
            .child(
                div()
                    .text_sm()
                    .text_color(muted)
                    .child(format!("Signed in as {}", self.principal.display_name())),
            )
    }
}

/// The design, and light, dark or system. Each choice applies at once and is remembered for the next start.
pub struct Appearance {
    backend: Rc<dyn Backend>,
    choice: ThemeChoice,
    design: Arc<Design>,
    catalogue: Catalogue,
    _load: Option<Task<()>>,
}

impl Appearance {
    fn new(backend: Rc<dyn Backend>, cx: &mut Context<Self>) -> Self {
        let for_load = backend.clone();
        let load = cx.spawn(async move |this, cx| {
            let choice = theme::load(for_load.clone()).await;
            let (catalogue, stored) = theme::load_catalogue(for_load).await;
            this.update(cx, |this, cx| {
                this.choice = choice;
                // Plugins may have been installed, turned off or removed since the app started.
                theme::install_catalogue(catalogue.clone(), stored.as_deref(), cx);
                this.design = theme::design(cx);
                this.catalogue = catalogue;
                cx.notify();
            })
            .ok();
        });
        Self { backend, choice: ThemeChoice::System, design: theme::design(cx), catalogue: theme::catalogue(cx), _load: Some(load) }
    }

    fn choose_design(&mut self, chosen: Arc<Design>, cx: &mut Context<Self>) {
        self.design = chosen.clone();
        theme::set_design(chosen.clone(), cx);
        theme::apply(self.choice, cx);
        let backend = self.backend.clone();
        let id = chosen.id.clone();
        cx.spawn(async move |_, _| {
            backend.set_preference(DESIGN_PREFERENCE, &id).await.ok();
        })
        .detach();
        cx.notify();
    }

    fn choose(&mut self, choice: ThemeChoice, cx: &mut Context<Self>) {
        self.choice = choice;
        theme::apply(choice, cx);
        let backend = self.backend.clone();
        cx.spawn(async move |_, _| {
            backend.set_preference(THEME_PREFERENCE, choice.as_preference()).await.ok();
        })
        .detach();
        cx.notify();
    }
}

impl Render for Appearance {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let current = self.choice;
        let mut choices = h_flex().gap_2();
        for choice in [ThemeChoice::Light, ThemeChoice::Dark, ThemeChoice::System] {
            let button = Button::new(SharedString::from(format!("appearance-{}", choice.as_preference())))
                .label(choice.label())
                .on_click(cx.listener(move |this, _, _, cx| this.choose(choice, cx)));
            choices = choices.child(if choice == current { button.primary() } else { button.outline() });
        }
        // Recorded for the end-to-end tests, which read the chosen theme as text.
        let recorded = format!("Theme: {}", current.label());
        let mut designs = v_flex().gap_2();
        for chosen in &self.catalogue.designs {
            let open = chosen.id == self.design.id;
            let tip = match &chosen.plugin {
                Some(plugin) => format!("From the plugin {plugin}. {}", chosen.summary),
                None => chosen.summary.clone(),
            };
            let target = chosen.clone();
            let button = Button::new(SharedString::from(format!("design-{}", chosen.id)))
                .label(chosen.name.clone())
                .tooltip(tip)
                .on_click(cx.listener(move |this, _, _, cx| this.choose_design(target.clone(), cx)));
            designs = designs.child(if open { button.primary() } else { button.outline() });
        }
        let mut problems = v_flex().gap_1();
        for problem in &self.catalogue.problems {
            let line = format!("Left out: {problem}");
            problems = problems.child(div().text_sm().text_color(cx.theme().danger).child(line.clone()).test_text(line));
        }
        let recorded_design = format!("Design: {}", self.design.name);
        v_flex()
            .gap_3()
            .p_6()
            .child(div().font_weight(gpui_kit::FontWeight::SEMIBOLD).child("Appearance"))
            .child(div().text_sm().text_color(muted).child("Light and dark follow your choice. System follows this computer."))
            .child(choices)
            .child(div().text_sm().child(recorded.clone()).test_text(recorded))
            .child(div().font_weight(gpui_kit::FontWeight::SEMIBOLD).child("Design"))
            .child(div().text_sm().text_color(muted).child("The same screens in a different look. Each design has a light and a dark mode."))
            .child(designs)
            .child(problems)
            .child(div().text_sm().child(recorded_design.clone()).test_text(recorded_design))
    }
}

#[cfg(test)]
mod tests {
    use super::TENANTS;

    #[test]
    fn the_workspace_switcher_offers_three_workspaces() {
        assert_eq!(TENANTS.len(), 3);
        assert_eq!(TENANTS[0].0, "Ferrisflow");
    }
}
