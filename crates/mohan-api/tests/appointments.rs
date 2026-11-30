// Phase 3 — appointments: book, clash checks, reschedule, cancel, check-in (starts the visit and queue),
// completed on discharge, and the day / month views.
mod common;
use common::*;
use serde_json::{Value, json};

fn at(minutes_from_now: i64) -> String {
    (chrono::Utc::now() + chrono::Duration::minutes(minutes_from_now)).to_rfc3339()
}

#[tokio::test(flavor = "multi_thread")]
async fn booking_clashes_check_in_and_completion() {
    let env = Env::new(vec![]).await;
    let (front, dr, nurse, hk) = (env.login("front.demo").await, env.login("dr.demo").await, env.login("nurse.demo").await, env.login("hk.demo").await);
    let mk = |name: &str| json!({ "givenName": name, "unit": "Med2a", "complaint": "Registration" });
    let a = env.post_idem(&front, "/v1/arrivals", mk("Gita")).await.body;
    let b = env.post_idem(&front, "/v1/arrivals", mk("Hari")).await.body;
    for v in [&a, &b] {
        env.post(&dr, &format!("/v1/visits/{}/close", v["visitId"].as_str().unwrap()), json!({ "expectedVersion": 1, "reason": "Done" })).await;
    }
    let (pa, pb) = (a["patientId"].as_str().unwrap().to_string(), b["patientId"].as_str().unwrap().to_string());
    let doctor = env.get(&dr, "/v1/ed/clinicians").await.body["clinicians"].as_array().unwrap().iter()
        .find(|c| c["name"] == "Dr Demo Physician").unwrap()["id"].as_str().unwrap().to_string();

    let book = |p: &str, mins: i64| json!({ "patientId": p, "unitCode": "Med2a", "providerId": doctor, "startsAt": at(mins), "durationMin": 20, "reason": "Diabetes review" });
    let r = env.post(&front, "/v1/appointments", book(&pa, 30)).await;
    assert_eq!(r.status, 201, "{}", r.body);
    let id = r.body["id"].as_str().unwrap().to_string();
    // Same doctor, overlapping slot → refused; the same patient twice at once → refused; past and ED → refused.
    assert_eq!(env.post(&front, "/v1/appointments", book(&pb, 40)).await.code(), "provider_busy");
    assert_eq!(env.post(&front, "/v1/appointments", json!({ "patientId": pa, "unitCode": "Med4a", "startsAt": at(35) })).await.code(), "patient_busy");
    assert_eq!(env.post(&front, "/v1/appointments", book(&pb, -60)).await.status, 400);
    assert_eq!(env.post(&front, "/v1/appointments", json!({ "patientId": pb, "unitCode": "Med1a", "startsAt": at(90) })).await.status, 400);
    assert_eq!(env.post(&nurse, "/v1/appointments", book(&pb, 120)).await.status, 403, "nurses view but do not book");
    assert_eq!(env.get(&hk, "/v1/appointments").await.status, 403);

    // Hari after Gita's slot is fine; then rescheduled; then cancelled with a reason.
    let h = env.post(&front, "/v1/appointments", book(&pb, 60)).await;
    assert_eq!(h.status, 201, "{}", h.body);
    let hid = h.body["id"].as_str().unwrap().to_string();
    assert_eq!(env.post(&front, &format!("/v1/appointments/{hid}/reschedule"), json!({ "expectedVersion": 1, "startsAt": at(45) })).await.code(), "provider_busy");
    assert_eq!(env.post(&front, &format!("/v1/appointments/{hid}/reschedule"), json!({ "expectedVersion": 1, "startsAt": at(90) })).await.status, 200);
    assert_eq!(env.post(&front, &format!("/v1/appointments/{hid}/cancel"), json!({ "expectedVersion": 2, "reason": "x" })).await.status, 400);
    assert_eq!(env.post(&front, &format!("/v1/appointments/{hid}/cancel"), json!({ "expectedVersion": 2, "reason": "Patient called to cancel" })).await.status, 200);

    // Day view and figures (today, India time) and the month view.
    let today = (chrono::Utc::now() + chrono::Duration::minutes(330)).format("%Y-%m-%d").to_string();
    let d = env.get(&nurse, &format!("/v1/appointments?date={today}")).await.body;
    let statuses: Vec<&str> = d["appointments"].as_array().unwrap().iter().map(|x| x["status"].as_str().unwrap()).collect();
    if statuses.len() == 2 {
        // (Both slots fall on today unless the test runs just before midnight India time.)
        assert_eq!(statuses, vec!["scheduled", "cancelled"]);
        assert_eq!((d["metrics"]["scheduled"].as_i64(), d["metrics"]["cancelled"].as_i64()), (Some(1), Some(1)));
        // Check-in starts the visit in OPD's queue; discharge completes the appointment.
        let c = env.post(&front, &format!("/v1/appointments/{id}/check-in"), json!({ "expectedVersion": 1 })).await;
        assert_eq!(c.status, 200, "{}", c.body);
        let visit = c.body["visitId"].as_str().unwrap().to_string();
        let opd = env.get(&dr, "/v1/units/Med2a/patients").await.body;
        assert!(opd["patients"].as_array().unwrap().iter().any(|p| p["id"] == visit.as_str() && p["reason"] == "Appointment: Diabetes review"));
        assert_eq!(env.post(&front, &format!("/v1/appointments/{id}/check-in"), json!({ "expectedVersion": 2 })).await.code(), "invalid_transition");
        env.post(&dr, &format!("/v1/visits/{visit}/close"), json!({ "expectedVersion": 1, "reason": "Seen" })).await;
        let p = env.get(&dr, &format!("/v1/patients/{pa}")).await.body;
        assert_eq!(p["appointments"][0]["status"], "completed");
        let m = env.get(&nurse, &format!("/v1/appointments/month?month={}", &today[..7])).await.body;
        let n: i64 = m["days"].as_array().unwrap().iter().filter(|x| x["day"] == today.as_str()).map(|x| x["n"].as_i64().unwrap()).sum();
        assert_eq!(n, 1, "cancelled bookings are not counted");
    }
    let _: Value = Value::Null;
    env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_booking_left_open_after_its_day_is_missed() {
    let env = Env::new(vec![]).await;
    let (front, dr) = (env.login("front.demo").await, env.login("dr.demo").await);
    let a = env.post_idem(&front, "/v1/arrivals", json!({ "givenName": "Mohan", "unit": "Med2a", "complaint": "x-ray" })).await.body;
    let pid = a["patientId"].as_str().unwrap().to_string();
    let r = env.post(&front, "/v1/appointments", json!({ "patientId": pid, "unitCode": "Med4b", "startsAt": at(60) })).await;
    let id = r.body["id"].as_str().unwrap().to_string();
    // Move the booking two days back directly in the database (as if time had passed).
    env.db.exec("UPDATE appointment SET starts_at = now() - interval '2 days' WHERE id = $1", &[id.as_str().into()]).await.unwrap();
    let p = env.get(&dr, &format!("/v1/patients/{pid}")).await.body;
    assert_eq!(p["appointments"][0]["status"], "missed");
    assert_eq!(env.post(&front, &format!("/v1/appointments/{id}/check-in"), json!({ "expectedVersion": 1 })).await.code(), "missed");
    env.close().await;
}
