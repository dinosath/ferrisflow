//! The data of an open page, and the workflows it has running.

use super::PageHost;
use crate::{ActionSlot, DataSourceSpec, LoadedSource, NodeId, Scope, Scopes, SourceKind, Text, WorkflowRef};
use gpui_kit::{Context, EventEmitter, Task};
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

/// How long a value has to stay the same before data that depends on it loads again, so that typing in
/// a filter does not run a workflow for every letter.
const SETTLE: Duration = Duration::from_millis(250);

/// A data source has new data or a new state.
pub struct SourceChanged(pub Text);

/// Loads each data source of a page on its own, so a slow one does not hold the others up.
pub struct PageDataStore {
    host: Rc<dyn PageHost>,
    specs: Vec<DataSourceSpec>,
    params: Map<String, Value>,
    state: Map<String, Value>,
    sources: HashMap<Text, LoadedSource>,
    /// The loaded data by source, as expressions read it.
    values: HashMap<Text, Arc<Value>>,
    /// The input each source was last loaded with.
    inputs: HashMap<Text, Value>,
    settling: HashMap<Text, Task<()>>,
}

impl EventEmitter<SourceChanged> for PageDataStore {}

impl PageDataStore {
    pub(crate) fn new(host: Rc<dyn PageHost>) -> Self {
        Self {
            host,
            specs: Vec::new(),
            params: Map::new(),
            state: Map::new(),
            sources: HashMap::new(),
            values: HashMap::new(),
            inputs: HashMap::new(),
            settling: HashMap::new(),
        }
    }

    pub fn source(&self, id: &str) -> Option<&LoadedSource> {
        self.sources.get(id)
    }

    pub fn values(&self) -> &HashMap<Text, Arc<Value>> {
        &self.values
    }

    /// Takes the page's data sources. Only new and changed ones load; the rest keep their data.
    pub(crate) fn set_sources(
        &mut self, specs: &[DataSourceSpec], params: &Map<String, Value>, state: &Map<String, Value>,
        cx: &mut Context<Self>,
    ) {
        let changed: Vec<Text> =
            specs.iter().filter(|spec| !self.specs.contains(spec)).map(|spec| spec.id.clone()).collect();
        let kept: HashSet<&Text> = specs.iter().map(|spec| &spec.id).collect();
        self.sources.retain(|id, _| kept.contains(id));
        self.values.retain(|id, _| kept.contains(id));
        self.inputs.retain(|id, _| kept.contains(id));
        self.settling.retain(|id, _| kept.contains(id));
        self.specs = specs.to_vec();
        self.params = params.clone();
        self.state = state.clone();
        for id in changed {
            self.load(&id, cx);
        }
    }

    /// Loads sources again: the named ones, or all of them.
    pub fn refresh(&mut self, ids: &[Text], cx: &mut Context<Self>) {
        let ids: Vec<Text> = if ids.is_empty() { self.specs.iter().map(|spec| spec.id.clone()).collect() } else { ids.to_vec() };
        for id in ids {
            self.load(&id, cx);
        }
    }

    /// Takes the page's new state, and loads the sources whose input it changed once it settles.
    pub(crate) fn set_state(&mut self, state: &Map<String, Value>, cx: &mut Context<Self>) {
        self.state = state.clone();
        let affected: Vec<Text> = self
            .specs
            .iter()
            .filter(|spec| spec.input_scopes().contains(Scope::State))
            .filter(|spec| self.inputs.get(&spec.id) != Some(&self.input_of(spec)))
            .map(|spec| spec.id.clone())
            .collect();
        for id in affected {
            let settle = cx.spawn({
                let id = id.clone();
                async move |this, cx| {
                    cx.background_executor().timer(SETTLE).await;
                    this.update(cx, |this, cx| this.load(&id, cx)).ok();
                }
            });
            self.settling.insert(id, settle);
        }
    }

    fn input_of(&self, spec: &DataSourceSpec) -> Value {
        match &spec.kind {
            SourceKind::Workflow { input, .. } if !input.is_empty() => {
                input.resolve(&Scopes { params: Some(&self.params), state: Some(&self.state), ..Default::default() })
            }
            _ => Value::Object(Map::new()),
        }
    }

    fn load(&mut self, id: &Text, cx: &mut Context<Self>) {
        let Some(spec) = self.specs.iter().find(|spec| spec.id == *id).cloned() else { return };
        let input = self.input_of(&spec);
        self.inputs.insert(id.clone(), input.clone());
        let request = self.sources.entry(id.clone()).or_default().begin();
        if let SourceKind::Static { value } = &spec.kind {
            let value = value.clone();
            self.finish(&spec, request, Ok(value), cx);
            return;
        }
        let loading = self.host.load(&spec, input, SourceContext { params: self.params.clone(), state: self.state.clone() });
        cx.spawn(async move |this, cx| {
            let result = loading.await;
            this.update(cx, |this, cx| this.finish(&spec, request, result, cx)).ok();
        })
        .detach();
        cx.emit(SourceChanged(id.clone()));
        cx.notify();
    }

    /// Takes an answer for a source as if the host had just given it.
    #[cfg(any(test, feature = "test-support"))]
    pub fn answer(&mut self, id: &str, result: Result<Value, String>, cx: &mut Context<Self>) {
        let spec = self.specs.iter().find(|spec| spec.id.as_str() == id).cloned().expect("the page has the source");
        let request = self.sources.entry(spec.id.clone()).or_default().begin();
        self.finish(&spec, request, result, cx);
    }

    fn finish(&mut self, spec: &DataSourceSpec, request: u64, result: Result<Value, String>, cx: &mut Context<Self>) {
        let Some(source) = self.sources.get_mut(&spec.id) else { return };
        if !source.finish(request, result.and_then(|output| spec.select(output))) {
            return;
        }
        if let Some(value) = &source.value {
            self.values.insert(spec.id.clone(), value.clone());
        }
        cx.emit(SourceChanged(spec.id.clone()));
        cx.notify();
    }
}

/// What a data source's input may read, for a host that fills the input in itself.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct SourceContext {
    pub params: Map<String, Value>,
    pub state: Map<String, Value>,
}

/// One control's workflow: the node, which of its actions, and the row it is on.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RunKey {
    pub node: NodeId,
    pub slot: ActionSlot,
    pub row: Option<usize>,
}

/// Runs the workflows of a page. A control cannot start its workflow again while it is running.
pub struct WorkflowRunner {
    host: Rc<dyn PageHost>,
    running: HashSet<RunKey>,
}

/// A workflow finished.
pub(crate) struct RunFinished {
    pub key: RunKey,
    pub result: Result<Value, String>,
}

impl EventEmitter<RunFinished> for WorkflowRunner {}

impl WorkflowRunner {
    pub(crate) fn new(host: Rc<dyn PageHost>) -> Self {
        Self { host, running: HashSet::new() }
    }

    pub fn is_running(&self, key: &RunKey) -> bool {
        self.running.contains(key)
    }

    /// Whether any of a node's actions is running, on this row or on none.
    pub fn is_busy(&self, node: &NodeId, row: Option<usize>) -> bool {
        self.running.iter().any(|key| key.node == *node && key.row == row)
    }

    /// Starts a workflow. Returns false when this control's workflow is still running.
    pub(crate) fn start(&mut self, key: RunKey, workflow: &WorkflowRef, input: Value, cx: &mut Context<Self>) -> bool {
        if !self.running.insert(key.clone()) {
            return false;
        }
        let run = self.host.run(workflow, input);
        cx.spawn(async move |this, cx| {
            let result = run.await;
            this.update(cx, |this, cx| {
                this.running.remove(&key);
                cx.emit(RunFinished { key, result });
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
        true
    }
}
