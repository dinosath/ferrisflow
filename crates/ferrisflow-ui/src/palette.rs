//! The command palette: ⌘K (Ctrl+K) finds workflows, tables, plugins and runs by name, and offers
//! destinations and actions. Every entry opens a route, so the palette only says where to go.

use crate::nav::{Navigate, Route, SettingsTab};
use ferrisflow_client::{Backend, Execution, ListQuery, Plugin, Workflow, runs, tables};
use gpui_kit::component::{
    IndexPath, WindowExt as _,
    command::{Command, CommandItem, CommandState},
};
use gpui_kit::{
    Action, App, AppContext as _, Context, Entity, EventEmitter, IntoElement, KeyBinding, Render, Task, Window,
};
use std::rc::Rc;

/// Opens the palette from anywhere in the app.
#[derive(Clone, PartialEq, Eq, Action)]
pub struct OpenPalette;

/// The keystroke that opens the palette: ⌘K on macOS, Ctrl+K elsewhere.
pub const OPEN_KEY: &str = if cfg!(target_os = "macos") { "cmd-k" } else { "ctrl-k" };

/// Binds the palette's keystroke.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new(OPEN_KEY, OpenPalette, None)]);
}

/// Every entry the palette offers, with the route it opens. Destinations and actions come first,
/// then the things people have made.
pub fn entries(workflows: &[Workflow], plugins: &[Plugin], tables_found: &[String], runs_found: &[Execution]) -> Vec<(String, Route)> {
    let mut entries = vec![
        ("Home".to_owned(), Route::Overview),
        ("Runs".to_owned(), Route::Executions),
        ("Workflows".to_owned(), Route::Workflows),
        ("Data".to_owned(), Route::DataTables),
        ("Pages".to_owned(), Route::Pages),
        ("Plugins".to_owned(), Route::Plugins),
        ("Settings".to_owned(), Route::Settings(SettingsTab::General)),
        ("New workflow".to_owned(), Route::NewWorkflow),
        ("Open settings".to_owned(), Route::Settings(SettingsTab::General)),
        ("Connections".to_owned(), Route::Settings(SettingsTab::Connections)),
        ("Credentials".to_owned(), Route::Settings(SettingsTab::Credentials)),
        ("Variables".to_owned(), Route::Settings(SettingsTab::Variables)),
        ("Open account".to_owned(), Route::Settings(SettingsTab::Account)),
    ];
    entries.extend(workflows.iter().map(|workflow| {
        (runs::display_name(&workflow.definition_json, &workflow.name), Route::WorkflowDetail(workflow.id))
    }));
    entries.extend(plugins.iter().map(|plugin| (plugin.name.clone(), Route::PluginDetail(plugin.uid.clone()))));
    entries.extend(
        tables_found
            .iter()
            .filter(|table| !tables::is_system_table(table))
            .map(|table| (tables::friendly_table_name(table), Route::DataTables)),
    );
    entries.extend(runs_found.iter().map(|run| {
        (format!("{} · run #{}", runs::humanize(&run.workflow_name), run.execution_id), Route::Run(run.execution_id.clone()))
    }));
    entries
}

pub struct Palette {
    backend: Rc<dyn Backend>,
    state: Entity<CommandState>,
    entries: Vec<(String, Route)>,
    _load: Option<Task<()>>,
}

impl EventEmitter<Navigate> for Palette {}

impl Palette {
    pub fn new(backend: Rc<dyn Backend>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let state = cx.new(|cx| CommandState::new(window, cx));
        let mut this = Self { backend, state, entries: entries(&[], &[], &[], &[]), _load: None };
        this.load(window, cx);
        this
    }

    /// Loads what can be found. A failed list just leaves its entries out.
    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        self._load = Some(cx.spawn_in(window, async move |this, cx| {
            let workflows = backend
                .list_workflows(&ListQuery { page_size: 200, sort: Some("name".into()), ..ListQuery::default() })
                .await
                .map(|page| page.items)
                .unwrap_or_default();
            let plugins = backend.plugins().await.unwrap_or_default();
            let found_tables = backend.database_tables().await.map(|found| found.tables).unwrap_or_default();
            let recent_runs: Vec<Execution> = backend.executions().await.unwrap_or_default().into_iter().take(50).collect();
            this.update(cx, |this, cx| {
                this.entries = entries(&workflows, &plugins, &found_tables, &recent_runs);
                cx.notify();
            })
            .ok();
        }));
    }
}

impl Render for Palette {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let routes: Vec<Route> = self.entries.iter().map(|(_, route)| route.clone()).collect();
        let view = cx.entity();
        Command::new(&self.state)
            .placeholder("Search workflows, tables, plugins and runs")
            .aria_label("Command palette")
            .max_h(gpui_kit::rems(24.))
            .items(self.entries.iter().map(|(label, _)| CommandItem::new().label(label.clone())))
            .on_confirm(move |index: IndexPath, window: &mut Window, cx: &mut App| {
                if let Some(route) = routes.get(index.row).cloned() {
                    window.close_dialog(cx);
                    view.update(cx, |_, cx| cx.emit(Navigate(route)));
                }
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plugin(uid: &str, name: &str) -> Plugin {
        Plugin {
            uid: uid.into(),
            name: name.into(),
            version: "1.0.0".into(),
            description: None,
            manifest: serde_json::Value::Null,
            files: serde_json::Value::Null,
            source_url: None,
            enabled: true,
            visibility: "private".into(),
        }
    }

    #[test]
    fn destinations_and_actions_come_before_what_people_made() {
        let all = entries(&[], &[], &[], &[]);
        let labels: Vec<&str> = all.iter().map(|(label, _)| label.as_str()).collect();
        assert_eq!(labels.first(), Some(&"Home"));
        assert!(labels.contains(&"New workflow"));
        assert!(all.iter().any(|(label, route)| label == "Open settings" && *route == Route::Settings(SettingsTab::General)));
    }

    #[test]
    fn plugins_open_their_detail_and_system_tables_are_left_out() {
        let tables_found = vec!["users".to_owned(), "content_entries".to_owned()];
        let all = entries(&[], &[plugin("example.novels", "Novels")], &tables_found, &[]);
        assert!(all.iter().any(|(label, route)| label == "Novels" && *route == Route::PluginDetail("example.novels".into())));
        assert!(all.iter().any(|(label, _)| label == "Content entries"));
        assert!(!all.iter().any(|(label, _)| label == "Users"), "system tables are not offered");
    }
}
