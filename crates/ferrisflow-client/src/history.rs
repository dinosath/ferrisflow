//! A workflow's history in plain words.

use crate::WorkflowRevision;

/// What led to a revision, such as "Edited" or "Restored revision 2".
pub fn change_label(revision: &WorkflowRevision) -> String {
    match (revision.change.as_str(), revision.restored_from) {
        ("restored", Some(from)) => format!("Restored revision {from}"),
        ("existing", _) => "Saved before history was kept".to_owned(),
        ("created", _) => "Created".to_owned(),
        ("updated", _) => "Edited".to_owned(),
        ("restored", None) => "Restored".to_owned(),
        ("deleted", _) => "Deleted".to_owned(),
        ("recovered", _) => "Recovered".to_owned(),
        (other, _) => other.to_owned(),
    }
}

/// Which parts a revision changed, such as "Changed name and definition. Switched on." `None` when
/// it changed nothing, or when there is no earlier revision to compare it with.
pub fn changed_summary(revision: &WorkflowRevision) -> Option<String> {
    let parts: Vec<&str> =
        revision.changed.iter().map(String::as_str).filter(|field| *field != "active").collect();
    let mut sentences = Vec::new();
    match parts.split_last() {
        None => {}
        Some((only, [])) => sentences.push(format!("Changed {only}.")),
        Some((last, rest)) => sentences.push(format!("Changed {} and {last}.", rest.join(", "))),
    }
    if parts.len() < revision.changed.len() {
        sentences.push(if revision.active { "Switched on." } else { "Switched off." }.to_owned());
    }
    (!sentences.is_empty()).then(|| sentences.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn revision(change: &str, restored_from: Option<i32>, changed: &[&str]) -> WorkflowRevision {
        WorkflowRevision {
            workflow_id: 1,
            revision: 3,
            change: change.into(),
            restored_from,
            recorded_at: "2026-12-28T05:00:00".into(),
            name: "Daily report".into(),
            description: None,
            active: false,
            version: 1,
            changed: changed.iter().map(|field| (*field).to_owned()).collect(),
            definition_json: None,
        }
    }

    #[test]
    fn a_change_reads_as_words() {
        assert_eq!(change_label(&revision("updated", None, &[])), "Edited");
        assert_eq!(change_label(&revision("restored", Some(2), &[])), "Restored revision 2");
        assert_eq!(change_label(&revision("something new", None, &[])), "something new");
    }

    #[test]
    fn the_changed_parts_read_as_a_sentence() {
        assert_eq!(changed_summary(&revision("created", None, &[])), None);
        assert_eq!(changed_summary(&revision("updated", None, &["name"])).as_deref(), Some("Changed name."));
        assert_eq!(
            changed_summary(&revision("updated", None, &["name", "active", "definition"])).as_deref(),
            Some("Changed name and definition. Switched off.")
        );
        assert_eq!(changed_summary(&revision("updated", None, &["active"])).as_deref(), Some("Switched off."));
    }
}
