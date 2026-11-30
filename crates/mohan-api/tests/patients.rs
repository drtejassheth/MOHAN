// Adm1a patients: search, the patient record, editing details / confirming identity, returning patients and
// the active-visits list (features modelled on OpenMRS patient management).
mod common;
use common::*;
use serde_json::{Value, json};

struct T {
    env: Env,
    tok: std::collections::HashMap<&'static str, String>,
}

impl T {
    async fn new() -> T {
        let env = Env::new(vec![]).await;
        let mut tok = std::collections::HashMap::new();
        for u in ["dr.demo", "nurse.demo", "front.demo", "hk.demo", "auditor.demo"] {
            tok.insert(u, env.login(u).await);
        }
        T { env, tok }
    }
    fn t(&self, u: &str) -> &str {
        &self.tok[u]
    }
    async fn search(&self, who: &str, q: &str) -> Res {
        self.env.get(self.t(who), &format!("/v1/patients?q={}", urlencode(q))).await
    }
    async fn arrive(&self, body: Value) -> Res {
        self.env.post_idem(self.t("front.demo"), "/v1/arrivals", body).await
    }
}

fn urlencode(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

fn full_details(version: i64) -> Value {
    json!({
        "expectedVersion": version, "givenName": "Suresh", "familyName": "Kumar", "sexAdmin": "male", "birthDate": "1981-04-12",
        "phone": "98450 12345", "addressLine": "12, MG Road", "cityVillage": "Mysuru", "district": "Mysuru", "state": "Karnataka",
        "pinCode": "570001", "abhaNumber": "91-1234-5678-9012", "kinName": "Meena Kumar", "kinRelation": "Wife", "kinPhone": "98450 54321",
        "verified": true,
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn search_finds_patients_and_details_can_be_completed() {
    let t = T::new().await;
    let r = t.arrive(json!({ "sexAdmin": "male", "ageYears": 40, "unit": "Med1a", "complaint": "Found collapsed at bus stand" })).await;
    assert_eq!(r.status, 201, "{}", r.body);
    let (pid, uhid, alias) = (r.body["patientId"].as_str().unwrap().to_string(), r.body["uhid"].as_str().unwrap().to_string(), r.body["alias"].as_str().unwrap().to_string());

    // Found by alias and by UHID, with where the patient is now; too-short searches return nothing.
    for q in [alias.as_str(), uhid.as_str()] {
        let s = t.search("front.demo", q).await;
        let hits = s.body["patients"].as_array().unwrap();
        assert_eq!(hits.len(), 1, "{q}: {}", s.body);
        assert_eq!((hits[0]["id"].as_str(), hits[0]["unitCode"].as_str()), (Some(pid.as_str()), Some("Med1a")));
    }
    assert!(t.search("front.demo", "a").await.body["patients"].as_array().unwrap().is_empty());
    assert_eq!(t.search("hk.demo", &uhid).await.status, 403);

    // The front office completes the details and confirms the identity; a nurse may view but not edit.
    assert_eq!(t.env.post(t.t("nurse.demo"), &format!("/v1/patients/{pid}"), full_details(1)).await.status, 403);
    let e = t.env.post(t.t("front.demo"), &format!("/v1/patients/{pid}"), full_details(1)).await;
    assert_eq!(e.status, 200, "{}", e.body);
    assert_eq!(e.body["provisional"], false);
    let d = t.env.get(t.t("nurse.demo"), &format!("/v1/patients/{pid}")).await.body;
    let p = &d["patient"];
    assert_eq!((p["givenName"].as_str(), p["abhaNumber"].as_str(), p["pinCode"].as_str()), (Some("Suresh"), Some("91123456789012"), Some("570001")));
    assert_eq!((p["provisional"].as_bool(), p["ageIsEstimate"].as_bool()), (Some(false), Some(false)));
    assert!(p["ageYears"].as_f64().unwrap() >= 45.0);
    assert_eq!(p["verifiedBy"], "Demo Front Office");
    assert_eq!(d["visits"][0]["unitCode"], "Med1a");
    // Now found by name, by part of the phone number and by ABHA number.
    for q in ["suresh kumar", "kumar suresh", "50 12345", "9112345678"] {
        assert_eq!(t.search("dr.demo", q).await.body["patients"].as_array().unwrap().len(), 1, "{q}");
    }
    // A stale edit is refused; the audit log records which fields changed, never their values.
    assert_eq!(t.env.post(t.t("front.demo"), &format!("/v1/patients/{pid}"), full_details(1)).await.code(), "version_conflict");
    let log = t.env.get(t.t("auditor.demo"), "/v1/audit?action=patient.edit").await.body.to_string();
    assert!(log.contains("identityConfirmed") && log.contains("nextOfKin") && !log.contains("Suresh") && !log.contains("570001"), "{log}");
    let searches = t.env.get(t.t("auditor.demo"), "/v1/audit?action=patient.search").await.body.to_string();
    assert!(!searches.contains("suresh") && searches.contains("queryLength"));
    t.env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn invalid_details_and_duplicate_abha_numbers_are_refused() {
    let t = T::new().await;
    let a = t.arrive(json!({ "givenName": "Anil", "sexAdmin": "male", "unit": "Med2a", "complaint": "Cough" })).await.body;
    let b = t.arrive(json!({ "givenName": "Anita", "sexAdmin": "female", "unit": "Med2a", "complaint": "Fever" })).await.body;
    let (pa, pb) = (a["patientId"].as_str().unwrap(), b["patientId"].as_str().unwrap());
    let mut bad = full_details(1);
    bad["pinCode"] = json!("057001");
    assert_eq!(t.env.post(t.t("front.demo"), &format!("/v1/patients/{pa}"), bad).await.status, 400);
    let mut bad = full_details(1);
    bad["abhaNumber"] = json!("1234");
    assert_eq!(t.env.post(t.t("front.demo"), &format!("/v1/patients/{pa}"), bad).await.status, 400);
    let mut bad = full_details(1);
    bad["birthDate"] = json!("2999-01-01");
    assert_eq!(t.env.post(t.t("front.demo"), &format!("/v1/patients/{pa}"), bad).await.status, 400);
    assert_eq!(t.env.post(t.t("front.demo"), &format!("/v1/patients/{pa}"), full_details(1)).await.status, 200);
    let dup = t.env.post(t.t("front.demo"), &format!("/v1/patients/{pb}"), full_details(1)).await;
    assert_eq!(dup.code(), "duplicate_patient", "{}", dup.body);
    t.env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn returning_patients_are_not_registered_twice_and_active_visits_lists_everyone() {
    let t = T::new().await;
    let first = t.arrive(json!({ "givenName": "Kavita", "sexAdmin": "female", "ageYears": 34, "phone": "9000011111", "unit": "Med2a", "complaint": "Diabetes review" })).await.body;
    let pid = first["patientId"].as_str().unwrap().to_string();
    let other = t.arrive(json!({ "sexAdmin": "male", "unit": "Med1a", "complaint": "Chest pain" })).await.body;

    let av = t.env.get(t.t("nurse.demo"), "/v1/visits/active").await;
    let units: Vec<&str> = av.body["visits"].as_array().unwrap().iter().map(|v| v["unitCode"].as_str().unwrap()).collect();
    assert_eq!(units, vec!["Med1a", "Med2a"]);
    assert_eq!(t.env.get(t.t("hk.demo"), "/v1/visits/active").await.status, 403);

    // Still in OPD: a second arrival for her is refused, pointing to where she is.
    let again = t.arrive(json!({ "patientId": pid, "unit": "Med2b", "complaint": "Fitness certificate" })).await;
    assert_eq!(again.code(), "already_here", "{}", again.body);
    assert!(again.body["error"]["message"].as_str().unwrap().contains("OPD"));

    // After discharge she returns: the new visit is hers, no new UHID, no "identify" task.
    let visit = first["visitId"].as_str().unwrap();
    assert_eq!(t.env.post(t.t("dr.demo"), &format!("/v1/visits/{visit}/close"), json!({ "expectedVersion": 1, "reason": "Discharged" })).await.status, 200);
    let back = t.arrive(json!({ "patientId": pid, "unit": "Med1b", "complaint": "Fell from stairs" })).await;
    assert_eq!(back.status, 201, "{}", back.body);
    assert_eq!((back.body["patientId"].as_str(), back.body["uhid"].clone()), (Some(pid.as_str()), first["uhid"].clone()));
    assert!(back.body["done"][0].as_str().unwrap().starts_with("Returning patient Kavita"), "{}", back.body);
    let d = t.env.get(t.t("dr.demo"), &format!("/v1/patients/{pid}")).await.body;
    let visits: Vec<(&str, &str)> = d["visits"].as_array().unwrap().iter().map(|v| (v["unitCode"].as_str().unwrap(), v["status"].as_str().unwrap())).collect();
    assert_eq!(visits, vec![("Med1b", "active"), ("Med2a", "closed")]);
    assert_eq!(d["episodes"].as_array().unwrap().len(), 1);
    let _ = other;
    t.env.close().await;
}
