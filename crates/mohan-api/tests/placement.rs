// Patient placement: register into any Medical section, see the patient on that section's list, and send them
// on — into, within and out of Emergency — with the ED episode, tasks and audit kept consistent.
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
        for u in ["dr.demo", "nurse.demo", "front.demo", "hk.demo"] {
            tok.insert(u, env.login(u).await);
        }
        T { env, tok }
    }
    fn t(&self, u: &str) -> &str {
        &self.tok[u]
    }
    async fn arrive(&self, who: &str, body: Value) -> Res {
        self.env.post_idem(self.t(who), "/v1/arrivals", body).await
    }
    async fn list(&self, who: &str, unit: &str) -> Res {
        self.env.get(self.t(who), &format!("/v1/units/{unit}/patients")).await
    }
    async fn send(&self, who: &str, visit: &str, to: &str, version: i64) -> Res {
        self.env.post(self.t(who), &format!("/v1/visits/{visit}/move"), json!({ "to": to, "expectedVersion": version, "reason": "test" })).await
    }
    async fn version(&self, unit: &str, visit: &str) -> i64 {
        let l = self.list("dr.demo", unit).await;
        l.body["patients"].as_array().unwrap().iter().find(|p| p["id"] == visit).expect("patient on list")["version"].as_i64().unwrap()
    }
    async fn board(&self, unit: &str) -> Vec<Value> {
        self.env.get(self.t("dr.demo"), &format!("/v1/ed/board?unit={unit}")).await.body["episodes"].as_array().unwrap().clone()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn registers_into_a_non_emergency_section_without_an_ed_episode() {
    let t = T::new().await;
    let r = t.arrive("front.demo", json!({ "givenName": "Lata", "sexAdmin": "female", "ageYears": 47, "unit": "Med2a", "complaint": "Follow-up for diabetes" })).await;
    assert_eq!(r.status, 201, "{}", r.body);
    assert_eq!((r.body["unit"].as_str(), r.body["episodeId"].clone()), (Some("Med2a"), Value::Null));
    assert!(r.body["done"].as_array().unwrap().iter().any(|d| d == "Added to OPD"), "{}", r.body);
    // Front office registers but does not work in OPD; the doctor does and sees the patient there.
    assert_eq!(t.list("front.demo", "Med2a").await.status, 403);
    let l = t.list("dr.demo", "Med2a").await;
    let pts = l.body["patients"].as_array().unwrap();
    assert_eq!(pts.len(), 1);
    assert_eq!((pts[0]["patientLabel"].as_str(), pts[0]["reason"].as_str()), (Some("Lata"), Some("Follow-up for diabetes")));
    assert!(t.board("Med1a").await.is_empty(), "no emergency episode for an OPD patient");
    // Emergency-only parts are refused outside Emergency; unknown sections are refused.
    let bad = t.arrive("nurse.demo", json!({ "givenName": "X", "unit": "Med2b", "complaint": "Fitness exam", "triage": { "vitals": { "spo2": 99 } } })).await;
    assert_eq!(bad.status, 400);
    assert_eq!(t.arrive("nurse.demo", json!({ "givenName": "X", "unit": "Adm1a", "complaint": "Fitness exam" })).await.status, 400);
    t.env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn sending_into_within_and_out_of_emergency_keeps_the_episode_consistent() {
    let t = T::new().await;
    let r = t.arrive("front.demo", json!({ "givenName": "Ravi", "sexAdmin": "male", "ageYears": 52, "unit": "Med2a", "complaint": "Fell at home, hip pain" })).await;
    let visit = r.body["visitId"].as_str().unwrap().to_string();

    // OPD → Trauma: an emergency episode is opened with the trauma presentation, and Trauma is told.
    let m = t.send("dr.demo", &visit, "Med1b", 1).await;
    assert_eq!(m.status, 200, "{}", m.body);
    let ep = m.body["edEpisodeId"].as_str().unwrap().to_string();
    let trauma = t.board("Med1b").await;
    assert_eq!(trauma.len(), 1);
    assert_eq!((trauma[0]["presentation"].as_str(), trauma[0]["unitCode"].as_str()), (Some("trauma"), Some("Med1b")));
    assert!(t.list("dr.demo", "Med2a").await.body["patients"].as_array().unwrap().is_empty());
    let tasks = t.env.get(t.t("dr.demo"), "/v1/tasks?targetCode=Med1b").await.body["tasks"].as_array().unwrap().clone();
    assert!(tasks.iter().any(|x| x["title"].as_str().unwrap().starts_with("Patient sent to you: Ravi")), "{tasks:?}");

    // Trauma → ED board (within Emergency): the presentation follows the section.
    let v = t.version("Med1b", &visit).await;
    assert_eq!(t.send("nurse.demo", &visit, "Med1a", v).await.status, 200);
    let d = t.env.get(t.t("dr.demo"), &format!("/v1/ed/episodes/{ep}")).await.body;
    assert_eq!((d["episode"]["presentation"].as_str(), d["visit"]["unitCode"].as_str()), (Some("medical"), Some("Med1a")));

    // ED → Wards: only after the doctor's disposition; the move is the departure (bay cleaning requested).
    let v = t.version("Med1a", &visit).await;
    let early = t.send("nurse.demo", &visit, "Med3a", v).await;
    assert_eq!((early.status, early.code()), (422, "disposition_required"));
    let ev = d["episode"]["version"].as_i64().unwrap();
    assert_eq!(t.env.post(t.t("dr.demo"), &format!("/v1/ed/episodes/{ep}/disposition"), json!({ "expectedVersion": ev, "disposition": "admit", "note": "Admit for observation" })).await.status, 200);
    let out = t.send("nurse.demo", &visit, "Med3a", v).await;
    assert_eq!(out.status, 200, "{}", out.body);
    let d = t.env.get(t.t("dr.demo"), &format!("/v1/ed/episodes/{ep}")).await.body;
    assert_eq!(d["episode"]["status"], "departed");
    assert!(d["tasks"].as_array().unwrap().iter().any(|x| x["targetCode"] == "Mnt3a"));
    assert_eq!(t.list("nurse.demo", "Med3a").await.body["patients"].as_array().unwrap().len(), 1);
    assert!(t.board("Med1a").await.is_empty());

    // The patient leaves from the ward.
    let v = t.version("Med3a", &visit).await;
    let stale = t.env.post(t.t("nurse.demo"), &format!("/v1/visits/{visit}/close"), json!({ "expectedVersion": v - 1, "reason": "Discharged home" })).await;
    assert_eq!(stale.code(), "version_conflict");
    assert_eq!(t.env.post(t.t("nurse.demo"), &format!("/v1/visits/{visit}/close"), json!({ "expectedVersion": v, "reason": "Discharged home" })).await.status, 200);
    assert!(t.list("nurse.demo", "Med3a").await.body["patients"].as_array().unwrap().is_empty());
    t.env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn emergency_arrivals_are_placed_and_leave_through_departure() {
    let t = T::new().await;
    let r = t.arrive("nurse.demo", json!({ "sexAdmin": "male", "ageYears": 30, "unit": "Med1c", "complaint": "Kitchen flame burn, both hands" })).await;
    assert_eq!(r.status, 201, "{}", r.body);
    assert_eq!(r.body["unit"], "Med1c");
    let ep = r.body["episodeId"].as_str().unwrap().to_string();
    let burns = t.board("Med1c").await;
    assert_eq!((burns.len(), burns[0]["presentation"].as_str()), (1, Some("burn")));
    assert_eq!(t.board("Med1a").await.len(), 1, "the ED board shows the whole department");
    // Older clients still send a presentation instead of a section.
    let old = t.arrive("nurse.demo", json!({ "givenName": "Asha", "presentation": "trauma", "complaint": "RTA" })).await;
    assert_eq!(old.body["unit"], "Med1b");

    // Emergency patients cannot simply be closed; a housekeeper cannot send patients anywhere.
    let visit = r.body["visitId"].as_str().unwrap().to_string();
    assert_eq!(t.env.post(t.t("nurse.demo"), &format!("/v1/visits/{visit}/close"), json!({ "expectedVersion": 1, "reason": "Gone" })).await.code(), "use_disposition");
    assert_eq!(t.send("hk.demo", &visit, "Med3a", 1).await.status, 403);

    // Disposition + Departed closes the placement.
    let d = t.env.get(t.t("dr.demo"), &format!("/v1/ed/episodes/{ep}")).await.body;
    let ev = d["episode"]["version"].as_i64().unwrap();
    let dis = t.env.post(t.t("dr.demo"), &format!("/v1/ed/episodes/{ep}/disposition"), json!({ "expectedVersion": ev, "disposition": "discharge", "note": "Dressed, review in OPD" })).await;
    let v2 = dis.body["version"].clone();
    assert_eq!(t.env.post(t.t("nurse.demo"), &format!("/v1/ed/episodes/{ep}/depart"), json!({ "expectedVersion": v2 })).await.status, 200);
    let d = t.env.get(t.t("dr.demo"), &format!("/v1/ed/episodes/{ep}")).await.body;
    assert_eq!(d["visit"]["status"], "closed");
    assert!(t.board("Med1c").await.is_empty());
    t.env.close().await;
}
