//! Shared strings and node ids. Cloning either only bumps a reference count.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::borrow::Borrow;
use std::fmt;
use std::ops::Deref;
use std::sync::Arc;

/// An immutable string. It turns into GPUI's `SharedString` without copying.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Text(Arc<str>);

impl Text {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The shared allocation, for handing the text to a UI string type.
    pub fn to_shared(&self) -> Arc<str> {
        self.0.clone()
    }
}

impl Default for Text {
    fn default() -> Self {
        Self(Arc::from(""))
    }
}

impl Deref for Text {
    type Target = str;

    fn deref(&self) -> &str {
        &self.0
    }
}

impl Borrow<str> for Text {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl From<&str> for Text {
    fn from(text: &str) -> Self {
        Self(Arc::from(text))
    }
}

impl From<String> for Text {
    fn from(text: String) -> Self {
        Self(Arc::from(text))
    }
}

impl fmt::Debug for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&*self.0, f)
    }
}

impl fmt::Display for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Serialize for Text {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for Text {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer).map(Self::from)
    }
}

/// Names one node of a page. Ids are unique in a document and stay with a node when it moves, so
/// anything kept for a node, such as the text someone typed, is keyed by its id.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct NodeId(Text);

impl NodeId {
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    pub fn to_shared(&self) -> Arc<str> {
        self.0.to_shared()
    }

    /// The id of `inner` inside an expanded widget placed as `self`.
    pub fn nested(&self, inner: &NodeId) -> NodeId {
        NodeId::from(format!("{self}/{inner}"))
    }

    /// The node of the stored page this id belongs to: the widget, for a node inside a widget.
    pub fn placed(&self) -> NodeId {
        match self.as_str().split_once('/') {
            Some((widget, _)) => NodeId::from(widget),
            None => self.clone(),
        }
    }
}

impl From<&str> for NodeId {
    fn from(id: &str) -> Self {
        Self(Text::from(id))
    }
}

impl From<String> for NodeId {
    fn from(id: String) -> Self {
        Self(Text::from(id))
    }
}

impl Borrow<str> for NodeId {
    fn borrow(&self) -> &str {
        self.as_str()
    }
}

impl fmt::Display for NodeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}
