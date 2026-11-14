// Cross-ring task state machine (FLOW-01) and break-glass (acceptance #10).
mod common;
use common::*;
use serde_json::{Value, json};

async fn new_task(env: &Env, nurse: &str) -> Value {
    env.post_idem(nurse, "/v1/tasks", json!({ "originCode": "Med3a", "targetCode": "Mnt3a", "title": "Clean Bed 2B after discharge" })).await.body
}

#[tokio::test(flavor = "multi_thread")]
async fn routes_med3a_to_mnt3a_and_only_the_target_progresses_it() {
    let env = Env::new(vec![]).await;
    let (nurse, hk) = (env.login("nurse.demo").await, env.login("hk.demo").await);
    let t = new_task(&env, &nurse).await;
    assert_eq!((t["status"].as_str(), t["version"].as_i64(), t["originCode"].as_str(), t["targetCode"].as_str()),
        (Some("requested"), Some(1), Some("Med3a"), Some("Mnt3a")));
    let list = env.get(&hk, "/v1/tasks?targetCode=Mnt3a").await.body["tasks"].clone();
    assert!(list.as_array().unwrap().iter().any(|x| x["id"] == t["id"]));
    let id = t["id"].as_str().unwrap();
    assert_eq!(env.post(&nurse, &format!("/v1/tasks/{id}/transition"), json!({ "to": "accepted", "expectedVersion": 1 })).await.status, 403);
    let ok = env.post(&hk, &format!("/v1/tasks/{id}/transition"), json!({ "to": "accepted", "expectedVersion": 1 })).await;
    assert_eq!(ok.status, 200);
    assert_eq!(ok.body["version"], 2);
    env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn cannot_create_from_a_subdivision_the_user_does_not_work_in_or_unknown_codes() {
    let env = Env::new(vec![]).await;
    let nurse = env.login("nurse.demo").await;
    let r = env.post_idem(&nurse, "/v1/tasks", json!({ "originCode": "Adm4c", "targetCode": "Mnt3a", "title": "Forged origin" })).await;
    assert_eq!(r.status, 403);
    let r = env.post_idem(&nurse, "/v1/tasks", json!({ "originCode": "Med3a", "targetCode": "Med1e", "title": "Fifth branch" })).await;
    assert_eq!(r.status, 400);
    env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn enforces_state_machine_reasons_and_optimistic_concurrency() {
    let env = Env::new(vec![]).await;
    let (nurse, hk) = (env.login("nurse.demo").await, env.login("hk.demo").await);
    let t = new_task(&env, &nurse).await;
    let url = format!("/v1/tasks/{}/transition", t["id"].as_str().unwrap());
    let skip = env.post(&hk, &url, json!({ "to": "completed", "expectedVersion": 1 })).await;
    assert_eq!(skip.status, 422);
    assert_eq!(skip.body["error"]["details"]["allowed"], json!(["accepted", "cancelled"]));
    assert_eq!(env.post(&hk, &url, json!({ "to": "cancelled", "expectedVersion": 1 })).await.status, 400);
    env.post(&hk, &url, json!({ "to": "accepted", "expectedVersion": 1 })).await;
    let stale = env.post(&hk, &url, json!({ "to": "in_progress", "expectedVersion": 1 })).await;
    assert_eq!(stale.status, 409);
    assert_eq!(stale.code(), "version_conflict");
    let hist = env.get(&hk, &format!("/v1/tasks/{}/history", t["id"].as_str().unwrap())).await;
    let to: Vec<&str> = hist.body["history"].as_array().unwrap().iter().map(|h| h["to"].as_str().unwrap()).collect();
    assert_eq!(to, vec!["requested", "accepted"]);
    env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn break_glass_is_scoped_audited_and_reviewable() {
    let env = Env::new(vec![]).await;
    let (nurse, dr, auditor) = (env.login("nurse.demo").await, env.login("dr.demo").await, env.login("auditor.demo").await);
    assert_eq!(env.get(&nurse, "/v1/chart/PT-SYN-0042").await.status, 403);
    assert_eq!(env.post(&nurse, "/v1/break-glass", json!({ "patientRef": "PT-SYN-0042", "reason": "short" })).await.status, 400);
    let g = env
        .post(&nurse, "/v1/break-glass", json!({ "patientRef": "PT-SYN-0042", "reason": "Patient collapsed in corridor; treating clinician unavailable", "minutes": 15 }))
        .await;
    assert_eq!(g.status, 201);
    let gid = g.body["id"].as_str().unwrap().to_string();
    let chart = env.get(&nurse, "/v1/chart/PT-SYN-0042").await;
    assert_eq!(chart.status, 200);
    assert_eq!(chart.body["viaBreakGlass"], true);
    assert_eq!(env.get(&nurse, "/v1/chart/PT-SYN-0099").await.status, 403); // other patient
    assert_eq!(env.count("SELECT count(*)::int n FROM audit_event WHERE break_glass_id = $1", &[&gid]).await, 2); // activation + chart read
    // Doctor has standing access: not marked as break-glass.
    assert_eq!(env.get(&dr, "/v1/chart/PT-SYN-0042").await.body["viaBreakGlass"], false);
    let reviews = env.get(&auditor, "/v1/break-glass/reviews").await.body["grants"].clone();
    assert_eq!(reviews[0]["id"], gid.as_str());
    assert_eq!(reviews[0]["reviewOutcome"], Value::Null);
    assert_eq!(reviews[0]["auditedActions"], 2);
    let url = format!("/v1/break-glass/{gid}/review");
    assert_eq!(env.post(&auditor, &url, json!({ "outcome": "appropriate", "note": "Verified against incident log" })).await.status, 200);
    assert_eq!(env.post(&auditor, &url, json!({ "outcome": "appropriate", "note": "again" })).await.status, 409);
    env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn break_glass_expires_and_cannot_exceed_60_minutes() {
    let env = Env::new(vec![]).await;
    let nurse = env.login("nurse.demo").await;
    let g = env.post(&nurse, "/v1/break-glass", json!({ "patientRef": "PT-SYN-0077", "reason": "Emergency airway support needed now" })).await;
    let gid = g.body["id"].as_str().unwrap().to_string();
    assert_eq!(env.get(&nurse, "/v1/chart/PT-SYN-0077").await.status, 200);
    env.db
        .exec("UPDATE break_glass_grant SET granted_at = now() - interval '2 hours', expires_at = now() - interval '1 hour' WHERE id = $1", &[gid.as_str().into()])
        .await
        .unwrap();
    assert_eq!(env.get(&nurse, "/v1/chart/PT-SYN-0077").await.status, 403);
    assert_eq!(env.post(&nurse, "/v1/break-glass", json!({ "patientRef": "PT-SYN-1", "reason": "Long emergency session request", "minutes": 240 })).await.status, 400);
    assert!(env.db.exec("UPDATE break_glass_grant SET expires_at = granted_at + interval '3 hours' WHERE id = $1", &[gid.as_str().into()]).await.is_err());
    env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn break_glass_requires_the_privilege() {
    let env = Env::new(vec![]).await;
    let hk = env.login("hk.demo").await;
    assert_eq!(env.post(&hk, "/v1/break-glass", json!({ "patientRef": "PT-SYN-1", "reason": "Housekeeping should not do this" })).await.status, 403);
    env.close().await;
}
