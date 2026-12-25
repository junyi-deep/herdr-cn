use super::*;
use crate::team_view::{CONVERSATIONS, overview};
use rusqlite::StatementStatus;
use std::{hint::black_box, time::Instant};

fn large_history(store: &mut Store) -> Value {
    let mut scope = create(store);
    scope["size"] = json!(1);
    let mut roles = Roles::default();
    run(store, &mut roles);
    run(store, &mut roles);
    let tx = store.db.transaction().unwrap();
    for n in 1..=128 {
        let id = format!("team-{n}");
        let crew = json!({"id":id,"name":id,"members":[
            {"id":"dev","agent":"claude","role":"Developer","prompt":"x".repeat(2048)}
        ]});
        tx.execute("INSERT INTO crews VALUES(?,?)", [id, crew.to_string()])
            .unwrap();
    }
    tx.execute(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<10000)
         INSERT INTO messages(id,mission,task,owner,kind,sender,recipient,body,state,created)
         SELECT 'history-'||i, mission,task,owner,'message','user',member,'example','processed',i
         FROM n JOIN sessions ON sessions.member='前端'",
        [],
    )
    .unwrap();
    tx.commit().unwrap();
    scope
}

fn measure(label: &str, mut read: impl FnMut() -> Value) {
    let bytes = serde_json::to_vec(&read()).unwrap().len();
    let started = Instant::now();
    for _ in 0..100 {
        black_box(read());
    }
    eprintln!(
        "{label} {bytes} bytes, {:?} per read",
        started.elapsed() / 100
    );
}

#[test]
fn large_team_view() {
    let home = TempDir::new().unwrap();
    let mut store = open(home.path());
    let scope = large_history(&mut store);
    store.diagnostic = "diagnostic".into();
    let before = store.db.total_changes();
    let compact = overview(&store, &scope).unwrap();
    // A deterministic query budget, independent of CPU speed. The bundled
    // SQLite must not walk 10,000 completed chat rows to locate the two
    // initialization records.
    let steps = store
        .db
        .prepare_cached(CONVERSATIONS)
        .unwrap()
        .get_status(StatementStatus::VmStep);
    assert!(
        (1..10000).contains(&steps),
        "route lookup used {steps} SQLite VM instructions"
    );
    let full = store.request(&scope).unwrap();
    assert_eq!(store.db.total_changes(), before);
    assert_eq!(full["crews"].as_array().unwrap().len(), 129);
    assert_eq!(full["feed"][0]["id"], "history-10000");
    assert_eq!(full["more"], true);
    assert_eq!(compact["conversations"].as_array().unwrap().len(), 2);
    assert_eq!(
        compact,
        json!({
            "team":full["team"], "conversations":full["conversations"], "diagnostic":full["diagnostic"]
        })
    );
    if std::env::var_os("HERDR_CN_BENCHMARK").is_some() {
        eprintln!("Route query: {steps} SQLite VM instructions");
        measure("full", || store.request(&scope).unwrap());
        measure("overview", || overview(&store, &scope).unwrap());
    }
}

#[test]
fn overview_rechecks_identity_and_never_reads_unrelated_templates_or_settings() {
    let home = TempDir::new().unwrap();
    let mut store = open(home.path());
    let scope = create(&mut store);
    for (key, wrong) in [
        ("space", "other"),
        ("project", "other"),
        ("id", "other"),
        ("op", "team_chat"),
        ("op", " team_snapshot"),
        ("mission", "legacy"),
    ] {
        let mut req = scope.clone();
        req[key] = json!(wrong);
        assert!(overview(&store, &req).is_err(), "{key}");
    }
    store.switching = true;
    assert!(overview(&store, &scope).is_err());
    store.switching = false;
    run(&mut store, &mut Roles::default());
    let first = overview(&store, &scope).unwrap();
    assert_eq!(first["conversations"][0]["terminal"], "t1b");
    store
        .db
        .execute_batch(
            "DROP TABLE crews; DROP TABLE workspace_permissions;
        UPDATE sessions SET checked=0;
        UPDATE messages SET error='lost receipt' WHERE kind='initialize';",
        )
        .unwrap();
    let refreshed = overview(&store, &scope).unwrap();
    assert_eq!(refreshed["conversations"][0]["terminal"], "");
    assert_eq!(refreshed["conversations"][0]["status"], "initializing");
    assert_eq!(refreshed["conversations"][0]["error"], "lost receipt");
    assert!(store.request(&scope).is_err());
}

#[test]
fn single_lookup_rejects_stale_or_ambiguous_routes() {
    let home = TempDir::new().unwrap();
    let mut store = open(home.path());
    let scope = create(&mut store);
    let team = load(&store.db, scope["id"].as_str().unwrap()).unwrap();
    let role = || crate::teams::role(&store.db, &team, "前端");
    let first = role().unwrap();
    assert_eq!(first.status, "initializing");
    assert!(!first.checked);
    store
        .db
        .execute(
            "INSERT INTO sessions(owner,mission,task,member,target,status)
        SELECT 'other',mission,task,member,json_set(target,'$.ownership','other'),status
        FROM sessions WHERE owner=?",
            [&first.target.ownership],
        )
        .unwrap();
    assert!(role().is_err());
    store
        .db
        .execute(
            "UPDATE sessions SET status='retired' WHERE owner='other'",
            [],
        )
        .unwrap();
    assert_eq!(role().unwrap().target.ownership, first.target.ownership);
    for sql in [
        "UPDATE sessions SET status='stopping' WHERE owner=?",
        "UPDATE sessions SET status='closing' WHERE owner=?",
        "UPDATE sessions SET status='idle',target=json_set(target,'$.ownership','wrong') WHERE owner=?",
        "UPDATE sessions SET target=json_set(target,'$.ownership',owner,'$.member.id','后端') WHERE owner=?",
        "UPDATE sessions SET target=json_set(target,'$.member.id',member,'$.member.prompt','stale') WHERE owner=?",
    ] {
        store.db.execute(sql, [&first.target.ownership]).unwrap();
        assert!(role().is_err(), "{sql}");
    }
}
