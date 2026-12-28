//! What workflows may do in Ferrisflow's own database, on a real PostgreSQL set up as
//! `docker-compose.yml` sets it up. Needs Docker or Podman:
//! `cargo test -p ferrisflow-core --test postgres -- --ignored`

use ferrisflow_core::{
    db_triggers, primitives,
    store::{Core, OpenOptions},
    workflow_role,
};
use sea_orm::{ConnectionTrait, Database, DatabaseBackend, Statement};
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc};
use testcontainers::{
    GenericImage, ImageExt,
    core::{ContainerPort, WaitFor},
    runners::AsyncRunner,
};

const PASSWORD: &str = "a-password-for-the-test";
const NO_ROLE: &str = "until FERRISFLOW_WORKFLOW_DATABASE_URL names a role";
// 32 zero bytes, written in hex.
const MASTER_KEY: &str = "0000000000000000000000000000000000000000000000000000000000000000";
const DENIED: &str = "permission denied";

async fn call(core: &Core, name: &str, with: Value) -> Result<Value, String> {
    let definition = json!({
        "document": { "dsl": "1.0.3", "namespace": "tests", "name": "node", "version": "1.0.0" },
        "do": [{ "node": { "call": name, "with": with } }],
    });
    primitives::run(Arc::new(core.db.clone()), &definition, json!({ "id": 7, "title": "seven" })).await
}

async fn database(core: &Core, with: Value) -> Result<Value, String> {
    call(core, "core.database", with).await
}

/// The import and export of a table, whose types PostgreSQL is strict about.
async fn rows_from_a_file_become_what_the_table_holds(core: &Core) {
    let column = |name: &str, kind: &str| json!({ "name": name, "type": kind });
    let id = json!({ "name": "id", "type": "integer", "primaryKey": true });
    let columns = [id, column("title", "string"), column("price", "number"), column("live", "boolean")];
    database(core, json!({ "operation": "createTable", "table": "articles", "columns": columns })).await.unwrap();
    let import = async |rows: Value, replace: bool| {
        let request = serde_json::from_value(json!({ "rows": rows, "replace": replace })).unwrap();
        core.workflows().import_records("public.articles", request).await
    };

    // The second row holds text only, as every row of a CSV file does.
    let rows = json!([
        { "id": 3, "title": "three", "price": 1.5, "live": true },
        { "id": "5", "title": "five", "price": "2.5", "live": "false" },
    ]);
    assert_eq!(import(rows.clone(), false).await.unwrap().added, 2);
    let stored = core.workflows().all_records("articles").await.unwrap();
    assert_eq!(stored["rows"], json!([
        { "id": 3, "title": "three", "price": 1.5, "live": true },
        { "id": 5, "title": "five", "price": 2.5, "live": false },
    ]));
    assert_eq!(import(rows, false).await.unwrap().skipped, 2);
    assert_eq!(import(json!([{ "id": 3, "title": "drei" }]), true).await.unwrap().replaced, 1);

    // A row without an id gets the next one, not one the file brought.
    assert_eq!(import(json!([{ "title": "six" }]), false).await.unwrap().added, 1);
    let error = import(json!([{ "title": "seven" }, { "price": "cheap" }]), false).await.unwrap_err();
    assert!(error.to_string().contains("Row 2"), "{error}");
    let stored = core.workflows().all_records("articles").await.unwrap();
    assert_eq!(stored["rows"][0], json!({ "id": 3, "title": "drei", "price": 1.5, "live": true }));
    assert_eq!(stored["rows"][2]["id"], 6);
    assert_eq!(stored["rows"].as_array().unwrap().len(), 3);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "starts containers"]
async fn a_workflow_cannot_reach_what_it_should_not() {
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docker/postgres-init.sh");
    let server = GenericImage::new("docker.io/library/postgres", "18.2")
        .with_exposed_port(ContainerPort::Tcp(5432))
        // The first start restarts the server once, after the init script.
        .with_wait_for(WaitFor::message_on_stdout("PostgreSQL init process complete"))
        .with_wait_for(WaitFor::message_on_stderr("database system is ready to accept connections"))
        .with_env_var("POSTGRES_PASSWORD", PASSWORD)
        .with_env_var("FERRISFLOW_DB_PASSWORD", PASSWORD)
        .with_env_var("FERRISFLOW_WORKFLOW_DB_PASSWORD", PASSWORD)
        .with_copy_to("/docker-entrypoint-initdb.d/ferrisflow.sh", script)
        .start()
        .await
        .expect("start PostgreSQL");
    let port = server.get_host_port_ipv4(5432).await.unwrap();
    let url = format!("postgres://ferrisflow:{PASSWORD}@127.0.0.1:{port}/ferrisflow");

    let role_url = format!("postgres://ferrisflow_workflow:{PASSWORD}@127.0.0.1:{port}/ferrisflow");
    // SAFETY: the only test in this binary, before anything else reads the environment.
    unsafe { std::env::set_var(workflow_role::ENV, &role_url) };

    // The migrations and the bundled plugin install as a role that is not a superuser.
    let core = Core::open(OpenOptions { database_url: url.clone(), seed_admin: true }).await.unwrap();
    let superuser = core
        .db
        .query_one_raw(Statement::from_string(
            DatabaseBackend::Postgres,
            "SELECT current_setting('is_superuser') AS value",
        ))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(superuser.try_get::<String>("", "value").unwrap(), "off");

    core.db
        .execute_unprepared("UPDATE users SET password_hash = 'the-hash-of-the-administrator'")
        .await
        .unwrap();

    // Each of these reads the password hashes without naming the table, which is why the text
    // of a statement cannot be what decides.
    let hidden = "FROM us' || 'ers'";
    let attacks = [
        format!("SELECT word FROM ts_stat('SELECT to_tsvector(''simple'', password_hash) {hidden})"),
        format!(
            "SELECT ts_rewrite('a'::tsquery, 'SELECT ''a''::tsquery, plainto_tsquery(''simple'', password_hash) {hidden})::text AS word"
        ),
    ];
    for attack in &attacks {
        let direct = Database::connect(&url).await.unwrap();
        let rows = direct
            .query_all_raw(Statement::from_string(DatabaseBackend::Postgres, attack.clone()))
            .await
            .unwrap();
        assert!(!rows.is_empty(), "the attack works on the database itself: {attack}");

        for with in [
            json!({ "operation": "executeQuery", "query": attack }),
            json!({ "operation": "execute", "query": attack }),
            json!({ "operation": "${ \"executeQuery\" }", "query": attack }),
            json!({ "operation": "transaction", "statements": [{ "operation": "executeQuery", "query": attack }] }),
        ] {
            let error = database(&core, with.clone()).await.unwrap_err();
            assert!(error.contains(DENIED), "{with}: {error}");
        }
    }

    // Hand-written SQL works on everything else, and the role cannot raise itself.
    let written = |query: &str| json!({ "operation": "executeQuery", "query": query });
    let plugins = database(&core, written("SELECT count(*)::int AS n FROM plugins")).await.unwrap();
    assert_eq!(plugins, json!([{ "n": 1 }]));
    for query in [
        "SELECT set_config('role', 'ferrisflow', false)",
        "GRANT ferrisflow TO ferrisflow_workflow",
        "CREATE TABLE mine (id int)",
    ] {
        database(&core, written(query)).await.unwrap_err();
    }

    // Without a role, or with one that can do too much, there is no hand-written SQL.
    for (url, refusal) in [("", NO_ROLE), (url.as_str(), "can do more than a workflow may")] {
        // SAFETY: nothing runs beside this.
        unsafe { std::env::set_var(workflow_role::ENV, url) };
        let error = database(&core, written("SELECT 1 AS n")).await.unwrap_err();
        assert!(error.contains(refusal), "{error}");
    }
    // SAFETY: as above.
    unsafe { std::env::set_var(workflow_role::ENV, &role_url) };

    // The node's own statements still may not name what is protected.
    for table in ["users", "ai_providers", "app_settings", "credentials", "variables", "database_trigger_registry", "workflow_revisions", "seaql_migrations"] {
        for with in [
            json!({ "table": table }),
            json!({ "operation": "insert", "table": table }),
            json!({ "operation": "deleteTable", "table": table, "deleteCommand": "drop" }),
        ] {
            let error = database(&core, with.clone()).await.unwrap_err();
            assert!(error.contains("may not"), "{with}: {error}");
        }
    }
    // A name cannot break out of its quotes.
    let error = database(&core, json!({ "table": "x\" , us\"\"ers --" })).await.unwrap_err();
    assert!(error.contains("may not") || error.contains("does not exist"), "{error}");

    keeps_a_workflow_history(&core).await;

    // Ordinary work goes on, expressions included.
    database(&core, json!({ "operation": "createTable", "table": "books", "columns": [
        { "name": "id", "type": "integer", "primaryKey": true },
        { "name": "title", "type": "string" },
    ] }))
    .await
    .unwrap();
    database(&core, json!({ "operation": "${ \"insert\" }", "table": "books" })).await.unwrap();
    database(&core, json!({ "operation": "transaction", "statements": [
        { "operation": "upsert", "table": "books", "columnsToMatchOn": ["id"] },
    ] }))
    .await
    .unwrap();
    let books = database(&core, json!({
        "table": "${ \"books\" }",
        "where": [{ "column": "id", "value": "${ .id }" }],
    }))
    .await
    .unwrap();
    assert_eq!(books, json!([{ "id": 7, "title": "seven" }]));
    // A table made while the server runs is there for hand-written SQL too.
    let books = database(&core, written("SELECT title FROM books")).await.unwrap();
    assert_eq!(books, json!([{ "title": "seven" }]));

    // Writing to a table that a database trigger watches records the event, although the role
    // may not touch the events itself.
    core.db
        .execute_unprepared(
            "CREATE FUNCTION ff_db_event_fn_test() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN \
             INSERT INTO database_events (source_table, operation, occurred_at) \
             VALUES ('public.books', TG_OP, CURRENT_TIMESTAMP); RETURN NULL; END $$; \
             CREATE TRIGGER watched AFTER INSERT ON books FOR EACH ROW EXECUTE FUNCTION ff_db_event_fn_test()",
        )
        .await
        .unwrap();
    // Opening again upgrades what an earlier version installed.
    Core::open(OpenOptions { database_url: url.clone(), seed_admin: false }).await.unwrap();
    database(&core, written("INSERT INTO books (id, title) VALUES (8, 'eight')")).await.unwrap();

    // So does a trigger installed now, by a role that is not a superuser.
    core.db
        .execute_unprepared("DROP TRIGGER watched ON books; CREATE TABLE shelves (id int)")
        .await
        .unwrap();
    let listener = core.db.clone();
    let waiting =
        tokio::spawn(async move { db_triggers::listen_for_event(&listener, "public.shelves").await });
    let written_to = written("INSERT INTO shelves (id) VALUES (1)");
    while !waiting.is_finished() {
        database(&core, written_to.clone()).await.unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    let event = waiting.await.unwrap().unwrap().expect("an event");
    assert_eq!(event["operation"], "INSERT", "{event}");

    rows_from_a_file_become_what_the_table_holds(&core).await;

    // The database node for other servers can name this one, and needs its password.
    for (user, password) in [("postgres", ""), ("ferrisflow", ""), ("ferrisflow", "guess")] {
        let with = json!({
            "operation": "executeQuery", "query": "SELECT 1", "host": "127.0.0.1", "port": port,
            "database": "ferrisflow", "user": user, "password": password,
        });
        let error = call(&core, "core.postgres", with).await.unwrap_err();
        assert!(error.to_lowercase().contains("password"), "{user}: {error}");
    }

    // The setup from before, a superuser and no second role configured: the server makes one.
    // The address names no database, so it is the one called after the user.
    // SAFETY: nothing runs beside this.
    unsafe {
        std::env::remove_var(workflow_role::ENV);
        std::env::set_var("FERRISFLOW_MASTER_KEY", MASTER_KEY);
    }
    let superuser = format!("postgres://postgres:{PASSWORD}@127.0.0.1:{port}");
    let open = || Core::open(OpenOptions { database_url: superuser.clone(), seed_admin: true });
    open().await.unwrap();
    // A restart takes the role over again.
    let core = open().await.unwrap();
    let ran = database(&core, written("SELECT current_user::text AS role")).await.unwrap();
    assert_eq!(ran, json!([{ "role": "ferrisflow_workflow_postgres" }]));
    for attack in &attacks {
        let error = database(&core, written(attack)).await.unwrap_err();
        assert!(error.contains(DENIED), "{attack}: {error}");
    }
}

/// Row locks, sequences and boolean columns differ from SQLite, where the rest of this is tested.
async fn keeps_a_workflow_history(core: &Core) {
    let draft = |name: &str| {
        json!({
            "name": name, "active": true,
            "definition_json": json!({
                "document": { "dsl": "1.0.0", "namespace": "tests", "name": "history", "version": "1.0.0" },
                "do": [{ "start": { "set": { "message": name } } }],
            }).to_string(),
        })
    };
    let workflows = core.workflows();
    let id = workflows.create(serde_json::from_value(draft("first")).unwrap()).await.unwrap().id;
    let saves: Vec<_> = (0..8)
        .map(|turn| {
            let (core, input) = (core.clone(), serde_json::from_value(draft(&format!("save {turn}"))).unwrap());
            tokio::spawn(async move { core.workflows().update(id, input).await })
        })
        .collect();
    for save in saves {
        save.await.unwrap().unwrap();
    }
    assert_eq!(workflows.revisions(id).await.unwrap().len(), 9, "saves at the same time wait for each other");
    assert_eq!(workflows.restore_revision(id, 1).await.unwrap().name, "first");

    workflows.delete(id).await.unwrap();
    assert_eq!(workflows.deleted().await.unwrap()[0].id, id);
    let recovered = workflows.recover(id).await.unwrap();
    assert_eq!((recovered.id, recovered.active), (id, false));
    let next = workflows.create(serde_json::from_value(draft("next")).unwrap()).await.unwrap();
    assert_ne!(next.id, id);
    for id in [id, next.id] {
        workflows.delete(id).await.unwrap();
        workflows.purge(id).await.unwrap();
    }
    assert!(workflows.deleted().await.unwrap().is_empty());
}
