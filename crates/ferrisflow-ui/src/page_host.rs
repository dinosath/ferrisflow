//! What a typed page needs from the app: its data, the workflows it runs and the screens it opens.

use crate::{images, nav::Route};
use ferrisflow_client::{Backend, PageAddress, WorkflowSummary};
use futures_util::future::LocalBoxFuture;
use gpui_kit::component::{WindowExt as _, notification::NotificationType};
use gpui_kit::{App, ImageSource, Window};
use gpui_kit_json::render::{PageHost, SourceContext};
use gpui_kit_json::{DataSourceSpec, SourceKind, WorkflowRef};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

/// The workflows pages can use, read once and again when a page names one that is not there yet.
pub struct Catalogue {
    backend: Rc<dyn Backend>,
    known: RefCell<Rc<Vec<WorkflowSummary>>>,
}

impl Catalogue {
    pub fn new(backend: Rc<dyn Backend>) -> Rc<Self> {
        Rc::new(Self { backend, known: RefCell::default() })
    }

    pub fn known(&self) -> Rc<Vec<WorkflowSummary>> {
        self.known.borrow().clone()
    }

    pub async fn load(&self) -> Result<Rc<Vec<WorkflowSummary>>, String> {
        let all = Rc::new(self.backend.workflow_summaries().await.map_err(|error| error.message().to_owned())?);
        *self.known.borrow_mut() = all.clone();
        Ok(all)
    }

    async fn find(&self, reference: &WorkflowRef) -> Result<WorkflowSummary, String> {
        if let Some(found) = WorkflowSummary::newest(&self.known(), reference) {
            return Ok(found.clone());
        }
        let all = self.load().await?;
        WorkflowSummary::newest(&all, reference)
            .cloned()
            .ok_or_else(|| format!("There is no active workflow “{}”.", reference.name))
    }

    /// Runs the workflow a page refers to and returns its output.
    async fn run(&self, reference: &WorkflowRef, input: Value) -> Result<Value, String> {
        let workflow = self.find(reference).await?;
        let outcome =
            self.backend.run_workflow(workflow.id, Some(input)).await.map_err(|error| error.message().to_owned())?;
        if outcome.success {
            return Ok(outcome.output.unwrap_or_default());
        }
        Err(outcome.error.unwrap_or_else(|| format!("{} failed.", workflow.title)))
    }
}

pub struct BackendHost {
    pub backend: Rc<dyn Backend>,
    /// Where the page is stored. The server then loads its data. A page that is still being edited has
    /// no address, so its workflows are run from here.
    pub address: Option<PageAddress>,
    pub workflows: Rc<Catalogue>,
    pub can_run: bool,
    pub go: Rc<dyn Fn(Route, &mut App)>,
}

async fn load_draft(
    backend: Rc<dyn Backend>, workflows: Rc<Catalogue>, source: DataSourceSpec, input: Value,
) -> Result<Value, String> {
    match &source.kind {
        SourceKind::Workflow { workflow, .. } if workflow.name.is_empty() => Err("Choose a workflow.".to_owned()),
        SourceKind::Workflow { workflow, .. } => {
            if !workflows.find(workflow).await?.loads {
                return Err(format!("The workflow “{}” is not available to pages.", workflow.name));
            }
            workflows.run(workflow, input).await
        }
        SourceKind::Collection { collection } if collection.is_empty() => Err("Choose a content type.".to_owned()),
        SourceKind::Collection { collection } => {
            let reply = backend.api_get(&format!("/api/content/{collection}")).await;
            let mut reply = reply.map_err(|error| error.message().to_owned())?;
            match reply["error"].as_str() {
                Some(error) => Err(error.to_owned()),
                None => Ok(reply["output"].take()),
            }
        }
        _ => Err("This kind of data source cannot be loaded.".to_owned()),
    }
}

impl PageHost for BackendHost {
    fn load(
        &self, source: &DataSourceSpec, input: Value, context: SourceContext,
    ) -> LocalBoxFuture<'static, Result<Value, String>> {
        let (backend, workflows, source) = (self.backend.clone(), self.workflows.clone(), source.clone());
        match self.address.clone() {
            Some(address) => Box::pin(async move {
                let context = json!({ "params": context.params, "state": context.state });
                backend.page_data(&address, &source.id, &context).await.map_err(|error| error.message().to_owned())
            }),
            None => Box::pin(load_draft(backend, workflows, source, input)),
        }
    }

    fn run(&self, workflow: &WorkflowRef, input: Value) -> LocalBoxFuture<'static, Result<Value, String>> {
        let (workflows, workflow) = (self.workflows.clone(), workflow.clone());
        Box::pin(async move { workflows.run(&workflow, input).await })
    }

    fn navigate(&self, to: &str, window: &mut Window, cx: &mut App) {
        if to.starts_with("https://") {
            return cx.open_url(to);
        }
        match Route::from_path(to).filter(|_| to.starts_with('/')) {
            Some(route) => {
                // The page asking is still busy with the click, and going away replaces it.
                let go = self.go.clone();
                cx.defer(move |cx| go(route, cx));
            }
            None => window.push_notification((NotificationType::Error, format!("There is no page at {to}.")), cx),
        }
    }

    fn can_run(&self) -> bool {
        self.can_run
    }

    fn picture(&self, src: &str) -> Option<ImageSource> {
        match images::image_source(src, |path| self.backend.asset_url(path))? {
            images::ImageSource::Url(url) => Some(ImageSource::from(url)),
            images::ImageSource::File(path) => path.is_file().then(|| ImageSource::from(PathBuf::from(path))),
        }
    }
}
