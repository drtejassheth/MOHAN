// Phase 5 — patient lists: create, add / remove, where each patient is now, owner-only rename and delete.
mod common;
use common::*;
use serde_json::json;

#[tokio::test(flavor = "multi_thread")]
async fn lists_hold_patients_and_only_owners_change_them() {
    let env = Env::new(vec![]).await;
    let (dr, nurse, front, hk) = (env.login("dr.demo").await, env.login("nurse.demo").await, env.login("front.demo").await, env.login("hk.demo").await);
    let p1 = env.post_idem(&front, "/v1/arrivals", json!({ "givenName": "Usha", "unit": "Med2a", "complaint": "Diabetes" })).await.body;
    let p2 = env.post_idem(&front, "/v1/arrivals", json!({ "givenName": "Vijay", "unit": "Med1a", "complaint": "Chest pain" })).await.body;
    let (a, b) = (p1["patientId"].as_str().unwrap().to_string(), p2["patientId"].as_str().unwrap().to_string());

    let l = env.post(&dr, "/v1/lists", json!({ "name": "Diabetes follow-up", "description": "Review HbA1c in 3 months" })).await;
    assert_eq!(l.status, 201, "{}", l.body);
    let id = l.body["id"].as_str().unwrap().to_string();
    assert_eq!(env.post(&nurse, "/v1/lists", json!({ "name": "diabetes FOLLOW-UP" })).await.code(), "duplicate_list");
    assert_eq!(env.get(&hk, "/v1/lists").await.status, 403);

    for p in [&a, &b] {
        assert_eq!(env.post(&nurse, &format!("/v1/lists/{id}/members"), json!({ "patientId": p })).await.status, 201);
    }
    assert_eq!(env.post(&nurse, &format!("/v1/lists/{id}/members"), json!({ "patientId": a })).await.code(), "already_on_list");
    let d = env.get(&nurse, &format!("/v1/lists/{id}")).await.body;
    let mut where_now: Vec<(String, String)> = d["members"].as_array().unwrap().iter()
        .map(|m| (m["label"].as_str().unwrap().into(), m["unitCode"].as_str().unwrap_or("-").into())).collect();
    where_now.sort();
    assert_eq!(where_now, vec![("Usha".into(), "Med2a".into()), ("Vijay".into(), "Med1a".into())]);
    assert_eq!(d["list"]["mine"], false);
    let all = env.get(&dr, "/v1/lists").await.body;
    assert_eq!((all["lists"][0]["size"].as_i64(), all["lists"][0]["mine"].as_bool()), (Some(2), Some(true)));
    assert_eq!(env.get(&dr, &format!("/v1/patients/{a}")).await.body["lists"][0]["name"], "Diabetes follow-up");

    assert_eq!(env.post(&nurse, &format!("/v1/lists/{id}/members/{b}/remove"), json!({})).await.status, 200);
    assert_eq!(env.get(&nurse, &format!("/v1/lists/{id}")).await.body["members"].as_array().unwrap().len(), 1);
    assert_eq!(env.post(&nurse, &format!("/v1/lists/{id}"), json!({ "name": "Renamed" })).await.status, 403);
    assert_eq!(env.post(&nurse, &format!("/v1/lists/{id}/delete"), json!({})).await.status, 403);
    assert_eq!(env.post(&dr, &format!("/v1/lists/{id}"), json!({ "name": "Diabetes clinic" })).await.status, 200);
    assert_eq!(env.post(&dr, &format!("/v1/lists/{id}/delete"), json!({})).await.status, 200);
    assert!(env.get(&dr, "/v1/lists").await.body["lists"].as_array().unwrap().is_empty());
    assert_eq!(env.get(&dr, &format!("/v1/lists/{id}")).await.status, 404);
    env.close().await;
}
