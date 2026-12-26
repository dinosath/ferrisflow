//! Keep native OWS schedules in sync with enabled, saved workflows, and say when they next fire.
use crate::{CoreError, CoreResult, primitives, store::Core as AppState};
use serde::Serialize;
use serde_json::Value;
use std::{sync::Arc, time::Duration};

pub fn spawn(state: AppState) {
    tokio::spawn(watch(state, Duration::from_secs(5)));
}

async fn watch(state: AppState, refresh: Duration) {
    // Keep a strong reference while function invokers hold weak references.
    let db = Arc::new(state.db.clone());
    let mut signature = String::new();
    let mut running: Vec<(ows::Runtime, ows::ScheduleSet)> = Vec::new();
    let mut interval = tokio::time::interval(refresh);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        interval.tick().await;
        let result = async {
            let definitions = primitives::definitions(&*db).await?;
            let mut next = serde_json::to_string(&definitions).map_err(|error| error.to_string())?;
            // A schedule keeps the secrets it started with, so a changed or renewed secret must
            // restart it. Only a fingerprint of the values is kept, never the values.
            next.push_str(&secrets_fingerprint(&state, &definitions).await);
            if next == signature {
                return Ok::<_, String>(());
            }
            // Dropping the previous ScheduleSet cancels removed/disabled schedules.
            running.clear();
            for definition in
                definitions.into_iter().filter(|definition| definition.get("schedule").is_some())
            {
                let (runtime, ..) = primitives::runtime_with_secrets(db.clone(), definition, async |declared| {
                    state.secrets().resolve_for(&declared).await.map_err(|error| error.to_string())
                })
                .await?;
                let schedules =
                    runtime.start_schedules().await.map_err(|error| error.to_string())?;
                running.push((runtime, schedules));
            }
            signature = next;
            Ok(())
        }
        .await;
        if let Err(error) = result {
            tracing::warn!(%error, "Could not reconcile workflow schedules");
        }
    }
}

/// A digest of the secret values and connections the scheduled workflows may use.
async fn secrets_fingerprint(state: &AppState, definitions: &[Value]) -> String {
    use sha2::{Digest, Sha256};
    let scheduled = definitions
        .iter()
        .filter(|definition| definition.get("schedule").is_some())
        .cloned()
        .collect::<Vec<_>>();
    let mut bound = scheduled.clone();
    if let Err(error) = crate::services::connections::bind(&state.db, &mut bound).await {
        tracing::warn!(%error, "a scheduled workflow names a connection that is not there");
        return "unbound".into();
    }
    let declared = crate::services::secrets::declarations(&bound);
    if declared.iter().all(|declared| declared.names.is_empty()) {
        return String::new();
    }
    let values = match state.secrets().resolve_for(&declared).await {
        Ok(values) => values,
        Err(error) => {
            tracing::warn!(%error, "a scheduled workflow uses a secret that cannot be read");
            return "unreadable".into();
        }
    };
    let mut ordered = values.values.into_iter().collect::<Vec<_>>();
    ordered.sort();
    let mut hash = Sha256::new();
    for (name, value) in ordered {
        hash.update(name.as_bytes());
        hash.update([0]);
        hash.update(value.as_bytes());
        hash.update([0]);
    }
    format!("{:x}", hash.finalize())
}

/// When a workflow's schedule fires next.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NextRuns {
    /// `every`, `after` or `cron`; `None` when the workflow has no schedule.
    pub trigger: Option<&'static str>,
    /// Soonest first. Empty for `after`, which waits for each run to finish before it starts the
    /// next one, so no time can be known in advance.
    pub at: Vec<chrono::DateTime<chrono::Utc>>,
}

/// The next `count` times a workflow definition's schedule fires after `from` (epoch seconds).
///
/// `every` fires one interval after `from`, then once per interval, as the runtime does. A cron
/// expression is read by the same parser the runtime uses.
pub fn next_runs(definition: &Value, from: i64, count: usize) -> CoreResult<NextRuns> {
    let Some(schedule) = definition.get("schedule") else {
        return Ok(NextRuns { trigger: None, at: Vec::new() });
    };
    if let Some(every) = schedule.get("every") {
        let step_ms = duration_ms(every)?;
        let at = (1..=count as i64)
            .filter_map(|k| chrono::DateTime::from_timestamp_millis(from * 1000 + k * step_ms))
            .collect();
        return Ok(NextRuns { trigger: Some("every"), at });
    }
    if let Some(after) = schedule.get("after") {
        duration_ms(after)?;
        return Ok(NextRuns { trigger: Some("after"), at: Vec::new() });
    }
    if let Some(cron) = schedule.get("cron").and_then(Value::as_str) {
        let parsed = ows_scheduler::CronSchedule::parse(cron)
            .map_err(|error| CoreError::Invalid(format!("the cron schedule is not valid: {error}")))?;
        let at = parsed
            .next_after_epoch_n(from, count)
            .into_iter()
            .filter_map(|seconds| chrono::DateTime::from_timestamp(seconds, 0))
            .collect();
        return Ok(NextRuns { trigger: Some("cron"), at });
    }
    Err(CoreError::Invalid("the schedule needs one of every, after or cron".to_owned()))
}

/// A duration written as `{ "days": 1, "hours": 2, "minutes": 3, "seconds": 4, "milliseconds": 5 }`.
/// It must be positive.
fn duration_ms(value: &Value) -> CoreResult<i64> {
    let object = value
        .as_object()
        .ok_or_else(|| CoreError::Invalid("a schedule duration is an object such as { \"minutes\": 5 }".to_owned()))?;
    let mut total: i64 = 0;
    for (unit, factor) in [
        ("days", 86_400_000_i64),
        ("hours", 3_600_000),
        ("minutes", 60_000),
        ("seconds", 1_000),
        ("milliseconds", 1),
    ] {
        if let Some(amount) = object.get(unit) {
            let amount = amount
                .as_i64()
                .filter(|amount| *amount >= 0)
                .ok_or_else(|| CoreError::Invalid(format!("{unit} in a schedule must be a whole number")))?;
            total += amount * factor;
        }
    }
    if total <= 0 {
        return Err(CoreError::Invalid("a schedule duration must be longer than zero".to_owned()));
    }
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn every_fires_one_interval_after_now_and_then_each_interval() {
        let definition = json!({ "schedule": { "every": { "minutes": 1 } } });
        let next = next_runs(&definition, 1_000_000, 3).unwrap();
        assert_eq!(next.trigger, Some("every"));
        let seconds: Vec<i64> = next.at.iter().map(|at| at.timestamp()).collect();
        assert_eq!(seconds, vec![1_000_060, 1_000_120, 1_000_180]);
    }

    #[test]
    fn every_adds_up_mixed_units() {
        let definition = json!({ "schedule": { "every": { "hours": 1, "seconds": 30 } } });
        let next = next_runs(&definition, 0, 1).unwrap();
        assert_eq!(next.at[0].timestamp(), 3_630);
    }

    #[test]
    fn cron_uses_the_same_parser_as_the_runtime() {
        // Six fields: seconds, minutes, hours, day, month, weekday. Midnight every day.
        let definition = json!({ "schedule": { "cron": "0 0 0 * * *" } });
        let next = next_runs(&definition, 0, 2).unwrap();
        assert_eq!(next.trigger, Some("cron"));
        let seconds: Vec<i64> = next.at.iter().map(|at| at.timestamp()).collect();
        assert_eq!(seconds, vec![86_400, 172_800]);
    }

    #[test]
    fn after_has_no_fixed_times() {
        let definition = json!({ "schedule": { "after": { "seconds": 5 } } });
        let next = next_runs(&definition, 0, 5).unwrap();
        assert_eq!(next.trigger, Some("after"));
        assert!(next.at.is_empty());
    }

    #[test]
    fn a_workflow_without_a_schedule_has_no_runs() {
        let next = next_runs(&json!({ "do": [] }), 0, 5).unwrap();
        assert_eq!(next, NextRuns { trigger: None, at: Vec::new() });
    }

    #[test]
    fn bad_schedules_are_refused_with_a_reason() {
        let bad_cron = next_runs(&json!({ "schedule": { "cron": "not a cron" } }), 0, 1).unwrap_err();
        assert!(bad_cron.to_string().contains("cron"), "{bad_cron}");
        let zero = next_runs(&json!({ "schedule": { "every": { "seconds": 0 } } }), 0, 1).unwrap_err();
        assert!(zero.to_string().contains("longer than zero"), "{zero}");
        let text = next_runs(&json!({ "schedule": { "every": "5 minutes" } }), 0, 1).unwrap_err();
        assert!(text.to_string().contains("object"), "{text}");
        let empty = next_runs(&json!({ "schedule": {} }), 0, 1).unwrap_err();
        assert!(empty.to_string().contains("every, after or cron"), "{empty}");
    }
}
