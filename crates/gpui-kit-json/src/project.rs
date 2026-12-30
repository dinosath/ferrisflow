//! What tables and charts draw, computed from rows once per change of the data. Drawing then only
//! copies finished text and numbers.

use crate::binding::{display, format_number, number_of, split_path, walk};
use crate::{Binding, ChartProps, ColumnFormat, LoadState, LoadedSource, Scopes, TableColumn, Text};
use serde_json::Value;
use std::borrow::Borrow;
use std::cmp::Ordering;

/// The rows in a value: a list, or an object that holds one as `rows` or `items`.
pub fn rows_of(value: &Value) -> Option<&Vec<Value>> {
    match value {
        Value::Array(items) => Some(items),
        Value::Object(map) => map.get("rows").or_else(|| map.get("items")).and_then(Value::as_array),
        _ => None,
    }
}

/// The rows an expression stands for.
pub fn bound_rows(binding: &Binding, scopes: &Scopes) -> Option<Vec<Value>> {
    binding.resolve(scopes).and_then(|value| rows_of(&value).cloned())
}

/// A table's cells as text, with what sorting and searching need.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TableRows {
    cells: Vec<Vec<Text>>,
    numbers: Vec<Vec<Option<f64>>>,
    searchable: Vec<String>,
}

fn cell(value: Option<&Value>, format: ColumnFormat) -> Text {
    let Some(value) = value else { return Text::default() };
    match format {
        ColumnFormat::Number => number_of(value).map_or_else(|| display(value), format_number).into(),
        ColumnFormat::Boolean => match value {
            Value::Bool(true) => "Yes".into(),
            Value::Bool(false) => "No".into(),
            other => display(other).into(),
        },
        ColumnFormat::Text | ColumnFormat::Tag => display(value).into(),
    }
}

impl TableRows {
    pub fn new<R: Borrow<Value>>(columns: &[TableColumn], rows: impl IntoIterator<Item = R>) -> Self {
        let paths: Vec<_> = columns.iter().map(|column| split_path(&column.field)).collect();
        let mut table = Self::default();
        for row in rows {
            let row = row.borrow();
            let values: Vec<Option<&Value>> = paths.iter().map(|path| walk(row, path)).collect();
            let cells: Vec<Text> =
                values.iter().zip(columns).map(|(value, column)| cell(*value, column.format)).collect();
            table.searchable.push(cells.iter().map(|cell| cell.to_lowercase()).collect::<Vec<_>>().join("\n"));
            table.numbers.push(values.iter().map(|value| value.and_then(number_of)).collect());
            table.cells.push(cells);
        }
        table
    }

    pub fn len(&self) -> usize {
        self.cells.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    pub fn cell(&self, row: usize, column: usize) -> Text {
        self.cells.get(row).and_then(|cells| cells.get(column)).cloned().unwrap_or_default()
    }

    /// The rows to show, in order: the ones that match the search, sorted by a column.
    pub fn visible(&self, query: &str, sort: Option<(usize, bool)>) -> Vec<usize> {
        let query = query.trim().to_lowercase();
        let mut rows: Vec<usize> =
            (0..self.len()).filter(|row| query.is_empty() || self.searchable[*row].contains(&query)).collect();
        if let Some((column, descending)) = sort {
            rows.sort_by(|a, b| {
                let order = self.compare(*a, *b, column);
                if descending { order.reverse() } else { order }
            });
        }
        rows
    }

    /// Numbers compare as numbers, everything else as text.
    fn compare(&self, a: usize, b: usize, column: usize) -> Ordering {
        let number = |row: usize| self.numbers[row].get(column).copied().flatten();
        match (number(a), number(b)) {
            (Some(a), Some(b)) => a.total_cmp(&b),
            _ => self.cell(a, column).to_lowercase().cmp(&self.cell(b, column).to_lowercase()),
        }
    }
}

/// One category of a chart, with a value for each series.
#[derive(Clone, Debug, PartialEq)]
pub struct ChartPoint {
    pub label: Text,
    pub values: Vec<f64>,
}

/// The points a chart draws. Rows without a number in any series are left out.
pub fn chart_points<R: AsRef<Value>>(chart: &ChartProps, rows: &[R]) -> Vec<ChartPoint> {
    let x = split_path(&chart.x);
    let series: Vec<_> = chart.series.iter().map(|series| split_path(&series.field)).collect();
    rows.iter()
        .filter_map(|row| {
            let row = row.as_ref();
            let values: Vec<Option<f64>> = series.iter().map(|path| walk(row, path).and_then(number_of)).collect();
            values.iter().any(Option::is_some).then(|| ChartPoint {
                label: walk(row, &x).map(display).unwrap_or_default().into(),
                values: values.into_iter().map(Option::unwrap_or_default).collect(),
            })
        })
        .collect()
}

/// What a view of some rows shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum RowsState {
    /// Nothing is chosen to show yet.
    #[default]
    Unbound,
    Loading,
    Failed(Text),
    Empty,
    Ready,
}

impl RowsState {
    /// The state for a view whose data comes from `source` and has `count` rows. Rows that are already
    /// here stay visible while they load again.
    pub fn of(source: Option<&LoadedSource>, count: Option<usize>) -> Self {
        match (source.map(|source| &source.state), count) {
            (_, Some(count)) if count > 0 => Self::Ready,
            (Some(LoadState::Failed(message)), _) => Self::Failed(message.clone()),
            (Some(LoadState::Loading | LoadState::Idle), _) => Self::Loading,
            (Some(LoadState::Ready), None) => Self::Failed("The data is not a list of rows.".into()),
            _ => Self::Empty,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::Arc;

    fn columns() -> Vec<TableColumn> {
        serde_json::from_value(json!([
            { "field": "name" }, { "field": "stats.views", "format": "number" }, { "field": "live", "format": "boolean" },
        ]))
        .unwrap()
    }

    fn rows() -> Vec<Value> {
        vec![
            json!({ "name": "beta", "stats": { "views": 1200 }, "live": true }),
            json!({ "name": "Alpha", "stats": { "views": 90 }, "live": false }),
            json!({ "name": "gamma" }),
        ]
    }

    #[test]
    fn cells_are_formatted_and_missing_values_are_blank() {
        let table = TableRows::new(&columns(), rows());
        assert_eq!([0, 1, 2].map(|column| table.cell(0, column).to_string()), ["beta", "1,200", "Yes"]);
        assert_eq!([0, 1, 2].map(|column| table.cell(2, column).to_string()), ["gamma", "", ""]);
        assert_eq!(table.cell(9, 9), Text::default());
    }

    #[test]
    fn rows_are_searched_and_sorted_by_value() {
        let table = TableRows::new(&columns(), rows());
        assert_eq!(table.visible("", Some((0, false))), [1, 0, 2], "case does not matter");
        assert_eq!(table.visible("", Some((1, true)))[0], 0, "1200 is more than 90, though it sorts first as text");
        assert_eq!(table.visible(" ALPHA ", None), [1]);
        assert!(table.visible("nothing", None).is_empty());
    }

    #[test]
    fn charts_take_their_numbers_from_the_rows() {
        let chart: ChartProps =
            serde_json::from_value(json!({ "x": "month", "series": [{ "field": "sales" }, { "field": "cost" }] })).unwrap();
        let points = chart_points(&chart, &[
            Arc::new(json!({ "month": "Jan", "sales": 5, "cost": "2.5" })),
            Arc::new(json!({ "month": "Feb", "sales": 7 })),
            Arc::new(json!({ "month": "Mar" })),
        ]);
        assert_eq!(points.len(), 2);
        assert_eq!(points[0].values, [5., 2.5]);
        assert_eq!((&*points[1].label, &points[1].values[..]), ("Feb", &[7., 0.][..]));
    }

    #[test]
    fn rows_are_found_in_common_shapes() {
        assert_eq!(rows_of(&json!([1])).unwrap().len(), 1);
        assert_eq!(rows_of(&json!({ "items": [1, 2] })).unwrap().len(), 2);
        assert!(rows_of(&json!({ "total": 2 })).is_none());
    }

    #[test]
    fn a_view_says_what_its_data_is_doing() {
        let mut source = LoadedSource::default();
        assert_eq!(RowsState::of(Some(&source), None), RowsState::Loading);
        let request = source.begin();
        source.finish(request, Err("offline".into()));
        assert_eq!(RowsState::of(Some(&source), None), RowsState::Failed("offline".into()));
        assert_eq!(RowsState::of(Some(&source), Some(2)), RowsState::Ready, "earlier rows stay");
        let request = source.begin();
        source.finish(request, Ok(json!([])));
        assert_eq!(RowsState::of(Some(&source), Some(0)), RowsState::Empty);
        assert!(matches!(RowsState::of(Some(&source), None), RowsState::Failed(_)));
    }
}
