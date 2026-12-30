//! Checking what someone entered in a form.

use crate::binding::{display, number_of};
use crate::{ControlProps, NodeKind};
use serde_json::Value;

/// What is wrong with a value, in words for the person who entered it. `None` when it is fine.
pub fn problem(kind: &NodeKind, value: &Value) -> Option<String> {
    let props = kind.control()?;
    let missing = match value {
        Value::Null => true,
        Value::String(text) => text.trim().is_empty(),
        Value::Array(items) => items.is_empty(),
        // A box that must be ticked, such as for accepting terms.
        Value::Bool(ticked) => matches!(kind, NodeKind::Checkbox(_)) && !ticked,
        _ => false,
    };
    if missing {
        return props.required.then(|| "This is required.".to_owned());
    }
    match kind {
        NodeKind::NumberInput(_) | NodeKind::Slider(_) => number_problem(props, value),
        NodeKind::Input(_) | NodeKind::Textarea(_) => length_problem(props, value),
        _ => None,
    }
}

fn number_problem(props: &ControlProps, value: &Value) -> Option<String> {
    let Some(number) = number_of(value) else { return Some("Enter a number.".to_owned()) };
    if let Some(min) = props.min.filter(|min| number < *min) {
        return Some(format!("Enter {min} or more."));
    }
    props.max.filter(|max| number > *max).map(|max| format!("Enter {max} or less."))
}

fn length_problem(props: &ControlProps, value: &Value) -> Option<String> {
    let length = display(value).chars().count();
    if let Some(min) = props.min_length.filter(|min| length < *min as usize) {
        return Some(format!("Enter at least {min} characters."));
    }
    props.max_length.filter(|max| length > *max as usize).map(|max| format!("Enter at most {max} characters."))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn check(component: &str, props: Value, value: Value) -> Option<String> {
        problem(&NodeKind::from_parts(component, props).unwrap(), &value)
    }

    #[test]
    fn required_values_must_be_there() {
        let required = json!({ "name": "a", "required": true });
        for (component, value) in
            [("Input", json!("  ")), ("Select", Value::Null), ("Checkbox", json!(false)), ("DatePicker", Value::Null)]
        {
            assert_eq!(check(component, required.clone(), value).as_deref(), Some("This is required."), "{component}");
        }
        assert_eq!(check("Switch", required.clone(), json!(false)), None, "off is an answer");
        assert_eq!(check("Input", json!({ "name": "a", "minLength": 3 }), json!("")), None, "optional and empty is fine");
    }

    #[test]
    fn values_stay_within_their_limits() {
        let limits = json!({ "name": "a", "min": 1, "max": 5 });
        assert_eq!(check("NumberInput", limits.clone(), json!(0)).as_deref(), Some("Enter 1 or more."));
        assert_eq!(check("NumberInput", limits.clone(), json!(9)).as_deref(), Some("Enter 5 or less."));
        assert_eq!(check("NumberInput", limits.clone(), json!("x")).as_deref(), Some("Enter a number."));
        assert_eq!(check("NumberInput", limits, json!(5)), None);
        let lengths = json!({ "name": "a", "minLength": 2, "maxLength": 3 });
        assert!(check("Input", lengths.clone(), json!("é")).is_some());
        assert!(check("Input", lengths.clone(), json!("éèê")).is_none());
        assert!(check("Input", lengths, json!("four")).is_some());
    }
}
