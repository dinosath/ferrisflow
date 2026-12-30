//! Edits to a page. Each one changes only the nodes from the root to the edit and shares the rest, so
//! an earlier version of a page is cheap to keep for undo.

use crate::{Node, NodeId, NodeKind, PageDocument};
use std::collections::HashSet;
use std::sync::Arc;

/// Where a node is placed: in `parent`, before the child now at `index`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub parent: NodeId,
    pub index: usize,
}

fn find<'a>(node: &'a Arc<Node>, id: &NodeId) -> Option<&'a Arc<Node>> {
    if node.id == *id {
        return Some(node);
    }
    node.children.iter().find_map(|child| find(child, id))
}

/// Runs `edit` on the node with this id, copying only the nodes above it.
fn edit_in<R>(node: &mut Arc<Node>, id: &NodeId, edit: &mut Option<impl FnOnce(&mut Node) -> R>) -> Option<R> {
    if node.id == *id {
        return edit.take().map(|edit| edit(Arc::make_mut(node)));
    }
    let index = node.children.iter().position(|child| find(child, id).is_some())?;
    edit_in(&mut Arc::make_mut(node).children[index], id, edit)
}

impl PageDocument {
    pub fn node(&self, id: &NodeId) -> Option<&Arc<Node>> {
        self.roots().find_map(|root| find(root, id))
    }

    /// Where a node is. `None` for a top node and for one that is not on the page.
    pub fn place_of(&self, id: &NodeId) -> Option<Place> {
        fn within(node: &Arc<Node>, id: &NodeId) -> Option<Place> {
            match node.children.iter().position(|child| child.id == *id) {
                Some(index) => Some(Place { parent: node.id.clone(), index }),
                None => node.children.iter().find_map(|child| within(child, id)),
            }
        }
        self.roots().find_map(|root| within(root, id))
    }

    /// The ids from the top node down to this one, without it.
    pub fn ancestors(&self, id: &NodeId) -> Vec<NodeId> {
        let mut found = Vec::new();
        let mut at = id.clone();
        while let Some(place) = self.place_of(&at) {
            found.push(place.parent.clone());
            at = place.parent;
        }
        found.reverse();
        found
    }

    /// Changes one node. Returns `None` when it is not on the page.
    pub fn edit_node<R>(&mut self, id: &NodeId, edit: impl FnOnce(&mut Node) -> R) -> Option<R> {
        let mut edit = Some(edit);
        if find(&self.root, id).is_some() {
            return edit_in(&mut self.root, id, &mut edit);
        }
        let overlay = self.overlays.iter_mut().find(|overlay| find(&overlay.root, id).is_some())?;
        edit_in(&mut overlay.root, id, &mut edit)
    }

    /// Whether `component` may be put directly in the node `parent`.
    pub fn accepts(&self, parent: &NodeId, component: &str) -> bool {
        self.node(parent).is_some_and(|parent| parent.accepts(component))
    }

    /// The closest place for a new `component` when `selected` is selected: inside it when it can hold
    /// one, else right after it.
    pub fn place_near(&self, selected: &NodeId, component: &str) -> Place {
        let mut at = selected.clone();
        if let Some(node) = self.node(&at).filter(|node| node.accepts(component)) {
            return Place { parent: at, index: node.children.len() };
        }
        while let Some(place) = self.place_of(&at) {
            if self.accepts(&place.parent, component) {
                return Place { index: place.index + 1, ..place };
            }
            at = place.parent;
        }
        Place { parent: self.root.id.clone(), index: self.root.children.len() }
    }

    /// Puts a node on the page. Returns whether its place takes it.
    pub fn insert(&mut self, place: &Place, node: Arc<Node>) -> bool {
        if !self.accepts(&place.parent, node.kind.component()) {
            return false;
        }
        self.edit_node(&place.parent, |parent| {
            let index = place.index.min(parent.children.len());
            parent.children.insert(index, node);
        })
        .is_some()
    }

    /// Takes a node off the page, with everything in it. Top nodes stay.
    pub fn remove(&mut self, id: &NodeId) -> Option<Arc<Node>> {
        let place = self.place_of(id)?;
        self.edit_node(&place.parent, |parent| parent.children.remove(place.index))
    }

    /// Moves a node. Refused when the new place does not take it or is inside the node itself.
    pub fn move_node(&mut self, id: &NodeId, place: &Place) -> bool {
        let Some(from) = self.place_of(id) else { return false };
        let Some(node) = self.node(id).cloned() else { return false };
        if find(&node, &place.parent).is_some() || !self.accepts(&place.parent, node.kind.component()) {
            return false;
        }
        // Taking the node out shifts the places after it.
        let shift = usize::from(from.parent == place.parent && from.index < place.index);
        let place = Place { parent: place.parent.clone(), index: place.index - shift };
        if place == from {
            return false;
        }
        self.remove(id).is_some_and(|node| self.insert(&place, node))
    }

    /// A copy of `node` whose ids are not used on this page yet.
    pub fn with_fresh_ids(&self, node: &Node) -> Node {
        fn fresh(node: &Node, used: &mut HashSet<NodeId>) -> Node {
            let base = node.kind.component().to_ascii_lowercase().replace('_', "-");
            let id = (1..)
                .map(|number| NodeId::from(format!("{base}-{number}")))
                .find(|id| !used.contains(id))
                .unwrap_or_default();
            used.insert(id.clone());
            let mut copy = node.clone();
            copy.id = id;
            copy.children = node.children.iter().map(|child| Arc::new(fresh(child, used))).collect();
            copy
        }
        let mut used = HashSet::new();
        self.walk(&mut |node| {
            used.insert(node.id.clone());
        });
        fresh(node, &mut used)
    }

    /// Puts a copy of a node right after it, and returns the copy's id.
    pub fn duplicate(&mut self, id: &NodeId) -> Option<NodeId> {
        let place = self.place_of(id)?;
        let copy = self.with_fresh_ids(self.node(id)?);
        let new_id = copy.id.clone();
        self.insert(&Place { index: place.index + 1, ..place }, Arc::new(copy)).then_some(new_id)
    }

    /// A new node of `component` with sensible starting content, with unused ids.
    pub fn starter(&self, component: &str) -> Option<Node> {
        let kind = NodeKind::from_parts(component, crate::starter::props(component)).ok()?;
        let mut node = Node::new("new", kind);
        node.children = crate::starter::children(component);
        node.style = crate::starter::style(component);
        Some(self.with_fresh_ids(&node))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::COMPONENTS;
    use serde_json::json;

    fn page() -> PageDocument {
        PageDocument::from_json(json!({ "schemaVersion": 2, "id": "p", "name": "P", "root": {
            "id": "root", "component": "v_flex", "children": [
                { "id": "row", "component": "h_flex", "children": [{ "id": "a", "component": "text" }, { "id": "b", "component": "text" }] },
                { "id": "box", "component": "GroupBox", "children": [{ "id": "c", "component": "Button" }] },
            ],
        }, "overlays": [{ "id": "d", "root": { "id": "dialog", "component": "v_flex", "children": [{ "id": "e", "component": "text" }] } }] }))
        .unwrap()
    }

    fn order(page: &PageDocument, id: &str) -> Vec<String> {
        page.node(&id.into()).unwrap().children.iter().map(|child| child.id.to_string()).collect()
    }

    fn place(parent: &str, index: usize) -> Place {
        Place { parent: parent.into(), index }
    }

    #[test]
    fn an_edit_shares_what_it_did_not_touch() {
        let before = page();
        let mut after = before.clone();
        after.edit_node(&"a".into(), |node| node.name = "First".into()).unwrap();
        assert_eq!(&*after.node(&"a".into()).unwrap().name, "First");
        assert_eq!(&*before.node(&"a".into()).unwrap().name, "");
        for id in ["b", "box", "c", "dialog"] {
            let id = id.into();
            assert!(Arc::ptr_eq(before.node(&id).unwrap(), after.node(&id).unwrap()), "{id} should be shared");
        }
    }

    #[test]
    fn nodes_move_within_and_between_parents() {
        let mut page = page();
        assert!(page.move_node(&"a".into(), &place("row", 2)));
        assert_eq!(order(&page, "row"), ["b", "a"]);
        assert!(page.move_node(&"c".into(), &place("row", 1)));
        assert_eq!(order(&page, "row"), ["b", "c", "a"]);
        assert!(order(&page, "box").is_empty());
        assert!(page.move_node(&"e".into(), &place("box", 0)), "a node can leave a dialog");
    }

    #[test]
    fn impossible_moves_change_nothing() {
        let mut page = page();
        let before = page.clone();
        assert!(!page.move_node(&"row".into(), &place("row", 0)), "into itself");
        assert!(!page.move_node(&"a".into(), &place("c", 0)), "into a button");
        assert!(!page.move_node(&"root".into(), &place("box", 0)), "the root");
        assert!(!page.move_node(&"a".into(), &place("row", 0)), "where it already is");
        assert!(!page.move_node(&"a".into(), &place("gone", 0)));
        assert_eq!(page, before);
        assert!(page.remove(&"root".into()).is_none());
    }

    #[test]
    fn a_copy_gets_its_own_ids() {
        let mut page = page();
        let copy = page.duplicate(&"row".into()).unwrap();
        assert_eq!(order(&page, "root"), ["row", copy.as_str(), "box"]);
        assert_eq!(order(&page, copy.as_str()).len(), 2);
        assert!(page.issues().is_empty(), "{:?}", page.issues());
    }

    #[test]
    fn a_new_node_goes_in_or_after_the_selection() {
        let page = page();
        assert_eq!(page.place_near(&"box".into(), "text"), place("box", 1));
        assert_eq!(page.place_near(&"a".into(), "text"), place("row", 1));
        assert_eq!(page.place_near(&"gone".into(), "text"), place("root", 2));
    }

    #[test]
    fn every_component_starts_out_valid() {
        for spec in COMPONENTS.iter().filter(|spec| !["Widget", "Slot"].contains(&spec.name)) {
            let mut page = page();
            let node = page.starter(spec.name).unwrap_or_else(|| panic!("{} has no starter", spec.name));
            let mut parent = "root".into();
            if let Some(inside) = spec.inside {
                let holder = page.starter(inside).unwrap();
                parent = holder.id.clone();
                page.insert(&place("root", 0), Arc::new(holder));
            }
            let node = page.with_fresh_ids(&node);
            assert!(page.insert(&Place { parent, index: 0 }, Arc::new(node)), "{}", spec.name);
            assert_eq!(page.issues(), [], "{}", spec.name);
        }
    }
}
