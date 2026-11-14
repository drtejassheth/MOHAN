// Idempotency (API-01), append-only audit, outbox delivery (FLOW-01).
mod common;
use common::*;
use mohan_api::db::Tx;
use mohan_api::error::ApiError;
use mohan_api::platform::audit::verify_audit_chain;
use mohan_api::platform::outbox::{Consumer, HandlerFuture};
use mohan_core::events::EventEnvelope;
use serde_json::json;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

fn item() -> serde_json::Value {
    json!({ "code": "SYR-5ML", "name": "Syringe 5 ml", "itemType": "consumable", "baseUnit": "ea", "reorderLevel": "200" })
}

#[tokio::test(flavor = "multi_thread")]
async fn retried_request_with_same_key_creates_one_item_and_one_event() {
    let env = Env::new(vec![]).await;
    let store = env.login("store.demo").await;
    let key = vec![("idempotency-key", uuid())];
    let a = env.call(Some(&store), "POST", "/v1/items", Some(item()), &key).await;
    let b = env.call(Some(&store), "POST", "/v1/items", Some(item()), &key).await;
    assert_eq!((a.status, b.status), (201, 201));
    assert_eq!(b.body["id"], a.body["id"]);
    assert_eq!(a.headers["idempotent-replayed"], "false");
    assert_eq!(b.headers["idempotent-replayed"], "true");
    assert_eq!(env.count("SELECT count(*)::int n FROM item WHERE code = 'SYR-5ML'", &[]).await, 1);
    assert_eq!(env.count("SELECT count(*)::int n FROM outbox_event WHERE aggregate_id = $1", &[a.body["id"].as_str().unwrap()]).await, 1);
    env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn rejects_key_reuse_missing_key_and_duplicate_codes() {
    let env = Env::new(vec![]).await;
    let store = env.login("store.demo").await;
    let key = vec![("idempotency-key", uuid())];
    let mut b1 = item();
    b1["code"] = json!("SYR-10ML");
    env.call(Some(&store), "POST", "/v1/items", Some(b1), &key).await;
    let mut b2 = item();
    b2["code"] = json!("SYR-20ML");
    let reuse = env.call(Some(&store), "POST", "/v1/items", Some(b2), &key).await;
    assert_eq!(reuse.status, 409);
    assert_eq!(reuse.code(), "idempotency_key_reused");
    assert_eq!(env.post(&store, "/v1/items", item()).await.status, 400);
    env.post_idem(&store, "/v1/items", item()).await;
    let dup = env.post_idem(&store, "/v1/items", item()).await;
    assert_eq!(dup.status, 409);
    assert_eq!(dup.code(), "duplicate_item_code");
    env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn validates_decimals_and_codes_at_the_boundary() {
    let env = Env::new(vec![]).await;
    let store = env.login("store.demo").await;
    let mut b = item();
    b["code"] = json!("bad code");
    b["reorderLevel"] = json!("-1");
    let r = env.post_idem(&store, "/v1/items", b).await;
    assert_eq!(r.status, 400);
    assert_eq!(r.code(), "validation_failed");
    env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn audit_is_append_only_transactional_and_hash_chained() {
    let env = Env::new(vec![]).await;
    let store = env.login("store.demo").await; // creates the first audit row (row-level triggers need rows)
    for sql in ["UPDATE audit_event SET outcome = 'success'", "DELETE FROM audit_event", "TRUNCATE audit_event"] {
        let e = env.db.batch(sql).await.unwrap_err();
        assert!(e.message.contains("append-only"), "{sql}: {}", e.message);
    }
    let r = env.post_idem(&store, "/v1/items", json!({ "code": "GAUZE-10", "name": "Gauze 10cm", "itemType": "consumable", "baseUnit": "roll" })).await;
    assert_eq!(
        env.count("SELECT count(*)::int n FROM audit_event WHERE action = 'item.create' AND resource_id = $1", &[r.body["id"].as_str().unwrap()]).await,
        1
    );
    env.login("nurse.demo").await;
    let auditor = env.login("auditor.demo").await;
    let v = env.get(&auditor, "/v1/audit/verify").await;
    assert_eq!(v.body["ok"], true, "{}", v.body);
    assert!(v.body["checked"].as_i64().unwrap() > 3);
    env.db
        .batch(
            "ALTER TABLE audit_event DISABLE TRIGGER audit_event_no_update;
             UPDATE audit_event SET reason = 'covered up' WHERE id = (SELECT min(id) FROM audit_event);
             ALTER TABLE audit_event ENABLE TRIGGER audit_event_no_update;",
        )
        .await
        .unwrap();
    let after = verify_audit_chain(&env.db).await.unwrap();
    assert!(!after.ok);
    assert!(after.first_broken_id.is_some());
    env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn outbox_delivers_once_and_survives_redelivery() {
    let env = Env::new(vec![]).await;
    let nurse = env.login("nurse.demo").await;
    let t = env.post_idem(&nurse, "/v1/tasks", json!({ "originCode": "Med3a", "targetCode": "Mnt3a", "title": "Terminal clean Bed 1A", "priority": "urgent" })).await;
    assert_eq!(t.status, 201);
    let id = t.body["id"].as_str().unwrap().to_string();
    env.relay.run_once().await.unwrap();
    let notes = "SELECT count(*)::int n FROM notification WHERE ref_id = $1";
    assert_eq!(env.count(notes, &[&id]).await, 1);
    // Simulate a crash after the side effect but before marking published -> redelivery.
    env.db.exec("UPDATE outbox_event SET published_at = NULL WHERE aggregate_id = $1", &[id.as_str().into()]).await.unwrap();
    env.relay.run_once().await.unwrap();
    assert_eq!(env.count(notes, &[&id]).await, 1);
    env.close().await;
}

static FAIL_CALLS: AtomicUsize = AtomicUsize::new(0);
fn always_fails<'a>(_q: &'a Tx<'a>, _e: &'a EventEnvelope) -> HandlerFuture<'a> {
    Box::pin(async {
        FAIL_CALLS.fetch_add(1, Ordering::SeqCst);
        Err(ApiError::internal("downstream unavailable"))
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn retries_with_backoff_then_dead_letters_and_reports_degraded() {
    let env = Env::new(vec![Consumer { name: "test.alwaysFails", types: &["ItemCreated"], handle: always_fails }]).await;
    let tok = env.login("store.demo").await;
    env.post_idem(&tok, "/v1/items", json!({ "code": "FAIL-1", "name": "Will fail", "itemType": "other", "baseUnit": "ea" })).await;
    for _ in 0..3 {
        env.relay.run_once().await.unwrap();
    }
    assert_eq!(FAIL_CALLS.load(Ordering::SeqCst), 3);
    let ev = env.db.one("SELECT attempts, dead_lettered_at, last_error FROM outbox_event WHERE type = 'ItemCreated'", &[]).await.unwrap();
    assert_eq!(ev["attempts"], 3);
    assert!(!ev["dead_lettered_at"].is_null());
    assert!(ev["last_error"].as_str().unwrap().contains("downstream unavailable"));
    let h = env.call(None, "GET", "/v1/health", None, &[]).await;
    assert_eq!(h.body["status"], "degraded");
    assert_eq!(h.body["outbox"]["deadLettered"], 1);
    env.close().await;
}

static ORDERED_FAIL: AtomicBool = AtomicBool::new(true);
static SEEN: Mutex<Vec<String>> = Mutex::new(Vec::new());
fn ordered<'a>(_q: &'a Tx<'a>, e: &'a EventEnvelope) -> HandlerFuture<'a> {
    Box::pin(async move {
        if ORDERED_FAIL.load(Ordering::SeqCst) && e.kind == "TaskCreated" {
            return Err(ApiError::internal("transient"));
        }
        SEEN.lock().unwrap().push(e.kind.clone());
        Ok(())
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn holds_later_events_for_an_aggregate_until_earlier_ones_are_delivered() {
    let env = Env::new(vec![Consumer { name: "test.ordered", types: &["TaskCreated", "TaskTransitioned"], handle: ordered }]).await;
    let (nurse, hk) = (env.login("nurse.demo").await, env.login("hk.demo").await);
    let t = env.post_idem(&nurse, "/v1/tasks", json!({ "originCode": "Med3a", "targetCode": "Mnt3a", "title": "Clean room 2", "priority": "routine" })).await;
    env.post(&hk, &format!("/v1/tasks/{}/transition", t.body["id"].as_str().unwrap()), json!({ "to": "accepted", "expectedVersion": 1 })).await;
    env.relay.run_once().await.unwrap();
    assert!(SEEN.lock().unwrap().is_empty()); // TaskCreated failed; TaskTransitioned must wait
    ORDERED_FAIL.store(false, Ordering::SeqCst);
    env.relay.run_once().await.unwrap();
    assert_eq!(*SEEN.lock().unwrap(), vec!["TaskCreated", "TaskTransitioned"]);
    env.close().await;
}
