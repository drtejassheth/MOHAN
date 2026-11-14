// Acceptance #9 (server-side authorization), #17 (cross-facility denial), session controls.
mod common;
use common::*;
use mohan_api::seed::DEV_PASSWORD;
use serde_json::json;

async fn denied(env: &Env, action: &str) -> i64 {
    env.count("SELECT count(*)::int n FROM audit_event WHERE action = $1 AND outcome = 'denied'", &[action]).await
}

#[tokio::test(flavor = "multi_thread")]
async fn rejects_unauthenticated_and_forged_tokens() {
    let env = Env::new(vec![]).await;
    assert_eq!(env.call(None, "GET", "/v1/me", None, &[]).await.status, 401);
    assert_eq!(env.call(Some("forged-token"), "GET", "/v1/me", None, &[]).await.status, 401);
    env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn logs_in_with_scoped_context_and_audits_failures_without_enumeration() {
    let env = Env::new(vec![]).await;
    let token = env.login("store.demo").await;
    let me = env.get(&token, "/v1/me").await;
    assert_eq!(me.body["facility"]["code"], "FAC-01");
    assert_eq!(me.body["roles"], json!(["storekeeper"]));
    assert_eq!(me.body["identityProvider"], "dev-local");

    let before = denied(&env, "auth.login").await;
    let bad = env.call(None, "POST", "/v1/auth/login", Some(json!({ "username": "store.demo", "password": "wrong", "facilityCode": "FAC-01" })), &[]).await;
    let unknown = env.call(None, "POST", "/v1/auth/login", Some(json!({ "username": "nobody", "password": "x", "facilityCode": "FAC-01" })), &[]).await;
    assert_eq!(bad.status, 401);
    assert_eq!(unknown.body["error"]["message"], bad.body["error"]["message"]);
    assert_eq!(denied(&env, "auth.login").await, before + 2);
    env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn locks_an_account_after_repeated_failures() {
    let env = Env::new(vec![]).await;
    for _ in 0..5 {
        env.call(None, "POST", "/v1/auth/login", Some(json!({ "username": "front.demo", "password": "wrong", "facilityCode": "FAC-01" })), &[]).await;
    }
    let r = env.call(None, "POST", "/v1/auth/login", Some(json!({ "username": "front.demo", "password": DEV_PASSWORD, "facilityCode": "FAC-01" })), &[]).await;
    assert_eq!(r.status, 401);
    let s = env.db.one("SELECT status FROM app_user WHERE username = 'front.demo'", &[]).await.unwrap();
    assert_eq!(s["status"], "locked");
    env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn expires_idle_sessions_and_revokes_on_logout() {
    let env = Env::new(vec![]).await;
    let t1 = env.login("hk.demo").await;
    env.db
        .exec("UPDATE session SET last_seen_at = now() - interval '31 minutes' WHERE user_id = (SELECT id FROM app_user WHERE username = 'hk.demo')", &[])
        .await
        .unwrap();
    assert_eq!(env.get(&t1, "/v1/me").await.status, 401);
    let t2 = env.login("hk.demo").await;
    assert_eq!(env.call(Some(&t2), "POST", "/v1/auth/logout", None, &[]).await.status, 204);
    assert_eq!(env.get(&t2, "/v1/me").await.status, 401);
    env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn denies_a_nurse_creating_items_and_audits_the_denial() {
    let env = Env::new(vec![]).await;
    let nurse = env.login("nurse.demo").await;
    let before = denied(&env, "authz.check").await;
    let r = env.post_idem(&nurse, "/v1/items", json!({ "code": "X-1", "name": "Test", "itemType": "other", "baseUnit": "ea" })).await;
    assert_eq!(r.status, 403);
    assert_eq!(denied(&env, "authz.check").await, before + 1);
    env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn sysadmin_has_no_clinical_access_and_nurse_cannot_read_audit() {
    let env = Env::new(vec![]).await;
    let admin = env.login("admin.demo").await;
    assert_eq!(env.get(&admin, "/v1/chart/PT-SYN-0001").await.status, 403);
    let nurse = env.login("nurse.demo").await;
    assert_eq!(env.get(&nurse, "/v1/audit").await.status, 403);
    env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn denies_login_at_a_facility_without_a_role() {
    let env = Env::new(vec![]).await;
    let r = env.call(None, "POST", "/v1/auth/login", Some(json!({ "username": "store.sat", "password": DEV_PASSWORD, "facilityCode": "FAC-01" })), &[]).await;
    assert_eq!(r.status, 403);
    assert_eq!(r.code(), "no_facility_access");
    env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn hides_another_facilitys_records_even_with_guessed_id_or_forged_header() {
    let env = Env::new(vec![]).await;
    let main = env.login_at("store.demo", "FAC-01").await;
    let sat = env.login_at("store.sat", "FAC-02").await;
    let main_items = env.get(&main, "/v1/items").await.body["items"].clone();
    let sat_items = env.get(&sat, "/v1/items").await.body["items"].clone();
    let codes = |v: &serde_json::Value| v.as_array().unwrap().iter().map(|i| i["code"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert!(codes(&main_items).contains(&"GLV-STR-75".to_string()));
    assert!(!codes(&sat_items).contains(&"GLV-STR-75".to_string()));
    let target = main_items.as_array().unwrap().iter().find(|i| i["code"] == "GLV-STR-75").unwrap()["id"].as_str().unwrap().to_string();
    let r = env.call(Some(&sat), "GET", &format!("/v1/items/{target}"), None, &[("x-facility-id", "FAC-01".into())]).await;
    assert_eq!(r.status, 404);
    env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn responses_carry_correlation_id_and_standard_error_shape() {
    let env = Env::new(vec![]).await;
    let r = env.call(None, "GET", "/v1/me", None, &[("x-correlation-id", "test-corr-12345".into())]).await;
    assert_eq!(r.headers["x-correlation-id"], "test-corr-12345");
    assert_eq!(r.body["error"]["code"], "unauthenticated");
    assert_eq!(r.body["error"]["correlationId"], "test-corr-12345");
    env.close().await;
}
