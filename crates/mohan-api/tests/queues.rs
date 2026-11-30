// Phase 2 — service queues: tokens, priority order, calling to a room, figures and the waiting-room screen.
mod common;
use common::*;
use serde_json::{Value, json};

#[tokio::test(flavor = "multi_thread")]
async fn opd_queue_orders_calls_and_counts() {
    let env = Env::new(vec![]).await;
    let (front, dr, hk) = (env.login("front.demo").await, env.login("dr.demo").await, env.login("hk.demo").await);
    let mut visits = vec![];
    for (name, complaint) in [("Arun", "Cough"), ("Bina", "Fever"), ("Chitra", "Back pain")] {
        let r = env.post_idem(&front, "/v1/arrivals", json!({ "givenName": name, "unit": "Med2a", "complaint": complaint })).await;
        assert_eq!(r.status, 201, "{}", r.body);
        visits.push(r.body["visitId"].as_str().unwrap().to_string());
    }
    let list = |b: &Value| b["patients"].as_array().unwrap().iter().map(|p| (p["patientLabel"].as_str().unwrap().to_string(), p["token"].as_i64().unwrap())).collect::<Vec<_>>();
    let l = env.get(&dr, "/v1/units/Med2a/patients").await.body;
    assert_eq!(list(&l), vec![("Arun".into(), 1), ("Bina".into(), 2), ("Chitra".into(), 3)], "tokens in arrival order");
    assert_eq!(l["metrics"]["waiting"], 3);

    // Chitra becomes urgent and moves to the front of those waiting.
    let q = |v: &str| format!("/v1/visits/{v}/queue");
    assert_eq!(env.post(&dr, &q(&visits[2]), json!({ "expectedVersion": 1, "action": "priority", "priority": "urgent" })).await.status, 200);
    let l = env.get(&dr, "/v1/units/Med2a/patients").await.body;
    assert_eq!(list(&l)[0].0, "Chitra");

    // Calling needs a room; then the patient is in service, shown first, and counted as seen today.
    assert_eq!(env.post(&dr, &q(&visits[0]), json!({ "expectedVersion": 1, "action": "call" })).await.status, 400);
    assert_eq!(env.post(&hk, &q(&visits[0]), json!({ "expectedVersion": 1, "action": "call", "room": "Room 2" })).await.status, 403);
    let c = env.post(&dr, &q(&visits[0]), json!({ "expectedVersion": 1, "action": "call", "room": "Room 2" })).await;
    assert_eq!(c.status, 200, "{}", c.body);
    let l = env.get(&dr, "/v1/units/Med2a/patients").await.body;
    assert_eq!((l["patients"][0]["patientLabel"].as_str(), l["patients"][0]["queueStatus"].as_str(), l["patients"][0]["room"].as_str()), (Some("Arun"), Some("in_service"), Some("Room 2")));
    assert_eq!((l["metrics"]["waiting"].as_i64(), l["metrics"]["inService"].as_i64(), l["metrics"]["seenToday"].as_i64()), (Some(2), Some(1), Some(1)));

    // The waiting-room screen shows token and room only — no names.
    let s = env.get(&dr, "/v1/units/Med2a/screen").await.body;
    assert_eq!((s["called"][0]["token"].as_i64(), s["called"][0]["room"].as_str()), (Some(1), Some("Room 2")));
    assert_eq!(s["waiting"].as_array().unwrap().len(), 2);
    assert!(!s.to_string().contains("Arun"));

    // Sent on to another section: a new token there, waiting again.
    let m = env.post(&dr, &format!("/v1/visits/{}/move", visits[0]), json!({ "to": "Med4a", "expectedVersion": 2 })).await;
    assert_eq!(m.status, 200, "{}", m.body);
    let lab = env.get(&env.login("master.demo").await, "/v1/units/Med4a/patients").await.body;
    assert_eq!((lab["patients"][0]["token"].as_i64(), lab["patients"][0]["queueStatus"].as_str()), (Some(1), Some("waiting")));
    env.close().await;
}
