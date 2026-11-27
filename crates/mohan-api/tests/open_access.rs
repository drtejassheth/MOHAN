// DEVELOPMENT ONLY password-free sign-in: off by default, and when on it changes nothing after sign-in.
mod common;
use common::*;
use serde_json::json;

#[tokio::test(flavor = "multi_thread")]
async fn password_free_sign_in_is_off_unless_the_server_enables_it() {
    let env = Env::new(vec![]).await;
    assert_eq!(env.call(None, "POST", "/v1/auth/open", Some(json!({ "username": "master.demo" })), &[]).await.status, 404);
    assert_eq!(env.call(None, "GET", "/v1/auth/open", None, &[]).await.status, 404);
    assert_eq!(env.call(None, "GET", "/v1/auth/facilities", None, &[]).await.body["openAccess"], false);
    env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn password_free_sign_in_keeps_roles_permissions_and_audit() {
    let env = Env::new_open().await;
    assert_eq!(env.call(None, "GET", "/v1/auth/facilities", None, &[]).await.body["openAccess"], true);
    let users = env.call(None, "GET", "/v1/auth/open?facilityCode=FAC-01", None, &[]).await;
    assert_eq!(users.status, 200);
    let names: Vec<&str> = users.body["users"].as_array().unwrap().iter().map(|u| u["username"].as_str().unwrap()).collect();
    assert!(names.contains(&"master.demo") && names.contains(&"nurse.demo"), "{names:?}");
    assert!(!names.contains(&"store.sat"), "users without a role at this facility are not offered");

    let r = env.call(None, "POST", "/v1/auth/open", Some(json!({ "username": "nurse.demo" })), &[]).await;
    assert_eq!(r.status, 201, "{}", r.body);
    assert_eq!(r.body["identityProvider"], "dev-open");
    let nurse = r.body["token"].as_str().unwrap().to_string();
    // Still a nurse: can see the ED board, cannot record a disposition-only action or read the audit log.
    assert_eq!(env.get(&nurse, "/v1/ed/board").await.status, 200);
    assert_eq!(env.get(&nurse, "/v1/audit").await.status, 403);

    // Wrong user / no role at facility / unknown facility are refused.
    assert_eq!(env.call(None, "POST", "/v1/auth/open", Some(json!({ "username": "nobody" })), &[]).await.status, 401);
    assert_eq!(env.call(None, "POST", "/v1/auth/open", Some(json!({ "username": "store.sat" })), &[]).await.status, 403);
    assert_eq!(env.call(None, "POST", "/v1/auth/open", Some(json!({ "username": "nurse.demo", "facilityCode": "NOPE" })), &[]).await.status, 401);

    // The sign-in is audited as password-free.
    let auditor = env.call(None, "POST", "/v1/auth/open", Some(json!({ "username": "auditor.demo" })), &[]).await.body["token"].as_str().unwrap().to_string();
    let log = env.get(&auditor, "/v1/audit?action=auth.login").await;
    assert_eq!(log.status, 200, "{}", log.body);
    assert!(log.body.to_string().contains("dev-open"), "{}", log.body);
    // Password sign-in still works alongside it.
    let _ = env.login("dr.demo").await;
    env.close().await;
}
