//! What a table of records remembers and decides: which columns it shows and in what order, how rows
//! compare, and which rows are selected. Nothing here draws; `render::table` puts it on screen.

use serde_json::{Map, Value, json};
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashSet};
use std::hash::Hash;

/// What the layout needs to know about a column. A column is always named by its key, never its place.
#[derive(Clone, Debug, PartialEq)]
pub struct ColumnRule {
    pub key: String,
    /// Whether it may be hidden.
    pub hideable: bool,
    /// Whether it shows until someone decides otherwise.
    pub visible: bool,
}

/// The order a table starts in: a column, and whether it runs from the largest to the smallest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SortBy {
    pub key: String,
    pub descending: bool,
}

impl SortBy {
    /// What a click on the heading of `key` leads to: largest first, then smallest first, then the
    /// table's own order, as GPUI Kit's tables do.
    pub fn next(current: Option<&SortBy>, key: &str) -> Option<SortBy> {
        match current.filter(|sort| sort.key == key) {
            None => Some(SortBy { key: key.to_owned(), descending: true }),
            Some(sort) if sort.descending => Some(SortBy { key: key.to_owned(), descending: false }),
            Some(_) => None,
        }
    }
}

/// How someone arranged a table.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TableLayout {
    rules: Vec<ColumnRule>,
    /// Every column's key, in order, hidden ones included.
    order: Vec<String>,
    hidden: HashSet<String>,
    /// Widths someone chose, in rems, so they grow with the text.
    widths: BTreeMap<String, f32>,
    sort: Option<SortBy>,
}

/// The version of the stored form. Anything else is ignored.
const VERSION: u64 = 1;
/// The widths a stored layout may ask for, in rems.
const WIDTHS: std::ops::RangeInclusive<f32> = 1.0..=100.0;

impl TableLayout {
    /// The layout before anyone changed it.
    pub fn new(rules: Vec<ColumnRule>) -> Self {
        let order = rules.iter().map(|rule| rule.key.clone()).collect();
        let hidden = rules.iter().filter(|rule| !rule.visible).map(|rule| rule.key.clone()).collect();
        let mut layout = Self { rules, order, hidden, widths: BTreeMap::new(), sort: None };
        layout.keep_one_visible();
        layout
    }

    /// Reads a stored layout. Columns that are gone are dropped, new ones follow the others, and text
    /// that is no layout gives the defaults.
    pub fn load(rules: Vec<ColumnRule>, text: &str) -> Self {
        let mut layout = Self::new(rules);
        let Ok(Value::Object(stored)) = serde_json::from_str::<Value>(text) else { return layout };
        if stored.get("v").and_then(Value::as_u64) != Some(VERSION) {
            return layout;
        }
        let strings = |name: &str| -> Vec<String> {
            let items = stored.get(name).and_then(Value::as_array).into_iter().flatten();
            items.filter_map(Value::as_str).map(str::to_owned).collect()
        };
        let known: HashSet<String> = layout.order.iter().cloned().collect();
        let mut order: Vec<String> = Vec::new();
        for key in strings("o") {
            if known.contains(&key) && !order.contains(&key) {
                order.push(key);
            }
        }
        let added: Vec<String> = layout.order.iter().filter(|key| !order.contains(key)).cloned().collect();
        order.extend(added);
        layout.order = order;
        for key in strings("t") {
            let hideable = layout.rule(&key).is_some_and(|rule| rule.hideable);
            if hideable && !layout.hidden.remove(&key) {
                layout.hidden.insert(key);
            }
        }
        for (key, width) in stored.get("w").and_then(Value::as_object).into_iter().flatten() {
            let width = width.as_f64().map(|width| width as f32).filter(|width| WIDTHS.contains(width));
            if let Some(width) = width.filter(|_| known.contains(key)) {
                layout.widths.insert(key.clone(), width);
            }
        }
        if let Some([Value::String(key), Value::Bool(descending)]) = stored.get("s").and_then(Value::as_array).map(Vec::as_slice)
            && known.contains(key)
        {
            layout.sort = Some(SortBy { key: key.clone(), descending: *descending });
        }
        layout.keep_one_visible();
        layout
    }

    /// The layout as text, holding only what differs from the defaults: `o` the order, `t` the columns
    /// whose visibility was toggled, `w` the widths and `s` the sort.
    pub fn save(&self) -> String {
        let defaults = Self::new(self.rules.clone());
        let mut stored = Map::from_iter([("v".to_owned(), json!(VERSION))]);
        if self.order != defaults.order {
            stored.insert("o".into(), json!(self.order));
        }
        let toggled: Vec<&String> =
            self.order.iter().filter(|key| self.hidden.contains(*key) != defaults.hidden.contains(*key)).collect();
        if !toggled.is_empty() {
            stored.insert("t".into(), json!(toggled));
        }
        if !self.widths.is_empty() {
            // Two decimals are finer than a pixel, and short.
            let short = |width: f32| (f64::from(width) * 100.).round() / 100.;
            let widths: Map<String, Value> =
                self.widths.iter().map(|(key, width)| (key.clone(), json!(short(*width)))).collect();
            stored.insert("w".into(), Value::Object(widths));
        }
        if let Some(sort) = &self.sort {
            stored.insert("s".into(), json!([sort.key, sort.descending]));
        }
        Value::Object(stored).to_string()
    }

    /// Takes the table's columns as they are now, keeping what was arranged for those that stay.
    pub fn set_rules(&mut self, rules: Vec<ColumnRule>) {
        if rules != self.rules {
            *self = Self::load(rules, &self.save_all());
        }
    }

    /// [`save`](Self::save) with the whole order, so columns that are added later end up last.
    fn save_all(&self) -> String {
        let mut stored: Value = serde_json::from_str(&self.save()).unwrap_or_default();
        stored["o"] = json!(self.order);
        stored.to_string()
    }

    fn rule(&self, key: &str) -> Option<&ColumnRule> {
        self.rules.iter().find(|rule| rule.key == key)
    }

    /// Every column, hidden ones included, in order.
    pub fn order(&self) -> &[String] {
        &self.order
    }

    /// The columns to draw, in order.
    pub fn visible(&self) -> impl Iterator<Item = &String> {
        self.order.iter().filter(|key| !self.hidden.contains(*key))
    }

    pub fn is_visible(&self, key: &str) -> bool {
        self.rule(key).is_some() && !self.hidden.contains(key)
    }

    /// Whether the column's visibility can change now. The last visible column cannot be hidden.
    pub fn can_toggle(&self, key: &str) -> bool {
        self.rule(key).is_some_and(|rule| rule.hideable) && (!self.is_visible(key) || self.visible().count() > 1)
    }

    /// Shows or hides a column. Returns whether anything changed.
    pub fn set_visible(&mut self, key: &str, visible: bool) -> bool {
        if self.is_visible(key) == visible || !self.can_toggle(key) {
            return false;
        }
        if visible { self.hidden.remove(key) } else { self.hidden.insert(key.to_owned()) }
    }

    fn keep_one_visible(&mut self) {
        if self.visible().next().is_none()
            && let Some(first) = self.order.first()
        {
            self.hidden.remove(first);
        }
    }

    /// Puts `key` where `target` is, moving the ones between along. Returns whether anything changed.
    pub fn move_onto(&mut self, key: &str, target: &str) -> bool {
        let at = |wanted: &str| self.order.iter().position(|key| key == wanted);
        let (Some(from), Some(to)) = (at(key), at(target)) else { return false };
        if from == to {
            return false;
        }
        let key = self.order.remove(from);
        self.order.insert(to, key);
        true
    }

    /// Moves a column one place up or down the list. Returns whether anything changed.
    pub fn step(&mut self, key: &str, down: bool) -> bool {
        let Some(from) = self.order.iter().position(|column| column == key) else { return false };
        let to = if down { from + 1 } else { from.wrapping_sub(1) };
        if to >= self.order.len() {
            return false;
        }
        self.order.swap(from, to);
        true
    }

    /// Moves the visible column at `from` to `to`, both counted among the visible ones.
    pub fn move_visible(&mut self, from: usize, to: usize) -> bool {
        let visible: Vec<String> = self.visible().cloned().collect();
        match (visible.get(from), visible.get(to)) {
            (Some(key), Some(target)) => self.move_onto(key, target),
            _ => false,
        }
    }

    pub fn width(&self, key: &str) -> Option<f32> {
        self.widths.get(key).copied()
    }

    pub fn set_width(&mut self, key: &str, rems: f32) {
        if self.rule(key).is_some() {
            self.widths.insert(key.to_owned(), rems.clamp(*WIDTHS.start(), *WIDTHS.end()));
        }
    }

    pub fn sort(&self) -> Option<&SortBy> {
        self.sort.as_ref()
    }

    pub fn set_sort(&mut self, sort: Option<SortBy>) {
        self.sort = sort.filter(|sort| self.rule(&sort.key).is_some());
    }

    /// Puts the order, the visibility and the widths back. The sort stays: it is set on the headings.
    pub fn reset(&mut self) {
        let sort = self.sort.take();
        *self = Self::new(std::mem::take(&mut self.rules));
        self.sort = sort;
    }

    /// Whether [`reset`](Self::reset) would change nothing.
    pub fn is_default(&self) -> bool {
        let defaults = Self::new(self.rules.clone());
        self.order == defaults.order && self.hidden == defaults.hidden && self.widths.is_empty()
    }
}

/// The preference key a table's layout is stored under. A store takes at most 64 characters, so an id
/// that is too long is shortened to its hash.
pub fn layout_key(id: &str) -> String {
    const PREFIX: &str = "ui.tbl.";
    if PREFIX.len() + id.len() <= 64 {
        return format!("{PREFIX}{id}");
    }
    format!("{PREFIX}{:016x}", fingerprint(id))
}

/// A short, stable number for a text (64-bit FNV-1a). It stays the same between versions of the app,
/// which the standard library's hasher does not promise.
pub fn fingerprint(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3))
}

/// What a cell sorts by, read from the value rather than from the text it shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum SortValue {
    /// Nothing there. These rows come last, whichever way the column is sorted.
    #[default]
    Empty,
    Bool(bool),
    Number(f64),
    /// Seconds since 1970, in UTC.
    Time(f64),
    Text(String),
}

impl SortValue {
    pub fn text(text: &str) -> Self {
        let text = text.trim();
        if text.is_empty() { Self::Empty } else { Self::Text(text.to_lowercase()) }
    }

    /// A date or a time as text. What is neither sorts as text.
    pub fn time(text: &str) -> Self {
        seconds(text.trim()).map_or_else(|| Self::text(text), Self::Time)
    }

    pub fn number(number: impl Into<f64>) -> Self {
        let number = number.into();
        if number.is_nan() { Self::Empty } else { Self::Number(number) }
    }

    /// A value of a record: numbers, also those stored as text, dates, and everything else as text.
    pub fn of(value: &Value) -> Self {
        match value {
            Value::Null => Self::Empty,
            Value::Bool(value) => Self::Bool(*value),
            Value::Number(number) => number.as_f64().map_or(Self::Empty, Self::number),
            Value::String(text) => match text.trim().parse::<f64>() {
                Ok(number) if number.is_finite() => Self::Number(number),
                _ => Self::time(text),
            },
            Value::Array(items) if items.is_empty() => Self::Empty,
            Value::Object(map) if map.is_empty() => Self::Empty,
            other => Self::text(&other.to_string()),
        }
    }

    fn rank(&self) -> u8 {
        match self {
            Self::Bool(_) => 0,
            Self::Number(_) => 1,
            Self::Time(_) => 2,
            Self::Text(_) => 3,
            Self::Empty => 4,
        }
    }

    /// The order of two rows. Empty values come last both ways.
    pub fn order(&self, other: &Self, descending: bool) -> Ordering {
        let order = match (self, other) {
            (Self::Empty, Self::Empty) => return Ordering::Equal,
            (Self::Empty, _) => return Ordering::Greater,
            (_, Self::Empty) => return Ordering::Less,
            (Self::Bool(a), Self::Bool(b)) => a.cmp(b),
            (Self::Number(a), Self::Number(b)) | (Self::Time(a), Self::Time(b)) => a.total_cmp(b),
            (Self::Text(a), Self::Text(b)) => a.cmp(b),
            (a, b) => a.rank().cmp(&b.rank()),
        };
        if descending { order.reverse() } else { order }
    }
}

/// `2026-12-30`, optionally with a time after a `T` or a space, fractions of a second and a zone.
fn seconds(text: &str) -> Option<f64> {
    let number = |range: std::ops::Range<usize>| -> Option<i64> {
        let digits = text.get(range)?;
        digits.bytes().all(|byte| byte.is_ascii_digit()).then(|| digits.parse().ok())?
    };
    let sign = |at: usize, expected: &[u8]| text.as_bytes().get(at).is_some_and(|byte| expected.contains(byte));
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    if !sign(4, b"-") || !sign(7, b"-") || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    // Days since 1970, counting years from March so that the leap day is the last one.
    let (y, m) = if month > 2 { (year, month - 3) } else { (year - 1, month + 9) };
    let days = 365 * y + y.div_euclid(4) - y.div_euclid(100) + y.div_euclid(400) + (153 * m + 2) / 5 + day - 1 - 719_468;
    let midnight = days as f64 * 86_400.;
    if text.len() == 10 {
        return Some(midnight);
    }
    let (hour, minute) = (number(11..13)?, number(14..16)?);
    if !sign(10, b"T ") || !sign(13, b":") || hour > 24 || minute > 59 {
        return None;
    }
    let mut rest = text.get(16..)?;
    let mut second = 0.;
    if let Some(after) = rest.strip_prefix(':') {
        let end = after.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(after.len());
        second = after[..end].parse().ok()?;
        rest = &after[end..];
    }
    let rest = rest.trim();
    let offset = match rest {
        "" | "Z" | "z" | "UTC" => 0,
        zone => {
            let west = zone.starts_with('-');
            let digits: String = zone.strip_prefix(['+', '-'])?.chars().filter(|c| *c != ':').collect();
            if !matches!(digits.len(), 2 | 4) || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            let hours: i64 = digits[..2].parse().ok()?;
            let minutes: i64 = digits.get(2..).filter(|rest| !rest.is_empty()).map_or(Some(0), |rest| rest.parse().ok())?;
            (hours * 60 + minutes) * if west { -60 } else { 60 }
        }
    };
    Some(midnight + (hour * 3600 + minute * 60 - offset) as f64 + second)
}

/// How much of the shown rows is selected, as the checkbox above them says it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Checked {
    None,
    Some,
    All,
}

/// The selected rows, by their keys. Sorting, searching and reloading do not change them.
#[derive(Clone, Debug)]
pub struct RowSelection<K> {
    keys: HashSet<K>,
    /// Where the next range starts: the row that was toggled last.
    anchor: Option<K>,
}

impl<K> Default for RowSelection<K> {
    fn default() -> Self {
        Self { keys: HashSet::new(), anchor: None }
    }
}

impl<K: Clone + Eq + Hash> RowSelection<K> {
    pub fn len(&self) -> usize {
        self.keys.len()
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    pub fn contains(&self, key: &K) -> bool {
        self.keys.contains(key)
    }

    /// Selects or deselects one row and leaves the others alone.
    pub fn set(&mut self, key: K, selected: bool) {
        self.anchor = Some(key.clone());
        if selected {
            self.keys.insert(key);
        } else {
            self.keys.remove(&key);
        }
    }

    /// Selects from the row that was toggled last to `key`, in the order the rows are shown. Without
    /// such a row in sight it selects `key` alone. The start stays, so the range can be changed.
    pub fn extend_to(&mut self, key: &K, shown: &[K]) {
        let at = |wanted: &K| shown.iter().position(|key| key == wanted);
        let Some(to) = at(key) else { return };
        match self.anchor.as_ref().and_then(at) {
            Some(from) => self.keys.extend(shown[from.min(to)..=from.max(to)].iter().cloned()),
            None => self.set(key.clone(), true),
        }
    }

    /// Selects every shown row as well.
    pub fn add_all(&mut self, shown: &[K]) {
        self.keys.extend(shown.iter().cloned());
    }

    /// What the checkbox above the rows does: selects the shown rows, or lets go of them when all are.
    pub fn toggle_all(&mut self, shown: &[K]) {
        if self.checked(shown) == Checked::All {
            for key in shown {
                self.keys.remove(key);
            }
        } else {
            self.add_all(shown);
        }
        self.anchor = None;
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Selects exactly these rows, such as the ones that could not be deleted.
    pub fn replace(&mut self, keys: impl IntoIterator<Item = K>) {
        self.keys = keys.into_iter().collect();
        self.anchor = None;
    }

    /// Lets go of rows that no longer exist. Returns whether any were.
    pub fn prune(&mut self, exists: impl Fn(&K) -> bool) -> bool {
        let before = self.keys.len();
        self.keys.retain(&exists);
        self.anchor = self.anchor.take().filter(exists);
        self.keys.len() != before
    }

    pub fn checked(&self, shown: &[K]) -> Checked {
        let selected = shown.iter().filter(|key| self.keys.contains(key)).count();
        match selected {
            0 => Checked::None,
            count if count == shown.len() => Checked::All,
            _ => Checked::Some,
        }
    }

    /// How many selected rows are not among the shown ones.
    pub fn out_of_sight(&self, shown: &[K]) -> usize {
        self.keys.len() - shown.iter().filter(|key| self.keys.contains(key)).count()
    }
}

/// The words for doing something to one or more records.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wording {
    /// The command, such as `Delete`.
    pub verb: &'static str,
    /// What it did, such as `deleted`.
    pub done: &'static str,
    pub one: &'static str,
    pub many: &'static str,
}

impl Wording {
    pub const fn delete(one: &'static str, many: &'static str) -> Self {
        Self { verb: "Delete", done: "deleted", one, many }
    }

    fn count(&self, count: usize) -> String {
        format!("{count} {}", if count == 1 { self.one } else { self.many })
    }

    /// The question before doing it: one record by name, several by number.
    pub fn question(&self, names: &[impl AsRef<str>]) -> String {
        match names {
            [name] => format!("{} “{}”?", self.verb, name.as_ref()),
            _ => format!("{} {}?", self.verb, self.count(names.len())),
        }
    }

    /// Says that it worked for one record.
    pub fn succeeded(&self, name: &str) -> String {
        format!("{} “{name}”.", capital(self.done))
    }

    /// Says that it did not work for one record, and why.
    pub fn refused(&self, name: &str, reason: &str) -> String {
        format!("“{name}” couldn’t be {}: {}.", self.done, reason.trim_end_matches('.'))
    }

    /// The first few names, for a question about several records.
    pub fn list(&self, names: &[impl AsRef<str>]) -> Option<String> {
        const SHOWN: usize = 5;
        if names.len() < 2 {
            return None;
        }
        let shown: Vec<String> = names.iter().take(SHOWN).map(|name| format!("“{}”", name.as_ref())).collect();
        let more = names.len().saturating_sub(SHOWN);
        Some(if more == 0 { shown.join(", ") } else { format!("{} and {more} more", shown.join(", ")) })
    }

    /// What to say afterwards, given how many it worked for and why it did not work for the others.
    pub fn outcome(&self, succeeded: usize, failures: &[impl AsRef<str>]) -> String {
        let past = |count: usize| format!("{} {}.", capital(self.done), self.count(count));
        let Some(reason) = failures.first() else { return past(succeeded) };
        let reason = reason.as_ref().trim_end_matches('.');
        let failed = failures.len();
        let stays = if failed == 1 { "It stays selected" } else { "They stay selected" };
        let refused = format!("{} couldn’t be {}: {reason}. {stays}, so you can try again.", self.count(failed), self.done);
        if succeeded == 0 { refused } else { format!("{} {refused}", past(succeeded)) }
    }
}

fn capital(word: &str) -> String {
    let mut word = word.to_owned();
    if let Some(first) = word.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    word
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(keys: &[&str]) -> Vec<ColumnRule> {
        keys.iter().map(|key| ColumnRule { key: (*key).into(), hideable: true, visible: true }).collect()
    }

    fn shown(layout: &TableLayout) -> Vec<&str> {
        layout.visible().map(String::as_str).collect()
    }

    #[test]
    fn columns_move_by_steps_by_dropping_and_by_their_place_among_the_visible_ones() {
        let mut layout = TableLayout::new(rules(&["a", "b", "c", "d"]));
        assert!(layout.move_onto("d", "b"));
        assert_eq!(shown(&layout), ["a", "d", "b", "c"]);
        assert!(layout.move_onto("a", "c"));
        assert_eq!(shown(&layout), ["d", "b", "c", "a"]);
        assert!(!layout.step("d", false), "the first cannot go up");
        assert!(!layout.step("a", true), "the last cannot go down");
        assert!(layout.step("c", false));
        assert_eq!(shown(&layout), ["d", "c", "b", "a"]);
        layout.set_visible("c", false);
        assert!(layout.move_visible(2, 1));
        assert_eq!(shown(&layout), ["d", "a", "b"]);
        assert!(!layout.move_onto("a", "gone"));
        assert!(!layout.move_visible(0, 9));
    }

    #[test]
    fn the_last_visible_column_and_fixed_ones_cannot_be_hidden() {
        let mut all = rules(&["a", "b", "c"]);
        all[2].hideable = false;
        let mut layout = TableLayout::new(all);
        assert!(!layout.set_visible("c", false), "it is not hideable");
        assert!(layout.set_visible("a", false) && layout.set_visible("b", false));
        assert!(layout.can_toggle("a"), "a hidden column can come back");

        let mut layout = TableLayout::new(rules(&["a", "b"]));
        assert!(layout.set_visible("a", false));
        assert!(!layout.can_toggle("b"));
        assert!(!layout.set_visible("b", false));
        assert_eq!(shown(&layout), ["b"]);
    }

    #[test]
    fn a_table_never_starts_without_a_column() {
        let mut all = rules(&["a", "b"]);
        all.iter_mut().for_each(|rule| rule.visible = false);
        assert_eq!(shown(&TableLayout::new(all)), ["a"]);
        assert_eq!(shown(&TableLayout::load(rules(&["a", "b"]), r#"{"v":1,"t":["a","b"]}"#)), ["a"]);
    }

    #[test]
    fn a_layout_survives_being_stored() {
        let mut all = rules(&["a", "b", "c"]);
        all[1].visible = false;
        let mut layout = TableLayout::new(all.clone());
        assert_eq!(layout.save(), r#"{"v":1}"#, "the defaults take no room");
        layout.move_onto("c", "a");
        layout.set_visible("b", true);
        layout.set_visible("a", false);
        layout.set_width("c", 12.3456);
        layout.set_sort(Some(SortBy { key: "a".into(), descending: true }));
        let read = TableLayout::load(all, &layout.save());
        assert_eq!(shown(&read), ["c", "b"]);
        assert_eq!(read.width("c"), Some(12.35));
        assert_eq!(read.sort(), layout.sort());
        assert_eq!(read.save(), layout.save());
    }

    #[test]
    fn stored_columns_that_are_gone_are_dropped_and_new_ones_come_last() {
        let text = r#"{"v":1,"o":["gone","c","a","c"],"t":["gone","a"],"w":{"gone":9,"c":7,"a":9000},"s":["gone",true]}"#;
        let layout = TableLayout::load(rules(&["a", "b", "c", "new"]), text);
        assert_eq!(layout.order(), ["c", "a", "b", "new"]);
        assert!(!layout.is_visible("a"));
        assert_eq!((layout.width("c"), layout.width("a"), layout.width("gone")), (Some(7.), None, None));
        assert_eq!(layout.sort(), None);
    }

    #[test]
    fn anything_that_is_not_a_layout_gives_the_defaults() {
        let defaults = TableLayout::new(rules(&["a", "b"]));
        for text in ["", "null", "[1]", "{", r#"{"v":2,"o":["b","a"]}"#, r#"{"o":["b","a"]}"#, r#"{"v":1,"o":7,"t":{},"w":[],"s":"a"}"#] {
            assert_eq!(TableLayout::load(rules(&["a", "b"]), text), defaults, "{text}");
        }
    }

    #[test]
    fn reset_puts_everything_but_the_sort_back() {
        let mut layout = TableLayout::new(rules(&["a", "b"]));
        assert!(layout.is_default());
        layout.step("a", true);
        layout.set_visible("a", false);
        layout.set_width("b", 30.);
        layout.set_sort(Some(SortBy { key: "b".into(), descending: false }));
        assert!(!layout.is_default());
        layout.reset();
        assert!(layout.is_default());
        assert_eq!(shown(&layout), ["a", "b"]);
        assert_eq!(layout.width("b"), None);
        assert!(layout.sort().is_some());
    }

    #[test]
    fn changed_columns_keep_the_arrangement_of_the_others() {
        let mut layout = TableLayout::new(rules(&["a", "b"]));
        layout.step("a", true);
        layout.set_rules(rules(&["a", "x", "b"]));
        assert_eq!(shown(&layout), ["b", "a", "x"]);
    }

    #[test]
    fn a_wide_table_fits_what_a_preference_may_hold() {
        let keys: Vec<String> = (0..60).map(|index| format!("a_rather_long_column_name_{index}")).collect();
        let mut layout = TableLayout::new(rules(&keys.iter().map(String::as_str).collect::<Vec<_>>()));
        layout.step(&keys[0], true);
        for key in &keys {
            layout.set_width(key, 12.34);
        }
        for key in &keys[1..] {
            layout.set_visible(key, false);
        }
        assert!(layout.save().len() < 8 * 1024, "{}", layout.save().len());
    }

    #[test]
    fn layout_keys_are_short_and_stay_the_same() {
        assert_eq!(layout_key("workflows"), "ui.tbl.workflows");
        let long = format!("data.{}", "x".repeat(80));
        assert!(layout_key(&long).len() <= 64);
        assert_ne!(layout_key(&long), layout_key(&format!("{long}y")));
        assert_eq!(fingerprint("a"), 0xaf63_dc4c_8601_ec8c, "the published FNV-1a value");
    }

    #[test]
    fn a_heading_cycles_from_largest_to_smallest_to_none() {
        let first = SortBy::next(None, "a");
        assert_eq!(first, Some(SortBy { key: "a".into(), descending: true }));
        let second = SortBy::next(first.as_ref(), "a");
        assert_eq!(second, Some(SortBy { key: "a".into(), descending: false }));
        assert_eq!(SortBy::next(second.as_ref(), "a"), None);
        assert!(SortBy::next(second.as_ref(), "b").unwrap().descending, "another heading starts over");
    }

    fn sorted(values: &[Value], descending: bool) -> Vec<Value> {
        let mut values = values.to_vec();
        values.sort_by(|a, b| SortValue::of(a).order(&SortValue::of(b), descending));
        values
    }

    #[test]
    fn numbers_and_dates_sort_by_value_and_empty_values_come_last_both_ways() {
        let numbers = [json!("10"), json!(null), json!(9), json!(""), json!(100.5)];
        assert_eq!(sorted(&numbers, false)[..3], [json!(9), json!("10"), json!(100.5)]);
        assert_eq!(sorted(&numbers, true)[..3], [json!(100.5), json!("10"), json!(9)]);
        let dates = [json!("2026-12-30T01:00:00+02:00"), json!("2026-12-29T23:30:00Z"), json!("2026-12-29 22:59:59"), json!(null)];
        assert_eq!(sorted(&dates, false), [dates[2].clone(), dates[0].clone(), dates[1].clone(), json!(null)]);
        let words = [json!("beta"), json!("Alpha"), json!("  ")];
        assert_eq!(sorted(&words, false), [json!("Alpha"), json!("beta"), json!("  ")]);
    }

    #[test]
    fn dates_are_read_to_the_second() {
        for (text, expected) in [
            ("1970-01-01", Some(0.)),
            ("2000-03-01", Some(951_868_800.)),
            ("2024-02-29T12:00:00Z", Some(1_709_208_000.)),
            ("2024-02-29 12:00:00.5", Some(1_709_208_000.5)),
            ("2024-02-29T12:00+0130", Some(1_709_202_600.)),
            ("2024-13-01", None),
            ("2024-02-29x", None),
            ("2024-02-29T12:00:00 soon", None),
            ("20240229", None),
            ("é024-02-29", None),
        ] {
            assert_eq!(seconds(text), expected, "{text}");
        }
    }

    #[test]
    fn rows_are_selected_one_by_one_as_a_range_and_all_at_once() {
        let rows = [1, 2, 3, 4, 5];
        let mut selection = RowSelection::default();
        assert_eq!(selection.checked(&rows), Checked::None);
        selection.set(2, true);
        selection.extend_to(&4, &rows);
        assert_eq!((selection.len(), selection.checked(&rows)), (3, Checked::Some));
        selection.extend_to(&1, &rows);
        assert_eq!(selection.len(), 4, "the range starts where it did, and earlier rows stay");
        selection.set(3, false);
        assert!(!selection.contains(&3) && selection.contains(&4));
        selection.toggle_all(&rows);
        assert_eq!(selection.checked(&rows), Checked::All);
        selection.toggle_all(&rows);
        assert!(selection.is_empty());
        assert_eq!(selection.checked(&[]), Checked::None);
    }

    #[test]
    fn a_range_follows_the_order_on_screen() {
        let mut selection = RowSelection::default();
        selection.set(1, true);
        selection.extend_to(&5, &[3, 1, 5, 2]);
        assert!(selection.contains(&5) && !selection.contains(&3) && !selection.contains(&2));
        // The row the range would start from is filtered out.
        let mut selection = RowSelection::default();
        selection.set(1, true);
        selection.extend_to(&5, &[4, 5]);
        assert_eq!(selection.len(), 2);
        assert!(!selection.contains(&4));
    }

    #[test]
    fn a_selection_outlives_a_filter_but_not_its_rows() {
        let mut selection = RowSelection::default();
        selection.add_all(&[1, 2, 3]);
        assert_eq!(selection.out_of_sight(&[2, 9]), 2);
        selection.toggle_all(&[2]);
        assert_eq!(selection.len(), 2, "clearing the shown rows leaves the hidden ones");
        assert!(selection.prune(|key| *key != 3));
        assert!(selection.contains(&1) && !selection.contains(&3));
        assert!(!selection.prune(|_| true));
        selection.replace([7]);
        assert_eq!(selection.len(), 1);
    }

    #[test]
    fn questions_and_outcomes_name_what_they_are_about() {
        let words = Wording::delete("workflow", "workflows");
        assert_eq!(words.question(&["Sync"]), "Delete “Sync”?");
        assert_eq!(words.question(&["a", "b", "c"]), "Delete 3 workflows?");
        assert_eq!(words.list(&["a"]), None);
        assert_eq!(words.list(&["a", "b"]).unwrap(), "“a”, “b”");
        assert_eq!(words.list(&["a"; 7]).unwrap(), "“a”, “a”, “a”, “a”, “a” and 2 more");
        let none: [&str; 0] = [];
        assert_eq!(words.outcome(1, &none), "Deleted 1 workflow.");
        assert_eq!(
            words.outcome(2, &["It is running."]),
            "Deleted 2 workflows. 1 workflow couldn’t be deleted: It is running. It stays selected, so you can try again."
        );
        assert_eq!(
            words.outcome(0, &["offline", "offline"]),
            "2 workflows couldn’t be deleted: offline. They stay selected, so you can try again."
        );
    }
}
