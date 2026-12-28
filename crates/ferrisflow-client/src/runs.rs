//! Pure rules for runs and names, shared by every list and by Home: how a workflow is named,
//! how a run's steps lay out on one time scale, which status bead a run gets, how a failure is
//! worded, and what Home says about today.

use crate::types::{Execution, ExecutionStep};
use serde_json::Value;
// The standard clock panics in the browser.
use web_time::{SystemTime, UNIX_EPOCH};

/// A workflow's name for people: the OWS `document.title`, else its `document.name` humanized,
/// else the stored name humanized.
pub fn display_name(definition_json: &str, stored_name: &str) -> String {
    let document = document_of(definition_json);
    let title = document.as_ref().and_then(|doc| text(doc, "title"));
    match title {
        Some(title) => title,
        None => {
            let name = document.as_ref().and_then(|doc| text(doc, "name")).unwrap_or_else(|| stored_name.to_owned());
            humanize(&name)
        }
    }
}

/// The plugin that brought a workflow, from `document.metadata.ferrisflow.plugin`.
pub fn plugin_of(definition_json: &str) -> Option<String> {
    let document = document_of(definition_json)?;
    document.get("metadata")?.get("ferrisflow")?.get("plugin")?.as_str().map(str::to_owned).filter(|id| !id.is_empty())
}

fn document_of(definition_json: &str) -> Option<Value> {
    serde_json::from_str::<Value>(definition_json).ok()?.get("document").cloned()
}

fn text(document: &Value, key: &str) -> Option<String> {
    document.get(key)?.as_str().map(str::trim).filter(|text| !text.is_empty()).map(str::to_owned)
}

/// Turns a machine name into a sentence-case label: `check-brightnovels` becomes
/// `Check brightnovels`. Dashes and underscores become spaces and runs of spaces collapse.
pub fn humanize(machine: &str) -> String {
    let words: Vec<&str> = machine.split(|c: char| c == '-' || c == '_' || c.is_whitespace()).filter(|word| !word.is_empty()).collect();
    let joined = words.join(" ");
    let mut chars = joined.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// One step on the run's time scale. Positions are fractions of the whole run, from 0 to 1.
#[derive(Clone, Debug, PartialEq)]
pub struct TimelineBar {
    pub name: String,
    pub status: String,
    pub start: f32,
    pub width: f32,
    pub duration_ms: Option<i64>,
}

/// Lays the steps end to end on one scale, so the longest step is the longest bar. A run without
/// durations gives every step the same width.
pub fn timeline(steps: &[ExecutionStep]) -> Vec<TimelineBar> {
    if steps.is_empty() {
        return Vec::new();
    }
    let total: i64 = steps.iter().map(|step| step.duration_ms.unwrap_or(0).max(0)).sum();
    let count = steps.len() as f32;
    let mut cursor = 0.0_f32;
    steps
        .iter()
        .enumerate()
        .map(|(index, step)| {
            let (start, width) = if total > 0 {
                let own = step.duration_ms.unwrap_or(0).max(0) as f32 / total as f32;
                let start = cursor;
                cursor += own;
                (start, own)
            } else {
                (index as f32 / count, 1.0 / count)
            };
            TimelineBar {
                name: step.name.clone(),
                status: step.status.clone(),
                start,
                width,
                duration_ms: step.duration_ms,
            }
        })
        .collect()
}

/// The shape a status bead takes. Each one also gets a text tag, so colour is never the only cue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bead {
    /// Finished without error: a filled bead.
    Done,
    /// Finished with an error: a filled bead with a cross.
    Failed,
    /// In progress: a ring.
    Running,
    /// Waiting to start: a dashed ring.
    Queued,
    /// Passed over: a dashed ring.
    Skipped,
    /// Switched off: a struck bead.
    Disabled,
}

pub fn bead(status: &str) -> Bead {
    match status {
        "succeeded" | "done" | "success" => Bead::Done,
        "failed" | "error" => Bead::Failed,
        "running" => Bead::Running,
        "skipped" => Bead::Skipped,
        "disabled" => Bead::Disabled,
        _ => Bead::Queued,
    }
}

/// The one verb a run state is called everywhere: Running, Done, Failed, Skipped or Queued.
pub fn state_word(status: &str) -> &'static str {
    match bead(status) {
        Bead::Done => "Done",
        Bead::Failed => "Failed",
        Bead::Running => "Running",
        Bead::Skipped => "Skipped",
        Bead::Queued | Bead::Disabled => "Queued",
    }
}

/// A failure in the three parts the plan asks for: what happened, where, and what to do.
#[derive(Clone, Debug, PartialEq)]
pub struct Failure {
    pub what: String,
    /// Which step stopped the run, when the steps say so.
    pub place: Option<String>,
    pub next: String,
}

/// The failure of a failed run, or `None` for any other run.
pub fn failure(execution: &Execution) -> Option<Failure> {
    if bead(&execution.status) != Bead::Failed {
        return None;
    }
    let what = execution
        .error
        .as_deref()
        .map(str::trim)
        .filter(|error| !error.is_empty())
        .unwrap_or("The run did not finish")
        .to_owned();
    let place = execution
        .logs
        .iter()
        .enumerate()
        .find(|(_, step)| bead(&step.status) == Bead::Failed)
        .map(|(index, step)| format!("Stopped at step {} · {}", index + 1, step.name));
    Some(Failure { what, place, next: "Run again, or open the workflow to check the step that stopped.".to_owned() })
}

/// Counts for Home, for one calendar day in UTC.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Today {
    pub failed: usize,
    pub succeeded: usize,
    pub running: usize,
}

pub fn today(executions: &[Execution], day: &str) -> Today {
    let mut counts = Today::default();
    for execution in executions.iter().filter(|execution| execution.started_at.get(..10) == Some(day)) {
        match bead(&execution.status) {
            Bead::Failed => counts.failed += 1,
            Bead::Done => counts.succeeded += 1,
            Bead::Running => counts.running += 1,
            _ => {}
        }
    }
    counts
}

/// Home's greeting line, which says what needs attention first.
pub fn status_sentence(counts: Today) -> String {
    match (counts.failed, counts.running, counts.succeeded) {
        (0, 0, 0) => "Nothing has run today.".to_owned(),
        (0, 0, done) => format!("All {done} runs today finished."),
        (0, running, _) => format!("{running} runs are going right now."),
        (failed, _, _) => {
            let noun = if failed == 1 { "run failed" } else { "runs failed" };
            format!("{failed} {noun} today. Open it to see why.")
        }
    }
}

/// Today's runs with failures first, then the newest first.
pub fn home_order<'a>(executions: &'a [Execution], day: &str) -> Vec<&'a Execution> {
    let mut todays: Vec<&Execution> =
        executions.iter().filter(|execution| execution.started_at.get(..10) == Some(day)).collect();
    todays.sort_by(|a, b| {
        let a_failed = bead(&a.status) == Bead::Failed;
        let b_failed = bead(&b.status) == Bead::Failed;
        b_failed.cmp(&a_failed).then_with(|| b.started_at.cmp(&a.started_at))
    });
    todays
}

/// How a workflow starts, in a few words for a list: "Hourly", "Every 5 minutes", "Cron: 0 0 * * *",
/// "After each run", or "Run by hand" when it has no schedule.
pub fn trigger_summary(definition_json: &str) -> String {
    let Some(schedule) = serde_json::from_str::<Value>(definition_json).ok().and_then(|document| document.get("schedule").cloned())
    else {
        return "Run by hand".to_owned();
    };
    if let Some(cron) = schedule.get("cron").and_then(Value::as_str) {
        return format!("Cron: {cron}");
    }
    if schedule.get("after").is_some() {
        return "After each run".to_owned();
    }
    let Some(every) = schedule.get("every") else {
        return "Run by hand".to_owned();
    };
    let amount = |key: &str| every.get(key).and_then(Value::as_i64).unwrap_or(0);
    match (amount("days"), amount("hours"), amount("minutes"), amount("seconds")) {
        (1, 0, 0, 0) => "Daily".to_owned(),
        (0, 1, 0, 0) => "Hourly".to_owned(),
        (0, 0, 1, 0) => "Every minute".to_owned(),
        (0, 0, minutes, 0) if minutes > 1 => format!("Every {minutes} minutes"),
        (0, hours, 0, 0) if hours > 1 => format!("Every {hours} hours"),
        (0, 0, 0, seconds) if seconds > 0 => format!("Every {seconds} seconds"),
        (days, _, _, _) if days > 1 => format!("Every {days} days"),
        _ => "On a schedule".to_owned(),
    }
}

/// One step of a workflow as its definition names it: the step's name and its task kind (the
/// `call` target, or the step's first key such as `set` or `do`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepSummary {
    pub name: String,
    pub kind: String,
}

/// The steps in a definition's `do` list, in order. A definition without a list has none.
pub fn steps_of(definition_json: &str) -> Vec<StepSummary> {
    let Some(steps) = serde_json::from_str::<Value>(definition_json)
        .ok()
        .and_then(|document| document.get("do").and_then(Value::as_array).cloned())
    else {
        return Vec::new();
    };
    steps
        .iter()
        .filter_map(|step| {
            let (name, body) = step.as_object()?.iter().next()?;
            let kind = body
                .get("call")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .or_else(|| body.as_object().and_then(|fields| fields.keys().next().cloned()))
                .unwrap_or_else(|| "step".to_owned());
            Some(StepSummary { name: name.clone(), kind })
        })
        .collect()
}

/// Where `j` and `k` land in a list of `count` rows: `delta` rows from `current`, stopping at the
/// ends. With nothing selected, moving down picks the first row and moving up the last.
/// `None` for an empty list.
pub fn step_selection(count: usize, current: Option<usize>, delta: isize) -> Option<usize> {
    let last = count.checked_sub(1)?;
    Some(match current {
        Some(index) => (index as isize + delta).clamp(0, last as isize) as usize,
        None if delta > 0 => 0,
        None => last,
    })
}

/// The tables a workflow writes to, by their friendly names: every database step in the
/// definition whose operation changes data (anything but a read). Each table is listed once,
/// in the order its step appears.
pub fn lands_in(definition_json: &str) -> Vec<String> {
    fn walk(value: &Value, found: &mut Vec<String>) {
        match value {
            Value::Object(fields) => {
                let table = fields.get("table").and_then(Value::as_str);
                let operation = fields.get("operation").and_then(Value::as_str);
                if let (Some(table), Some(operation)) = (table, operation)
                    && matches!(operation, "create" | "insert" | "update" | "upsert" | "delete" | "deleteTable" | "createTable")
                {
                    let name = crate::tables::friendly_table_name(table);
                    if !found.contains(&name) {
                        found.push(name);
                    }
                }
                fields.values().for_each(|inner| walk(inner, found));
            }
            Value::Array(items) => items.iter().for_each(|inner| walk(inner, found)),
            _ => {}
        }
    }
    let mut found = Vec::new();
    if let Ok(document) = serde_json::from_str::<Value>(definition_json) {
        walk(&document, &mut found);
    }
    found
}

/// The UTC calendar day as `YYYY-MM-DD`, the same clock the core stamps runs with.
pub fn today_utc() -> String {
    let seconds = SystemTime::now().duration_since(UNIX_EPOCH).map(|duration| duration.as_secs()).unwrap_or(0);
    civil_date(seconds as i64 / 86_400)
}

/// Converts days since 1970-01-01 to `YYYY-MM-DD` (Howard Hinnant's civil-from-days).
pub fn civil_date(days: i64) -> String {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 { month_index + 3 } else { month_index - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

#[cfg(test)]
mod tests {
    #[test]
    fn j_and_k_stop_at_the_ends_and_start_from_the_edge_when_nothing_is_selected() {
        assert_eq!(super::step_selection(0, None, 1), None);
        assert_eq!(super::step_selection(3, None, 1), Some(0));
        assert_eq!(super::step_selection(3, None, -1), Some(2));
        assert_eq!(super::step_selection(3, Some(1), 1), Some(2));
        assert_eq!(super::step_selection(3, Some(2), 1), Some(2));
        assert_eq!(super::step_selection(3, Some(0), -1), Some(0));
    }

    #[test]
    fn a_workflow_lands_in_the_tables_it_changes_once_each() {
        let definition = serde_json::json!({
            "do": [
                { "load": { "call": "core.database", "with": { "table": "local_novels_novel", "operation": "list" } } },
                { "save": { "call": "core.database", "with": { "table": "local_novels_novel", "operation": "upsert" } } },
                { "again": { "call": "core.database", "with": { "table": "local_novels_novel", "operation": "update" } } },
                { "log": { "call": "core.database", "with": { "table": "content_entries", "operation": "create" } } }
            ]
        })
        .to_string();
        assert_eq!(super::lands_in(&definition), vec!["Novels novel", "Content entries"]);
    }

    #[test]
    fn reading_or_having_no_database_step_lands_nowhere() {
        let read = r#"{"do":[{"a":{"call":"core.database","with":{"table":"x","operation":"list"}}}]}"#;
        assert!(super::lands_in(read).is_empty());
        assert!(super::lands_in(r#"{"do":[]}"#).is_empty());
        assert!(super::lands_in("not json").is_empty());
    }

    use super::*;

    fn step(name: &str, status: &str, duration_ms: Option<i64>) -> ExecutionStep {
        ExecutionStep { name: name.into(), status: status.into(), duration_ms, input_json: None, output_json: None }
    }

    fn run(status: &str, started_at: &str, logs: Vec<ExecutionStep>, error: Option<&str>) -> Execution {
        Execution {
            id: 1,
            execution_id: "1".into(),
            workflow_id: Some(1),
            workflow_name: "check-brightnovels".into(),
            status: status.into(),
            started_at: started_at.into(),
            finished_at: None,
            duration_ms: None,
            input_json: "{}".into(),
            output_json: None,
            error: error.map(str::to_owned),
            logs,
            acknowledged_at: None,
        }
    }

    #[test]
    fn humanize_turns_machine_names_into_sentences() {
        assert_eq!(humanize("check-brightnovels"), "Check brightnovels");
        assert_eq!(humanize("daily_report  copy"), "Daily report copy");
        assert_eq!(humanize("  "), "");
    }

    #[test]
    fn display_name_prefers_the_title_then_the_humanized_document_name() {
        let titled = r#"{"document":{"name":"check-brightnovels","title":"Check Bright Novels for new chapters"}}"#;
        assert_eq!(display_name(titled, "check-brightnovels"), "Check Bright Novels for new chapters");

        let named = r#"{"document":{"name":"check-brightnovels"}}"#;
        assert_eq!(display_name(named, "stored"), "Check brightnovels");

        let blank_title = r#"{"document":{"name":"nightly-sync","title":"  "}}"#;
        assert_eq!(display_name(blank_title, "stored"), "Nightly sync");
    }

    #[test]
    fn display_name_falls_back_to_the_stored_name_when_the_definition_is_not_json() {
        assert_eq!(display_name("not json", "nightly-sync"), "Nightly sync");
        assert_eq!(display_name("{}", "daily_report"), "Daily report");
    }

    #[test]
    fn plugin_is_read_from_the_document_metadata() {
        let owned = r#"{"document":{"name":"x","metadata":{"ferrisflow":{"plugin":"example.novels"}}}}"#;
        assert_eq!(plugin_of(owned).as_deref(), Some("example.novels"));
        assert_eq!(plugin_of(r#"{"document":{"name":"x"}}"#), None);
        assert_eq!(plugin_of("not json"), None);
    }

    #[test]
    fn steps_share_one_time_scale_in_order() {
        let bars = timeline(&[step("fetch", "succeeded", Some(300)), step("store", "failed", Some(100))]);
        assert_eq!(bars.len(), 2);
        assert_eq!((bars[0].start, bars[0].width), (0.0, 0.75));
        assert_eq!((bars[1].start, bars[1].width), (0.75, 0.25));
        assert_eq!(bars[1].status, "failed");
    }

    #[test]
    fn steps_without_durations_share_the_scale_equally() {
        let bars = timeline(&[step("a", "succeeded", None), step("b", "succeeded", None), step("c", "skipped", None)]);
        let starts: Vec<f32> = bars.iter().map(|bar| bar.start).collect();
        assert_eq!(starts, vec![0.0, 1.0 / 3.0, 2.0 / 3.0]);
        assert!(bars.iter().all(|bar| (bar.width - 1.0 / 3.0).abs() < 1e-6));
        assert!(timeline(&[]).is_empty());
    }

    #[test]
    fn execution_logs_parse_from_the_core_json_shape() {
        let body = r#"{"id":4,"workflow_name":"w","status":"failed","started_at":"2026-12-18T09:00:00",
            "input_json":"{}","error":"HTTP 403","logs":[{"name":"fetch","status":"failed"}]}"#;
        let parsed: Execution = serde_json::from_str(body).unwrap();
        assert_eq!(parsed.logs, vec![step("fetch", "failed", None)]);
        assert_eq!(parsed.acknowledged_at, None);
    }

    #[test]
    fn beads_and_words_follow_the_status_vocabulary() {
        assert_eq!(bead("succeeded"), Bead::Done);
        assert_eq!(bead("failed"), Bead::Failed);
        assert_eq!(bead("running"), Bead::Running);
        assert_eq!(bead("skipped"), Bead::Skipped);
        assert_eq!(bead("waiting"), Bead::Queued);
        assert_eq!(state_word("succeeded"), "Done");
        assert_eq!(state_word("failed"), "Failed");
        assert_eq!(state_word("waiting"), "Queued");
    }

    #[test]
    fn a_failure_says_what_where_and_what_next() {
        let logs = vec![step("login", "succeeded", Some(5)), step("download", "failed", Some(9))];
        let failed = run("failed", "2026-12-18T09:00:00", logs, Some("The site returned 403 Forbidden"));
        let parts = failure(&failed).expect("a failed run has a failure");
        assert_eq!(parts.what, "The site returned 403 Forbidden");
        assert_eq!(parts.place.as_deref(), Some("Stopped at step 2 · download"));
        assert!(parts.next.starts_with("Run again"));

        let succeeded = run("succeeded", "2026-12-18T09:00:00", vec![], None);
        assert_eq!(failure(&succeeded), None);
    }

    #[test]
    fn a_failure_without_an_error_message_still_says_what_happened() {
        let failed = run("failed", "2026-12-18T09:00:00", vec![], None);
        let parts = failure(&failed).unwrap();
        assert_eq!(parts.what, "The run did not finish");
        assert_eq!(parts.place, None);
    }

    #[test]
    fn home_counts_only_todays_runs() {
        let runs = vec![
            run("failed", "2026-12-18T08:00:00", vec![], Some("x")),
            run("succeeded", "2026-12-18T07:00:00", vec![], None),
            run("running", "2026-12-18T10:00:00", vec![], None),
            run("failed", "2026-12-17T23:00:00", vec![], Some("old")),
        ];
        let counts = today(&runs, "2026-12-18");
        assert_eq!(counts, Today { failed: 1, succeeded: 1, running: 1 });
        assert_eq!(status_sentence(counts), "1 run failed today. Open it to see why.");
        assert_eq!(status_sentence(Today::default()), "Nothing has run today.");
        assert_eq!(status_sentence(Today { failed: 0, succeeded: 3, running: 0 }), "All 3 runs today finished.");
        assert_eq!(status_sentence(Today { failed: 0, succeeded: 0, running: 2 }), "2 runs are going right now.");
    }

    #[test]
    fn home_lists_failures_first_then_the_newest() {
        let runs = vec![
            run("succeeded", "2026-12-18T11:00:00", vec![], None),
            run("failed", "2026-12-18T08:00:00", vec![], Some("x")),
            run("failed", "2026-12-18T09:00:00", vec![], Some("y")),
            run("succeeded", "2026-12-18T10:00:00", vec![], None),
        ];
        let order: Vec<&str> = home_order(&runs, "2026-12-18").iter().map(|run| run.started_at.as_str()).collect();
        assert_eq!(
            order,
            vec!["2026-12-18T09:00:00", "2026-12-18T08:00:00", "2026-12-18T11:00:00", "2026-12-18T10:00:00"]
        );
    }

    #[test]
    fn a_workflow_list_names_how_each_workflow_starts() {
        let summary = |schedule: &str| trigger_summary(&format!(r#"{{"schedule":{schedule}}}"#));
        assert_eq!(summary(r#"{"every":{"hours":1}}"#), "Hourly");
        assert_eq!(summary(r#"{"every":{"days":1}}"#), "Daily");
        assert_eq!(summary(r#"{"every":{"minutes":5}}"#), "Every 5 minutes");
        assert_eq!(summary(r#"{"every":{"minutes":1}}"#), "Every minute");
        assert_eq!(summary(r#"{"cron":"0 0 * * *"}"#), "Cron: 0 0 * * *");
        assert_eq!(summary(r#"{"after":{"seconds":5}}"#), "After each run");
        assert_eq!(trigger_summary(r#"{"do":[]}"#), "Run by hand");
        assert_eq!(trigger_summary("not json"), "Run by hand");
    }

    #[test]
    fn steps_are_read_from_the_do_list_with_their_task_kind() {
        let definition = r#"{"do":[
            {"fetch":{"call":"http","with":{"url":"https://example.com"}}},
            {"store":{"set":{"count":1}}},
            {"loop":{"do":[]}}
        ]}"#;
        let steps = steps_of(definition);
        let pairs: Vec<(&str, &str)> = steps.iter().map(|s| (s.name.as_str(), s.kind.as_str())).collect();
        assert_eq!(pairs, vec![("fetch", "http"), ("store", "set"), ("loop", "do")]);
        assert!(steps_of("not json").is_empty());
        assert!(steps_of("{}").is_empty());
    }

    #[test]
    fn civil_dates_convert_from_epoch_days() {
        assert_eq!(civil_date(0), "1970-01-01");
        assert_eq!(civil_date(20_454), "2026-01-01");
        assert_eq!(civil_date(20_799), "2026-12-12");
        assert_eq!(civil_date(11_016), "2000-02-29");
    }
}
