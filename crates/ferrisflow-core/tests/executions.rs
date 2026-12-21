//! Opening a run acknowledges it, and only unopened failures count as needing attention.

use ferrisflow_core::{Core, CoreError, OpenOptions, models::execution};
use sea_orm::{ActiveModelTrait, Set};

async fn open() -> Core {
    // A counter, not a timestamp: parallel tests must never share a database file.
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let path = std::env::temp_dir().join(format!(
        "ferrisflow-core-executions-{}-{}.db",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let _ = std::fs::remove_file(&path);
    let url = format!("sqlite://{}?mode=rwc", path.display());
    Core::open(OpenOptions { database_url: url, seed_admin: false }).await.expect("open core")
}

async fn record(core: &Core, status: &str) -> i32 {
    execution::ActiveModel {
        id: sea_orm::NotSet,
        workflow_id: Set(None),
        workflow_name: Set("check-brightnovels".into()),
        status: Set(status.into()),
        started_at: Set(chrono::Utc::now().naive_utc()),
        finished_at: Set(None),
        duration_ms: Set(None),
        input_json: Set("{}".into()),
        output_json: Set(None),
        error: Set(None),
        definition_json: Set("{}".into()),
        logs_json: Set("[]".into()),
        acknowledged_at: Set(None),
    }
    .insert(&core.db)
    .await
    .expect("insert execution")
    .id
}

#[tokio::test]
async fn only_unopened_failures_need_attention() {
    let core = open().await;
    let workflows = core.workflows();
    let failed = record(&core, "failed").await;
    let _succeeded = record(&core, "succeeded").await;
    assert_eq!(workflows.unacknowledged_failure_count().await.unwrap(), 1);

    let opened = workflows.acknowledge_execution(failed).await.unwrap();
    assert!(opened.acknowledged_at.is_some(), "opening a run records when");
    assert_eq!(workflows.unacknowledged_failure_count().await.unwrap(), 0);
}

#[tokio::test]
async fn acknowledging_twice_keeps_the_first_time_it_was_opened() {
    let core = open().await;
    let workflows = core.workflows();
    let failed = record(&core, "failed").await;
    let first = workflows.acknowledge_execution(failed).await.unwrap().acknowledged_at;
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    let second = workflows.acknowledge_execution(failed).await.unwrap().acknowledged_at;
    assert_eq!(first, second);
}

#[tokio::test]
async fn acknowledging_a_missing_run_is_not_found() {
    let core = open().await;
    let error = core.workflows().acknowledge_execution(9_999).await.unwrap_err();
    assert!(matches!(error, CoreError::NotFound(_)), "{error}");
}

#[tokio::test]
async fn a_succeeded_run_is_never_counted_as_a_failure() {
    let core = open().await;
    let _ = record(&core, "succeeded").await;
    let _ = record(&core, "running").await;
    assert_eq!(core.workflows().unacknowledged_failure_count().await.unwrap(), 0);
}
