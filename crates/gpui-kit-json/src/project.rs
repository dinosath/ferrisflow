//! What tables and charts draw, computed from rows once per change of the data. Drawing then only
//! copies finished text and numbers.

use crate::binding::{display, format_number, number_of, split_path, walk};
use crate::table::{SortValue, fingerprint};
use crate::{Binding, ChartProps, ColumnFormat, LoadState, LoadedSource, Scopes, Text};
use serde_json::Value;
use std::collections::HashMap;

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

/// What a cell of a table says, given the field it shows.
pub fn cell(value: Option<&Value>, format: ColumnFormat) -> Text {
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

/// What a cell sorts by: the value, not the text it shows.
pub fn sort_value(value: Option<&Value>, format: ColumnFormat) -> SortValue {
    let Some(value) = value else { return SortValue::Empty };
    match (format, number_of(value)) {
        (ColumnFormat::Number, Some(number)) => SortValue::number(number),
        _ => SortValue::of(value),
    }
}

/// A key for every row of a table: the field `named`, or `id`, or else what the row holds. Rows with the
/// same key are told apart by their order.
pub fn row_keys<R: AsRef<Value>>(rows: &[R], named: &str) -> Vec<String> {
    let path = split_path(if named.is_empty() { "id" } else { named });
    let mut seen: HashMap<String, usize> = HashMap::new();
    rows.iter()
        .map(|row| {
            let row = row.as_ref();
            let field = walk(row, &path).filter(|value| !value.is_null()).map(display).filter(|key| !key.is_empty());
            let key = field.unwrap_or_else(|| format!("~{:x}", fingerprint(&row.to_string())));
            let count = seen.entry(key.clone()).or_default();
            *count += 1;
            if *count == 1 { key } else { format!("{key}~{count}") }
        })
        .collect()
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

    #[test]
    fn cells_are_formatted_and_missing_values_are_blank() {
        let text = |value: Option<Value>, format| cell(value.as_ref(), format).to_string();
        assert_eq!(text(Some(json!(1200)), ColumnFormat::Number), "1,200");
        assert_eq!(text(Some(json!(true)), ColumnFormat::Boolean), "Yes");
        assert_eq!(text(Some(json!("beta")), ColumnFormat::Tag), "beta");
        assert_eq!(text(None, ColumnFormat::Number), "");
        assert_eq!(sort_value(Some(&json!("90")), ColumnFormat::Number), SortValue::Number(90.));
        assert_eq!(sort_value(None, ColumnFormat::Text), SortValue::Empty);
    }

    #[test]
    fn rows_keep_their_key_when_they_move() {
        let rows = |rows: Value| -> Vec<Arc<Value>> { rows.as_array().unwrap().iter().cloned().map(Arc::new).collect() };
        assert_eq!(row_keys(&rows(json!([{ "id": 7 }, { "id": "b" }, { "id": 7 }])), ""), ["7", "b", "7~2"]);
        assert_eq!(row_keys(&rows(json!([{ "meta": { "sku": "x" }, "id": 1 }])), "meta.sku"), ["x"]);
        let plain = row_keys(&rows(json!([{ "a": 1 }, { "a": 2 }])), "");
        assert_eq!(row_keys(&rows(json!([{ "a": 2 }, { "a": 1 }])), ""), [plain[1].clone(), plain[0].clone()]);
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
