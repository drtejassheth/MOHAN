// Med1a one-step arrival: one request registers, triages, places, raises tasks and starts the code clock.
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
        for u in ["dr.demo", "nurse.demo", "front.demo", "hk.demo", "mrd.demo"] {
            tok.insert(u, env.login(u).await);
        }
        T { env, tok }
    }
    fn t(&self, u: &str) -> &str {
        &self.tok[u]
    }
    async fn arrive(&self, who: &str, body: Value) -> Res {
        self.env.post_idem(self.t(who), "/v1/ed/arrivals", body).await
    }
    async fn detail(&self, id: &str) -> Value {
        self.env.get(self.t("dr.demo"), &format!("/v1/ed/episodes/{id}")).await.body
    }
    async fn board_count(&self) -> usize {
        self.env.get(self.t("dr.demo"), "/v1/ed/board").await.body["episodes"].as_array().unwrap().len()
    }
}

fn targets(d: &Value) -> Vec<String> {
    let mut v: Vec<String> = d["tasks"].as_array().unwrap().iter().map(|x| x["targetCode"].as_str().unwrap().to_string()).collect();
    v.sort();
    v
}

#[tokio::test(flavor = "multi_thread")]
async fn one_entry_registers_triages_places_and_raises_tasks_exactly_once() {
    let t = T::new().await;
    let before = t.board_count().await;
    let key = idem();
    let body = json!({
        "sexAdmin": "male", "ageYears": 35, "arrivalMode": "ambulance", "presentation": "trauma",
        "complaint": "RTA — two-wheeler vs truck", "weightKg": 68,
        "triage": { "vitals": { "spo2": 96, "sbp": 82, "hr": 124, "rr": 22, "gcs": 14 }, "redFlags": ["pelvic_fracture"] },
    });
    let a = t.env.call(Some(t.t("nurse.demo")), "POST", "/v1/ed/arrivals", Some(body.clone()), &key).await;
    assert_eq!(a.status, 201, "{}", a.body);
    // Nothing was typed about category, area, medico-legal status or who to notify — the server derived them.
    assert_eq!(a.body["triage"]["finalCategory"], "RED");
    assert_eq!((a.body["status"].as_str(), a.body["area"].as_str()), (Some("triaged"), Some("red")));
    assert_eq!((a.body["mlc"].as_bool(), a.body["mlcReason"].as_str()), (Some(true), Some("Road traffic injury")));
    assert!(regex::Regex::new(r"^Unknown male \d{4}$").unwrap().is_match(a.body["alias"].as_str().unwrap()));
    let done: Vec<&str> = a.body["done"].as_array().unwrap().iter().map(|x| x.as_str().unwrap()).collect();
    assert_eq!(done.len(), 5, "{done:?}");
    assert!(done[3].starts_with("Triage RED") && done[3].contains("SBP 82 mmHg (<90)") && done[3].contains("Pelvic fracture"), "{done:?}");

    let ep = a.body["episodeId"].as_str().unwrap().to_string();
    let d = t.detail(&ep).await;
    assert_eq!(d["episode"]["triageCategory"], "RED");
    assert_eq!(d["episode"]["weightKg"], 68.0);
    assert_eq!(d["episode"]["mlcReason"], "Road traffic injury");
    assert_eq!(d["triage"].as_array().unwrap().len(), 1);
    assert_eq!(d["triage"][0]["inputs"]["vitals"]["hr"].as_f64(), Some(124.0));
    // Front office is asked to identify the patient; Medical Records gets the medico-legal review.
    assert_eq!(targets(&d), vec!["Adm1a", "Adm1b"]);
    t.env.relay.run_once().await.unwrap();
    let no = a.body["episodeNo"].as_str().unwrap();
    let mrd = t.env.get(t.t("mrd.demo"), "/v1/tasks?targetCode=Adm1b").await.body["tasks"].as_array().unwrap().clone();
    assert!(mrd.iter().any(|x| x["title"].as_str().unwrap().contains(no)));

    // Sending the same arrival again (double click, retry after a dropped connection) changes nothing.
    let b = t.env.call(Some(t.t("nurse.demo")), "POST", "/v1/ed/arrivals", Some(body), &key).await;
    assert_eq!(b.status, 201);
    assert_eq!(b.body["episodeId"], a.body["episodeId"]);
    assert_eq!(b.headers.get("idempotent-replayed").map(String::as_str), Some("true"));
    assert_eq!(t.board_count().await, before + 1);
    assert_eq!(targets(&t.detail(&ep).await), vec!["Adm1a", "Adm1b"]);
    t.env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn undecidable_triage_registers_nothing_until_a_category_is_chosen() {
    let t = T::new().await;
    let before = t.board_count().await;
    let stable = json!({ "spo2": 98, "sbp": 124, "hr": 88, "rr": 18, "gcs": 15 });
    let base = json!({ "givenName": "Meera", "familyName": "Nair", "sexAdmin": "female", "ageYears": 52, "ageIsEstimate": false,
        "presentation": "medical", "complaint": "Abdominal pain since morning" });
    let mut body = base.clone();
    body["triage"] = json!({ "vitals": stable });
    // The source triage scale is trauma-specific: a stable medical patient needs the clinician's category.
    let r = t.arrive("nurse.demo", body.clone()).await;
    assert_eq!((r.status, r.code()), (422, "triage_category_required"), "{}", r.body);
    assert_eq!(t.board_count().await, before, "a rejected arrival must not leave a half-registered patient");

    body["triage"]["finalCategory"] = json!("YELLOW");
    let ok = t.arrive("nurse.demo", body).await;
    assert_eq!(ok.status, 201, "{}", ok.body);
    assert_eq!((ok.body["area"].as_str(), ok.body["mlc"].as_bool()), (Some("yellow"), Some(false)));
    assert_eq!(ok.body["alias"], Value::Null);
    let d = t.detail(ok.body["episodeId"].as_str().unwrap()).await;
    assert_eq!(d["patient"]["label"], "Meera Nair");
    assert!(targets(&d).is_empty(), "a known, non-medico-legal patient needs no follow-up task");

    // Departing from a computed suggestion still needs a reason, exactly as on the triage screen.
    let mut red = base.clone();
    red["givenName"] = json!("Kiran");
    red["triage"] = json!({ "vitals": { "spo2": 84, "sbp": 124, "hr": 88, "rr": 18, "gcs": 15 }, "finalCategory": "GREEN" });
    let r = t.arrive("nurse.demo", red.clone()).await;
    assert_eq!((r.status, r.code()), (422, "override_reason_required"));
    assert_eq!(t.board_count().await, before + 1);
    t.env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn cardiac_arrest_arrival_starts_the_code_clock_in_resus() {
    let t = T::new().await;
    let r = t.arrive("nurse.demo", json!({ "sexAdmin": "male", "ageYears": 60, "arrivalMode": "ambulance", "presentation": "cardiac_arrest",
        "complaint": "Collapsed at home, CPR in progress", "mlc": false, "triage": {} })).await;
    assert_eq!(r.status, 201, "{}", r.body);
    assert_eq!(r.body["triage"]["finalCategory"], "RED");
    assert_eq!((r.body["status"].as_str(), r.body["area"].as_str()), (Some("in_treatment"), Some("resus")));
    let code = r.body["codeId"].as_str().expect("code started").to_string();
    let c = t.env.get(t.t("nurse.demo"), &format!("/v1/codes/{code}")).await;
    assert_eq!(c.status, 200, "{}", c.body);
    assert_eq!((c.body["session"]["status"].as_str(), c.body["session"]["population"].as_str()), (Some("active"), Some("adult")));
    let d = t.detail(r.body["episodeId"].as_str().unwrap()).await;
    assert_eq!(d["codes"].as_array().unwrap().len(), 1);
    assert_eq!(d["episode"]["mlc"], false, "an explicit 'not medico-legal' is respected");

    // The clock can be declined (e.g. ROSC before arrival).
    let r2 = t.arrive("nurse.demo", json!({ "givenName": "Arun", "sexAdmin": "male", "ageYears": 8, "presentation": "cardiac_arrest",
        "complaint": "ROSC before arrival", "startCode": false })).await;
    assert_eq!(r2.status, 201, "{}", r2.body);
    assert_eq!((r2.body["codeId"].clone(), r2.body["status"].as_str()), (Value::Null, Some("waiting")));
    t.env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn clerks_register_only_and_other_roles_are_refused() {
    let t = T::new().await;
    let base = json!({ "givenName": "Sunil", "sexAdmin": "male", "ageYears": 44, "presentation": "medical", "complaint": "Fever for three days" });
    let ok = t.arrive("front.demo", base.clone()).await;
    assert_eq!(ok.status, 201, "{}", ok.body);
    assert_eq!((ok.body["status"].as_str(), ok.body["area"].as_str(), ok.body["triage"].clone()), (Some("waiting"), Some("triage"), Value::Null));

    // A registration clerk cannot record triage or start a code through the arrival form.
    let mut with_triage = base.clone();
    with_triage["givenName"] = json!("Sunita");
    with_triage["triage"] = json!({ "vitals": { "spo2": 80 } });
    assert_eq!(t.arrive("front.demo", with_triage).await.status, 403);
    let mut with_code = base.clone();
    with_code["startCode"] = json!(true);
    assert_eq!(t.arrive("front.demo", with_code).await.status, 403);
    // A cardiac-arrest arrival typed by a clerk is registered without a code (they cannot run one).
    let ca = t.arrive("front.demo", json!({ "sexAdmin": "female", "presentation": "cardiac_arrest", "complaint": "Collapsed in lobby" })).await;
    assert_eq!((ca.status, ca.body["codeId"].clone()), (201, Value::Null));

    assert_eq!(t.arrive("hk.demo", base.clone()).await.status, 403);
    let mut bad = base.clone();
    bad["weightKg"] = json!(900);
    assert_eq!(t.arrive("nurse.demo", bad).await.status, 400);
    let mut fam = base;
    fam.as_object_mut().unwrap().remove("givenName");
    fam["familyName"] = json!("Rao");
    assert_eq!(t.arrive("nurse.demo", fam).await.status, 400);
    t.env.close().await;
}
