//! User accounts are checked and stored the same way for every front end.

use ferrisflow_core::{Core, CoreError, OpenOptions, models::user, services::users::UserInput};
use sea_orm::EntityTrait;

async fn open() -> Core {
    // A counter, not a timestamp: parallel tests must never share a database file.
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let path = std::env::temp_dir().join(format!(
        "ferrisflow-core-users-{}-{}.db",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let _ = std::fs::remove_file(&path);
    let url = format!("sqlite://{}?mode=rwc", path.display());
    Core::open(OpenOptions { database_url: url, seed_admin: false }).await.expect("open core")
}

fn input(username: &str) -> UserInput {
    UserInput {
        username: username.into(),
        email: Some("ada@example.com".into()),
        display_name: "Ada".into(),
        password: Some("a long enough password".into()),
    }
}

async fn stored_hash(core: &Core, id: i32) -> Option<String> {
    user::Entity::find_by_id(id).one(&core.db).await.unwrap().unwrap().password_hash
}

#[tokio::test]
async fn accounts_can_be_created_read_updated_and_removed() {
    let core = open().await;
    let users = core.users();
    let created = users.create(input("ada")).await.unwrap();
    assert_eq!((created.username.as_str(), created.email.as_deref()), ("ada", Some("ada@example.com")));
    assert!(users.list().await.unwrap().iter().any(|user| user.id == created.id));
    assert_eq!(users.get(created.id).await.unwrap(), created);

    let mut change = input("ada.l");
    change.display_name = "Ada Lovelace".into();
    let updated = users.update(created.id, change).await.unwrap();
    assert_eq!((updated.username.as_str(), updated.display_name.as_str()), ("ada.l", "Ada Lovelace"));

    users.delete(created.id).await.unwrap();
    assert!(matches!(users.get(created.id).await, Err(CoreError::NotFound(_))));
    assert!(matches!(users.delete(created.id).await, Err(CoreError::NotFound(_))));
}

#[tokio::test]
async fn a_username_can_only_be_taken_once() {
    let core = open().await;
    core.users().create(input("ada")).await.unwrap();
    assert!(matches!(core.users().create(input("ada")).await, Err(CoreError::Conflict(_))));
}

#[tokio::test]
async fn invalid_input_is_refused_before_anything_is_stored() {
    let core = open().await;
    let mut short = input("ada");
    short.password = Some("short".into());
    assert!(matches!(core.users().create(short).await, Err(CoreError::Invalid(_))));
    let count = core.users().list().await.unwrap().len();
    let mut blank = input("  ");
    blank.password = None;
    assert!(matches!(core.users().create(blank).await, Err(CoreError::Invalid(_))));
    assert_eq!(core.users().list().await.unwrap().len(), count);
    assert!(matches!(core.users().update(9999, input("ghost")).await, Err(CoreError::NotFound(_))));
}

#[tokio::test]
async fn the_password_changes_only_when_a_new_one_is_given() {
    let core = open().await;
    let created = core.users().create(input("ada")).await.unwrap();
    let first = stored_hash(&core, created.id).await.expect("a hash");
    assert!(!first.contains("a long enough password"), "the password must never be stored as typed");

    let mut keep = input("ada");
    keep.password = None;
    core.users().update(created.id, keep).await.unwrap();
    assert_eq!(stored_hash(&core, created.id).await.as_deref(), Some(first.as_str()));

    let mut change = input("ada");
    change.password = Some("another long password".into());
    core.users().update(created.id, change).await.unwrap();
    assert_ne!(stored_hash(&core, created.id).await.as_deref(), Some(first.as_str()));
}
