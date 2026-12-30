//! The page being edited, what is selected, and the way back. Every panel of the editor reads from
//! here, and every change to the page goes through [`DocumentStore::edit`].

use ferrisflow_client::page_inspector::Subject;
use gpui_kit::base::UndoHistory;
use gpui_kit::{ClipboardItem, Context, EventEmitter};
use gpui_kit_json::{Node, NodeId, PageDocument, Place, StyleTokens, Text, WidgetRegistry};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;
use web_time::Instant;

/// Typing in one field is one step back, as long as it does not pause for longer than this.
const TYPING: Duration = Duration::from_secs(1);
const STEPS: usize = 200;

/// The page changed, or something else was selected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreEvent {
    Page,
    Selected,
}

#[derive(Clone)]
struct Snapshot {
    page: Arc<PageDocument>,
    selected: Subject,
}

#[derive(Clone)]
struct Change {
    before: Snapshot,
    after: Snapshot,
}

/// Something copied: a node with everything in it, or only a look.
#[derive(Clone, Debug, PartialEq)]
pub enum Copied {
    Node(Arc<Node>),
    Style(StyleTokens),
}

/// Marks our own text on the clipboard.
const CLIPBOARD: &str = "gpuiKitJson";

impl Copied {
    fn to_text(&self) -> String {
        match self {
            Self::Node(node) => json!({ CLIPBOARD: "node", "node": node.to_json() }),
            Self::Style(style) => json!({ CLIPBOARD: "style", "style": style }),
        }
        .to_string()
    }

    fn from_text(text: &str) -> Option<Self> {
        let mut value: Value = serde_json::from_str(text).ok()?;
        match value[CLIPBOARD].as_str()? {
            "node" => Node::from_json(value["node"].take()).ok().map(|node| Self::Node(Arc::new(node))),
            "style" => serde_json::from_value(value["style"].take()).ok().map(Self::Style),
            _ => None,
        }
    }
}

pub struct DocumentStore {
    page: Arc<PageDocument>,
    selected: Subject,
    history: UndoHistory<Change>,
    /// The setting that was typed in last, and when.
    typing: Option<(Subject, String, Instant)>,
    /// The ids on the page, for the canvas to know what can be selected.
    ids: HashSet<NodeId>,
    copied: Option<Copied>,
}

impl EventEmitter<StoreEvent> for DocumentStore {}

fn ids_of(page: &PageDocument) -> HashSet<NodeId> {
    let mut ids = HashSet::new();
    page.walk(&mut |node| {
        ids.insert(node.id.clone());
    });
    ids
}

impl DocumentStore {
    pub fn new(page: PageDocument) -> Self {
        Self {
            ids: ids_of(&page),
            page: Arc::new(page),
            selected: Subject::Page,
            history: UndoHistory::new().max_undos(STEPS),
            typing: None,
            copied: None,
        }
    }

    pub fn page(&self) -> &Arc<PageDocument> {
        &self.page
    }

    pub fn selected(&self) -> &Subject {
        &self.selected
    }

    pub fn selected_node(&self) -> Option<&Arc<Node>> {
        match &self.selected {
            Subject::Node(id) => self.page.node(id),
            Subject::Page => None,
        }
    }

    pub fn has(&self, id: &NodeId) -> bool {
        self.ids.contains(id)
    }

    /// The dialog the selection is in, which is what the canvas shows then.
    pub fn shown_overlay(&self) -> Option<Text> {
        let Subject::Node(id) = &self.selected else { return None };
        let top = self.page.ancestors(id).into_iter().next().unwrap_or_else(|| id.clone());
        self.page.overlays.iter().find(|overlay| overlay.root.id == top).map(|overlay| overlay.id.clone())
    }

    pub fn select(&mut self, subject: Subject, cx: &mut Context<Self>) {
        let there = match &subject {
            Subject::Node(id) => self.has(id),
            Subject::Page => true,
        };
        if there && self.selected != subject {
            self.selected = subject;
            self.typing = None;
            cx.emit(StoreEvent::Selected);
            cx.notify();
        }
    }

    /// Changes the page. Nothing happens when `edit` fails or leaves the page as it was.
    pub fn edit<R, E>(
        &mut self, cx: &mut Context<Self>, edit: impl FnOnce(&mut PageDocument, &mut Subject) -> Result<R, E>,
    ) -> Result<R, E> {
        self.typing = None;
        self.change(cx, edit)
    }

    /// Changes one setting of the selection as someone types. Letters typed after each other are
    /// undone together.
    pub fn type_into<E>(
        &mut self, key: &str, cx: &mut Context<Self>, edit: impl FnOnce(&mut PageDocument, &Subject) -> Result<(), E>,
    ) -> Result<(), E> {
        let now = Instant::now();
        let goes_on = self.typing.as_ref().is_some_and(|(subject, last, at)| {
            *subject == self.selected && last == key && now.duration_since(*at) < TYPING
        });
        if goes_on {
            self.history.start_grouping();
        }
        let result = self.change(cx, |page, selected| edit(page, selected));
        self.history.end_grouping();
        self.typing = Some((self.selected.clone(), key.to_owned(), now));
        result
    }

    fn change<R, E>(
        &mut self, cx: &mut Context<Self>, edit: impl FnOnce(&mut PageDocument, &mut Subject) -> Result<R, E>,
    ) -> Result<R, E> {
        let before = Snapshot { page: self.page.clone(), selected: self.selected.clone() };
        // Only the parts that change are copied: the rest of the page is shared.
        let mut page = (*self.page).clone();
        let mut selected = self.selected.clone();
        let result = edit(&mut page, &mut selected)?;
        if page != *self.page {
            let after = Snapshot { page: Arc::new(page), selected };
            self.history.push(Change { before, after: after.clone() });
            self.show(after, cx);
        } else if selected != self.selected {
            self.select(selected, cx);
        }
        Ok(result)
    }

    fn show(&mut self, snapshot: Snapshot, cx: &mut Context<Self>) {
        self.page = snapshot.page;
        self.ids = ids_of(&self.page);
        let selected = match snapshot.selected {
            Subject::Node(id) if !self.has(&id) => Subject::Page,
            selected => selected,
        };
        let moved = selected != self.selected;
        self.selected = selected;
        cx.emit(StoreEvent::Page);
        if moved {
            cx.emit(StoreEvent::Selected);
        }
        cx.notify();
    }

    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    pub fn undo(&mut self, cx: &mut Context<Self>) {
        self.typing = None;
        if let Some(change) = self.history.undo().and_then(|changes| changes.into_iter().next_back()) {
            self.show(change.before, cx);
        }
    }

    pub fn redo(&mut self, cx: &mut Context<Self>) {
        self.typing = None;
        if let Some(change) = self.history.redo().and_then(|changes| changes.into_iter().next_back()) {
            self.show(change.after, cx);
        }
    }

    // What the panels and the keyboard do.

    /// Puts a new component on the page, at `place` or near the selection, and selects it.
    pub fn insert_component(&mut self, component: &str, place: Option<Place>, cx: &mut Context<Self>) {
        let Some(node) = self.page.starter(component) else { return };
        self.insert(node, place, cx);
    }

    /// Puts a plugin's widget on the page, with its inputs at their defaults.
    pub fn insert_widget(&mut self, name: &str, place: Option<Place>, cx: &mut Context<Self>) {
        let kind = gpui_kit_json::NodeKind::from_parts("Widget", json!({ "name": name }));
        let Ok(kind) = kind else { return };
        let node = self.page.with_fresh_ids(&Node::new("new", kind));
        self.insert(node, place, cx);
    }

    fn insert(&mut self, node: Node, place: Option<Place>, cx: &mut Context<Self>) {
        let component = node.kind.component();
        let near = match &self.selected {
            Subject::Node(id) => id.clone(),
            Subject::Page => self.page.root.id.clone(),
        };
        let place = place.unwrap_or_else(|| self.page.place_near(&near, component));
        let id = node.id.clone();
        self.edit(cx, |page, selected| {
            *selected = Subject::Node(id);
            page.insert(&place, Arc::new(node)).then_some(()).ok_or(())
        })
        .ok();
    }

    pub fn move_node(&mut self, id: &NodeId, place: &Place, cx: &mut Context<Self>) {
        self.edit(cx, |page, selected| {
            *selected = Subject::Node(id.clone());
            page.move_node(id, place).then_some(()).ok_or(())
        })
        .ok();
    }

    /// Where a node goes when it moves one place up or down among its neighbours.
    pub fn neighbour_place(&self, id: &NodeId, down: bool) -> Option<Place> {
        let place = self.page.place_of(id)?;
        let count = self.page.node(&place.parent)?.children.len();
        match down {
            true if place.index + 1 < count => Some(Place { index: place.index + 2, ..place }),
            false if place.index > 0 => Some(Place { index: place.index - 1, ..place }),
            _ => None,
        }
    }

    /// Takes a node off the page. What comes after it is selected, else what it was in.
    pub fn remove(&mut self, id: &NodeId, cx: &mut Context<Self>) {
        self.edit(cx, |page, selected| {
            let place = page.place_of(id).ok_or(())?;
            page.remove(id).ok_or(())?;
            let parent = page.node(&place.parent).ok_or(())?;
            let next = parent.children.get(place.index).or(parent.children.last()).unwrap_or(parent);
            *selected = if next.id == page.root.id { Subject::Page } else { Subject::Node(next.id.clone()) };
            Ok::<_, ()>(())
        })
        .ok();
    }

    pub fn duplicate(&mut self, id: &NodeId, cx: &mut Context<Self>) {
        self.edit(cx, |page, selected| {
            *selected = Subject::Node(page.duplicate(id).ok_or(())?);
            Ok::<_, ()>(())
        })
        .ok();
    }

    pub fn toggle_hidden(&mut self, id: &NodeId, cx: &mut Context<Self>) {
        self.edit(cx, |page, _| page.edit_node(id, |node| node.hidden = !node.hidden).ok_or(())).ok();
    }

    pub fn copy(&mut self, id: &NodeId, only_style: bool, cx: &mut Context<Self>) {
        let Some(node) = self.page.node(id) else { return };
        let copied = if only_style { Copied::Style(node.style.clone()) } else { Copied::Node(node.clone()) };
        cx.write_to_clipboard(ClipboardItem::new_string(copied.to_text()));
        self.copied = Some(copied);
        cx.notify();
    }

    /// Puts what was copied near a node, or gives the node the copied look. The clipboard comes first,
    /// so nodes can be copied from one page to another.
    pub fn paste(&mut self, id: &NodeId, cx: &mut Context<Self>) {
        let clipboard = cx.read_from_clipboard().and_then(|item| item.text());
        let copied = clipboard.as_deref().and_then(Copied::from_text).or_else(|| self.copied.clone());
        match copied {
            Some(Copied::Node(node)) => {
                let node = self.page.with_fresh_ids(&node);
                let place = self.page.place_near(id, node.kind.component());
                self.insert(node, Some(place), cx);
            }
            Some(Copied::Style(style)) => {
                self.edit(cx, |page, _| page.edit_node(id, |node| node.style = style).ok_or(())).ok();
            }
            None => {}
        }
    }

    pub fn replace(&mut self, page: PageDocument, cx: &mut Context<Self>) {
        self.type_into("document", cx, |now, _| {
            *now = page;
            Ok::<_, ()>(())
        })
        .ok();
    }

    /// The page with its widgets filled in, as the canvas draws it.
    pub fn drawn(&self, widgets: &WidgetRegistry) -> Arc<PageDocument> {
        if widgets.is_empty() { self.page.clone() } else { Arc::new(self.page.expanded(widgets)) }
    }
}
