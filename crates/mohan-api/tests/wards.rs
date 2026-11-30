// Phase 4 — wards and beds: ED "admit" → admission request on the ward → admit into a bed (leaving the ED),
// bed swap, notes, discharge frees the bed; bed set-up permissions and rules.
mod common;
use common::*;
use serde_json::{Value, json};

fn bed<'a>(w: &'a Value, label: &str) -> &'a Value {
    w["beds"].as_array().unwrap().iter().find(|b| b["label"] == label).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn ed_admission_flows_to_a_ward_bed_and_out_again() {
    let env = Env::new(vec![]).await;
    let (nurse, dr, front, admin, hk) = (env.login("nurse.demo").await, env.login("dr.demo").await, env.login("front.demo").await,
        env.login("admin.demo").await, env.login("hk.demo").await);
    let r = env.post_idem(&nurse, "/v1/arrivals", json!({ "givenName": "Prakash", "sexAdmin": "male", "ageYears": 66, "unit": "Med1a", "complaint": "Breathlessness" })).await.body;
    let ep = r["episodeId"].as_str().unwrap().to_string();
    let w = env.get(&nurse, "/v1/units/Med3a/ward").await.body;
    assert_eq!((w["summary"]["beds"].as_i64(), w["summary"]["free"].as_i64()), (Some(8), Some(8)));

    // The doctor decides to admit → the ward sees a request (the ED patient stays in the ED until admitted).
    let v = env.get(&dr, &format!("/v1/ed/episodes/{ep}")).await.body["episode"]["version"].as_i64().unwrap();
    let d = env.post(&dr, &format!("/v1/ed/episodes/{ep}/disposition"), json!({ "expectedVersion": v, "disposition": "admit", "note": "COPD exacerbation" })).await;
    assert_eq!(d.status, 200, "{}", d.body);
    let w = env.get(&nurse, "/v1/units/Med3a/ward").await.body;
    let req = &w["requests"][0];
    assert_eq!((req["patientLabel"].as_str(), req["fromUnit"].as_str(), req["note"].as_str()), (Some("Prakash"), Some("Med1a"), Some("COPD exacerbation")));
    let rid = req["id"].as_str().unwrap().to_string();

    // Housekeeping cannot admit; the nurse admits into bed W-03: the ED episode is departed, the bed occupied.
    let w03 = bed(&w, "W-03")["id"].as_str().unwrap().to_string();
    assert_eq!(env.post(&hk, &format!("/v1/admissions/{rid}/admit"), json!({ "expectedVersion": 1, "bedId": w03 })).await.status, 403);
    let a = env.post(&nurse, &format!("/v1/admissions/{rid}/admit"), json!({ "expectedVersion": 1, "bedId": w03 })).await;
    assert_eq!(a.status, 200, "{}", a.body);
    assert_eq!(env.get(&dr, &format!("/v1/ed/episodes/{ep}")).await.body["episode"]["status"], "departed");
    let w = env.get(&nurse, "/v1/units/Med3a/ward").await.body;
    assert_eq!((bed(&w, "W-03")["patientLabel"].as_str(), w["summary"]["free"].as_i64(), w["requests"].as_array().unwrap().len()), (Some("Prakash"), Some(7), 0));
    let visit = bed(&w, "W-03")["visitId"].as_str().unwrap().to_string();

    // A second patient cannot take an occupied bed; Prakash moves to W-05 (bed swap frees W-03).
    let w05 = bed(&w, "W-05")["id"].as_str().unwrap().to_string();
    assert_eq!(env.post(&nurse, &format!("/v1/beds/{w03}/assign"), json!({ "visitId": visit })).await.code(), "bed_occupied");
    assert_eq!(env.post(&nurse, &format!("/v1/beds/{w05}/assign"), json!({ "visitId": visit })).await.status, 200);
    assert_eq!(env.post(&nurse, &format!("/v1/visits/{visit}/notes"), json!({ "text": "SpO2 94% on 2 L oxygen" })).await.status, 201);
    let w = env.get(&nurse, "/v1/units/Med3a/ward").await.body;
    assert!(bed(&w, "W-03")["visitId"].is_null());
    assert_eq!(bed(&w, "W-05")["lastNote"], "SpO2 94% on 2 L oxygen");

    // An occupied bed cannot be retired; set-up is for the administrator only.
    assert_eq!(env.post(&admin, &format!("/v1/beds/{w05}"), json!({ "active": false })).await.code(), "bed_occupied");
    assert_eq!(env.get(&front, "/v1/beds/config").await.status, 403);
    assert_eq!(env.post(&admin, "/v1/beds", json!({ "unitCode": "Med3a", "label": "W-09", "bedType": "icu", "tags": ["Oxygen"], "row": 3, "col": 1 })).await.status, 201);
    assert_eq!(env.post(&admin, "/v1/beds", json!({ "unitCode": "Med3a", "label": "W-09", "bedType": "icu" })).await.code(), "duplicate_bed");
    assert_eq!(env.post(&admin, "/v1/beds", json!({ "unitCode": "Med1a", "label": "ED-1", "bedType": "general" })).await.status, 400);

    // Discharge from the ward frees the bed.
    let vv = env.get(&nurse, "/v1/units/Med3a/patients").await.body["patients"][0]["version"].as_i64().unwrap();
    assert_eq!(env.post(&nurse, &format!("/v1/visits/{visit}/close"), json!({ "expectedVersion": vv, "reason": "Discharged home" })).await.status, 200);
    let w = env.get(&nurse, "/v1/units/Med3a/ward").await.body;
    assert_eq!((w["summary"]["free"].as_i64(), w["summary"]["beds"].as_i64()), (Some(9), Some(9)));
    env.close().await;
}
