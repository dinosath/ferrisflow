//! A view or page that a plugin adds. It loads the plugin and the workflows the view works with,
//! then shows a workflow list or a data table.

use super::{
    data_table::DataTableView,
    record::RecordView,
    view_model::{find_view, typed_page, view_of_page, workflows_of_view},
    workflow_list::WorkflowListView,
};
use crate::{
    nav::{Navigate, Route},
    page_screen::PageScreen,
    parts, visitor,
    workflows::run_dialog::RunDialog,
};
use ferrisflow_client::{Backend, BackendResult, ListQuery, Workflow};
use gpui_kit::assets::IconName;
use gpui_kit::{
    AnyView, AppContext as _, Context, Entity, EventEmitter, IntoElement, ParentElement as _, Render, SharedString,
    Styled as _, Subscription, Window, div,
    component::{
        WindowExt as _,
        button::{Button, ButtonVariants as _},
        h_flex,
        skeleton::Skeleton,
        v_flex,
    },
};
use serde_json::Value;
use std::rc::Rc;

/// What to show: one view by its id, or the view a page points at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ViewTarget {
    View { uid: String, view_id: String },
    Page { uid: String, page_id: String, params: Vec<String> },
    /// One record, as a view of type `record` shows it.
    Record { uid: String, view_id: String, id: String },
}

/// What a view screen needs once the plugin and the workflows it names are loaded.
#[derive(Clone)]
pub struct LoadedView {
    pub plugin_uid: String,
    pub plugin_name: String,
    pub view_id: String,
    pub view: Value,
    pub workflows: Vec<Workflow>,
}

enum Body {
    Loading,
    Failed(SharedString),
    Ready(AnyView),
}

pub struct PluginView {
    backend: Rc<dyn Backend>,
    target: ViewTarget,
    body: Body,
    /// Passes the shown screen's navigation requests on to the workspace.
    _forward: Option<Subscription>,
}

impl EventEmitter<Navigate> for PluginView {}

impl PluginView {
    pub fn new(backend: Rc<dyn Backend>, target: ViewTarget, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self { backend, target, body: Body::Loading, _forward: None };
        this.load(window, cx);
        this
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.body = Body::Loading;
        self._forward = None;
        cx.notify();
        let (backend, target) = (self.backend.clone(), self.target.clone());
        let visiting = visitor::is_visiting(cx);
        cx.spawn_in(window, async move |this, cx| {
            let loaded = load_view(&*backend, &target, visiting).await;
            this.update_in(cx, |this, window, cx| {
                this.body = match loaded {
                    Ok(Loaded::View(loaded)) => this.show(loaded, window, cx),
                    Ok(Loaded::Page(doc)) => this.show_page(doc, window, cx),
                    Err(message) => Body::Failed(message.into()),
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn show_page(&mut self, doc: Value, window: &mut Window, cx: &mut Context<Self>) -> Body {
        let ViewTarget::Page { uid, page_id, params } = self.target.clone() else { return Body::Loading };
        let backend = self.backend.clone();
        let screen = cx.new(|cx| PageScreen::of_plugin(backend, uid, page_id, params, doc, window, cx));
        self._forward =
            Some(cx.subscribe_in(&screen, window, |_, _, event: &Navigate, _, cx| cx.emit(Navigate(event.0.clone()))));
        Body::Ready(screen.into())
    }

    fn show(&mut self, loaded: LoadedView, window: &mut Window, cx: &mut Context<Self>) -> Body {
        let backend = self.backend.clone();
        if loaded.view["type"].as_str() == Some("record") {
            let ViewTarget::Record { id, .. } = &self.target else {
                return Body::Failed("This screen shows one record. Open it from its table.".into());
            };
            let id = id.clone();
            let screen = cx.new(|cx| RecordView::new(backend, loaded, id, window, cx));
            self._forward = Some(cx.subscribe_in(&screen, window, |_, _, event: &Navigate, _, cx| {
                cx.emit(Navigate(event.0.clone()))
            }));
            Body::Ready(screen.into())
        } else if loaded.view["type"].as_str() == Some("datatable") {
            let screen = cx.new(|cx| DataTableView::new(backend, loaded, window, cx));
            self._forward = Some(cx.subscribe_in(&screen, window, |_, _, event: &Navigate, _, cx| {
                cx.emit(Navigate(event.0.clone()))
            }));
            Body::Ready(screen.into())
        } else {
            let screen = cx.new(|cx| WorkflowListView::new(backend, loaded, window, cx));
            self._forward = Some(cx.subscribe_in(&screen, window, |_, _, event: &Navigate, _, cx| {
                cx.emit(Navigate(event.0.clone()))
            }));
            Body::Ready(screen.into())
        }
    }
}

impl Render for PluginView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let back = back_to_plugins(cx);
        let content = match &self.body {
            Body::Ready(screen) => return screen.clone().into_any_element(),
            Body::Loading => {
                v_flex().gap_2().children((0..4usize).map(|_| Skeleton::new().h_8().w_full())).into_any_element()
            }
            Body::Failed(message) => parts::load_error(
                "plugin-view-error",
                message.clone(),
                cx.listener(|this, _, window, cx| this.load(window, cx)),
            )
            .into_any_element(),
        };
        v_flex()
            .size_full()
            .child(parts::page_header("Plugin view", h_flex().children(back), cx))
            .child(div().p_6().child(content))
            .into_any_element()
    }
}

/// The way back to the list of plugins. Visitors came from the public menu, so they get none.
pub(crate) fn back_to_plugins<T: EventEmitter<Navigate>>(cx: &mut Context<T>) -> Option<Button> {
    (!visitor::is_visiting(cx)).then(|| {
        Button::new("back-to-plugins")
            .ghost()
            .icon(IconName::ArrowLeft)
            .label("Plugins")
            .on_click(cx.listener(|_, _, _, cx| cx.emit(Navigate(Route::Plugins))))
    })
}

/// Every saved workflow, which a view then narrows to the ones it names.
pub(crate) async fn all_workflows(backend: &dyn Backend) -> BackendResult<Vec<Workflow>> {
    let mut all = Vec::new();
    let mut page = 1;
    loop {
        let result = backend.list_workflows(&ListQuery { page, page_size: 100, ..ListQuery::default() }).await?;
        let received = result.items.len();
        all.extend(result.items);
        if received == 0 || all.len() as u64 >= result.total {
            return Ok(all);
        }
        page += 1;
    }
}

/// What a plugin's page or view turned out to be.
enum Loaded {
    View(LoadedView),
    /// A typed page, as the manifest holds it.
    Page(Value),
}

async fn load_view(backend: &dyn Backend, target: &ViewTarget, visiting: bool) -> Result<Loaded, String> {
    let (ViewTarget::View { uid, .. } | ViewTarget::Page { uid, .. } | ViewTarget::Record { uid, .. }) = target;
    let plugin =
        backend.plugin(uid).await.map_err(|error| format!("Couldn’t load the plugin. {}", error.message()))?;
    if let ViewTarget::Page { page_id, .. } = target {
        if let Some(page) = typed_page(&plugin.manifest, page_id) {
            return Ok(Loaded::Page(page.clone()));
        }
    }
    let view_id = match target {
        ViewTarget::View { view_id, .. } | ViewTarget::Record { view_id, .. } => view_id.clone(),
        ViewTarget::Page { page_id, .. } => view_of_page(&plugin.manifest, page_id)?,
    };
    let view = find_view(&plugin.manifest, &view_id)?;
    // The workflows are there to be run, which a visitor cannot do.
    let workflows = if visiting || matches!(target, ViewTarget::Record { .. }) {
        Vec::new()
    } else {
        all_workflows(backend).await.map_err(|error| format!("Couldn’t load the workflows. {}", error.message()))?
    };
    Ok(Loaded::View(LoadedView {
        plugin_uid: plugin.uid,
        plugin_name: plugin.name,
        view_id,
        workflows: workflows_of_view(workflows, &view),
        view,
    }))
}

/// Open the run dialog for `workflow`, starting from `initial` when given. The dialog comes back so
/// the caller can react when a run finishes.
pub fn open_run<T: 'static>(
    backend: Rc<dyn Backend>, workflow: Workflow, initial: Option<Value>, window: &mut Window, cx: &mut Context<T>,
) -> Entity<RunDialog> {
    let title = format!("Run {}", workflow.name);
    let dialog = cx.new(|cx| RunDialog::with_input(backend, workflow, initial, window, cx));
    let shown = dialog.clone();
    window.open_dialog(cx, move |dialog, _, _| {
        dialog.title(title.clone()).w(gpui_kit::px(576.)).child(shown.clone()).footer(div())
    });
    dialog
}
