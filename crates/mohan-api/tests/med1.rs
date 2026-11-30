// Medical ring Med1a–d + Edu3d governance: end-to-end API behaviour against an embedded PostgreSQL.
mod common;
use common::*;
use serde_json::{Value, json};

fn stable() -> Value {
    json!({ "spo2": 98, "sbp": 124, "hr": 88, "rr": 18, "gcs": 15 })
}
fn with(mut v: Value, k: &str, x: Value) -> Value {
    v[k] = x;
    v
}
fn iso_ago(ms: i64) -> String {
    (chrono::Utc::now() - chrono::Duration::milliseconds(ms)).to_rfc3339()
}

struct T {
    env: Env,
    tok: std::collections::HashMap<&'static str, String>,
}

impl T {
    async fn new() -> T {
        let env = Env::new(vec![]).await;
        let mut tok = std::collections::HashMap::new();
        for u in ["dr.demo", "dr2.demo", "nurse.demo", "front.demo", "hk.demo", "cmo.demo", "bb.demo", "mrd.demo"] {
            tok.insert(u, env.login(u).await);
        }
        T { env, tok }
    }
    fn t(&self, u: &str) -> &str {
        &self.tok[u]
    }
    async fn register(&self, extra: Value) -> Value {
        let mut body = json!({ "known": false, "sexAdmin": "male", "ageYears": 35, "arrivalMode": "ambulance", "presentation": "trauma", "complaint": "Road traffic injury" });
        for (k, v) in extra.as_object().unwrap() {
            body[k] = v.clone();
        }
        let r = self.env.post_idem(self.t("nurse.demo"), "/v1/ed/episodes", body).await;
        assert_eq!(r.status, 201, "{}", r.body);
        r.body
    }
    async fn detail(&self, id: &str) -> Value {
        self.env.get(self.t("dr.demo"), &format!("/v1/ed/episodes/{id}")).await.body
    }
    async fn tasks_for(&self, who: &str, code: &str) -> Vec<Value> {
        self.env.get(self.t(who), &format!("/v1/tasks?targetCode={code}")).await.body["tasks"].as_array().unwrap().clone()
    }
    async fn post(&self, who: &str, url: &str, body: Value) -> Res {
        self.env.post(self.t(who), url, body).await
    }
}

fn id(v: &Value) -> String {
    v["episodeId"].as_str().unwrap().to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn registers_unknown_patient_with_alias_and_idempotent_replay() {
    let t = T::new().await;
    let key = idem();
    let body = json!({ "known": false, "sexAdmin": "female", "ageYears": 40, "arrivalMode": "police", "presentation": "medical", "complaint": "Found unresponsive" });
    let a = t.env.call(Some(t.t("front.demo")), "POST", "/v1/ed/episodes", Some(body.clone()), &key).await;
    let b = t.env.call(Some(t.t("front.demo")), "POST", "/v1/ed/episodes", Some(body), &key).await;
    assert_eq!(a.status, 201);
    assert!(regex::Regex::new(r"^Unknown female \d{4}$").unwrap().is_match(a.body["alias"].as_str().unwrap()));
    assert!(regex::Regex::new(r"^FAC-01-\d{2}-\d{6}-\d$").unwrap().is_match(a.body["uhid"].as_str().unwrap()));
    assert_eq!(mohan_core::records::uhid_check(a.body["uhid"].as_str().unwrap()), Some(true));
    assert_eq!(b.body["episodeId"], a.body["episodeId"]);
    let d = t.detail(&id(&a.body)).await;
    assert_eq!(d["patient"]["nameKnown"], false);
    assert_eq!(d["patient"]["provisional"], true);
    assert_eq!(d["patient"]["label"], a.body["alias"]);
    assert_eq!(d["episode"]["status"], "waiting");
    t.env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn name_rules_for_known_and_unknown_and_housekeeping_cannot_register() {
    let t = T::new().await;
    let n = t.t("nurse.demo");
    assert_eq!(t.env.post_idem(n, "/v1/ed/episodes", json!({ "known": true, "sexAdmin": "male", "arrivalMode": "walk_in", "presentation": "medical", "complaint": "Chest pain" })).await.status, 400);
    assert_eq!(t.env.post_idem(n, "/v1/ed/episodes", json!({ "known": false, "givenName": "X", "sexAdmin": "male", "arrivalMode": "walk_in", "presentation": "medical", "complaint": "Chest pain" })).await.status, 400);
    assert_eq!(t.env.post_idem(t.t("hk.demo"), "/v1/ed/episodes", json!({ "known": false, "sexAdmin": "male", "arrivalMode": "walk_in", "presentation": "medical", "complaint": "x pain" })).await.status, 403);
    t.env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn mlc_registration_opens_an_open_adm1b_task() {
    let t = T::new().await;
    let ep = t.register(json!({ "mlc": true })).await;
    t.env.relay.run_once().await.unwrap();
    let no = ep["episodeNo"].as_str().unwrap();
    let task = t.tasks_for("mrd.demo", "Adm1b").await.into_iter().find(|x| x["title"].as_str().unwrap().contains(no)).unwrap();
    assert_eq!((task["status"].as_str(), task["priority"].as_str()), (Some("requested"), Some("urgent")));
    t.env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn triage_red_requires_override_reason_and_moves_to_red_area() {
    let t = T::new().await;
    let ep = id(&t.register(json!({})).await);
    let url = format!("/v1/ed/episodes/{ep}/triage");
    let under = t.post("nurse.demo", &url, json!({ "vitals": with(stable(), "sbp", json!(82)), "redFlags": [], "needsObservation": false, "finalCategory": "YELLOW" })).await;
    assert_eq!(under.status, 422);
    assert_eq!(under.code(), "override_reason_required");
    let ok = t.post("nurse.demo", &url, json!({ "vitals": with(stable(), "sbp", json!(82)), "redFlags": ["pelvic_fracture"], "needsObservation": false, "finalCategory": "RED" })).await;
    assert_eq!(ok.status, 201, "{}", ok.body);
    let reasons: Vec<&str> = ok.body["suggestion"]["reasons"].as_array().unwrap().iter().map(|r| r.as_str().unwrap()).collect();
    assert!(reasons.contains(&"SBP 82 mmHg (<90)") && reasons.contains(&"Pelvic fracture"), "{reasons:?}");
    assert_eq!(ok.body["contentStatus"], "in_review");
    let d = t.detail(&ep).await;
    assert_eq!((d["episode"]["status"].as_str(), d["episode"]["area"].as_str(), d["episode"]["triageCategory"].as_str()), (Some("triaged"), Some("red"), Some("RED")));
    let moves: Vec<String> = d["movements"].as_array().unwrap().iter().map(|m| format!("{}:{}", m["field"].as_str().unwrap(), m["to"].as_str().unwrap())).collect();
    assert_eq!(moves, vec!["status:triaged", "area:red"]);
    t.env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn medical_patients_are_not_auto_triaged_and_history_is_kept() {
    let t = T::new().await;
    let ep = id(&t.register(json!({ "presentation": "medical", "complaint": "Abdominal pain" })).await);
    let url = format!("/v1/ed/episodes/{ep}/triage");
    let r1 = t.post("nurse.demo", &url, json!({ "vitals": { "spo2": 97, "hr": 90 }, "redFlags": [], "needsObservation": null, "finalCategory": "YELLOW" })).await;
    assert_eq!(r1.body["suggestion"]["suggested"], Value::Null);
    assert_eq!(r1.body["suggestion"]["status"], "incomplete");
    assert_eq!(r1.body["suggestion"]["missing"], json!(["Systolic BP", "Respiratory rate", "GCS"]));
    t.post("nurse.demo", &url, json!({ "vitals": with(stable(), "hr", json!(128)), "redFlags": [], "needsObservation": null, "finalCategory": "RED" })).await;
    let d = t.detail(&ep).await;
    let cats: Vec<&str> = d["triage"].as_array().unwrap().iter().map(|x| x["finalCategory"].as_str().unwrap()).collect();
    assert_eq!(cats, vec!["RED", "YELLOW"]);
    assert_eq!(d["episode"]["area"], "red");
    t.env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn front_office_cannot_triage_and_board_lists_red_first() {
    let t = T::new().await;
    let red = id(&t.register(json!({})).await);
    t.post("nurse.demo", &format!("/v1/ed/episodes/{red}/triage"), json!({ "vitals": with(stable(), "sbp", json!(80)), "redFlags": [], "needsObservation": false, "finalCategory": "RED" })).await;
    let ep = id(&t.register(json!({})).await);
    assert_eq!(t.post("front.demo", &format!("/v1/ed/episodes/{ep}/triage"), json!({ "vitals": stable(), "redFlags": [], "needsObservation": false, "finalCategory": "GREEN" })).await.status, 403);
    let board = t.env.get(t.t("front.demo"), "/v1/ed/board").await.body["episodes"].as_array().unwrap().clone();
    let first_non_red = board.iter().position(|e| e["triageCategory"] != "RED").unwrap();
    assert!(first_non_red >= 1);
    assert!(!board[first_non_red..].iter().any(|e| e["triageCategory"] == "RED"));
    t.env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn optimistic_versioning_and_only_ed_doctors_assigned() {
    let t = T::new().await;
    let ep = id(&t.register(json!({})).await);
    let d = t.detail(&ep).await;
    let v = d["episode"]["version"].clone();
    let hk = t.env.db.one("SELECT id FROM app_user WHERE username = 'hk.demo'", &[]).await.unwrap()["id"].clone();
    let url = format!("/v1/ed/episodes/{ep}/move");
    assert_eq!(t.post("nurse.demo", &url, json!({ "expectedVersion": v, "assignedDoctorId": hk })).await.status, 400);
    let docs = t.env.get(t.t("nurse.demo"), "/v1/ed/clinicians").await.body["clinicians"].clone();
    let ok = t.post("nurse.demo", &url, json!({ "expectedVersion": v, "assignedDoctorId": docs[0]["id"], "area": "yellow" })).await;
    assert_eq!(ok.status, 200, "{}", ok.body);
    assert_eq!(t.post("nurse.demo", &url, json!({ "expectedVersion": v, "area": "green" })).await.status, 409);
    t.env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn checklist_items_record_author_and_reject_unknown_items() {
    let t = T::new().await;
    let ep = id(&t.register(json!({})).await);
    let url = format!("/v1/ed/episodes/{ep}/checklist");
    assert_eq!(t.post("nurse.demo", &url, json!({ "checklistCode": "checklist.xabcde-trauma", "itemId": "x_tourniquet", "state": "done" })).await.status, 201);
    assert_eq!(t.post("nurse.demo", &url, json!({ "checklistCode": "checklist.xabcde-trauma", "itemId": "nope", "state": "done" })).await.status, 400);
    let d = t.detail(&ep).await;
    let c = &d["checklist"][0];
    assert_eq!((c["itemId"].as_str(), c["state"].as_str(), c["recordedBy"].as_str()), (Some("x_tourniquet"), Some("done"), Some("Demo Staff Nurse")));
    t.env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn trauma_gcs_shock_and_mtp_activation_routes_to_blood_bank() {
    let t = T::new().await;
    let ep = id(&t.register(json!({})).await);
    let tr = t
        .post("nurse.demo", &format!("/v1/ed/episodes/{ep}/trauma"), json!({
            "mechanism": "Motorcycle vs truck", "gcs": { "e": 2, "v": "NT", "m": 5 }, "shock": { "baseDeficit": -9, "hr": 132 },
            "response": "transient", "pathways": ["abdomen_pelvis"],
        }))
        .await;
    assert_eq!(tr.status, 201, "{}", tr.body);
    assert_eq!(tr.body["gcs"]["total"], Value::Null);
    assert_eq!(tr.body["shock"]["shockClass"], 3);
    assert_eq!(tr.body["shock"]["mtpIndicated"], true);
    assert_eq!(tr.body["mtpSuggested"], true);
    let act = format!("/v1/ed/episodes/{ep}/mtp/activate");
    assert_eq!(t.post("nurse.demo", &act, json!({ "reason": "Class III shock" })).await.status, 403);
    let a = t.post("dr.demo", &act, json!({ "reason": "Class III shock, transient responder" })).await;
    assert_eq!(a.status, 201, "{}", a.body);
    assert_eq!(t.post("dr.demo", &act, json!({ "reason": "again please" })).await.status, 409);
    let bb = t.tasks_for("bb.demo", "Med4c").await.into_iter().find(|x| x["id"] == a.body["taskId"]).unwrap();
    assert_eq!((bb["priority"].as_str(), bb["status"].as_str()), (Some("emergency"), Some("requested")));
    assert_eq!(t.post("dr.demo", &format!("/v1/ed/episodes/{ep}/mtp/deactivate"), json!({ "reason": "Haemorrhage controlled in OT" })).await.status, 200);
    assert_eq!(t.detail(&ep).await["mtp"][0]["deactivationReason"], "Haemorrhage controlled in OT");
    t.env.close().await;
}

fn regions() -> Value {
    json!([
        { "regionId": "trunk_ant", "fraction": 1, "depth": "deep_partial" },
        { "regionId": "r_arm_ant", "fraction": 1, "depth": "superficial_partial" },
        { "regionId": "l_arm_ant", "fraction": 1, "depth": "superficial" },
    ])
}

#[tokio::test(flavor = "multi_thread")]
async fn burns_reject_double_counting_and_compute_tbsa_and_care_level() {
    let t = T::new().await;
    let ep = id(&t.register(json!({ "presentation": "burn", "complaint": "Industrial flame burn" })).await);
    let url = format!("/v1/ed/episodes/{ep}/burns");
    let mut dup = regions();
    let first = dup[0].clone();
    dup.as_array_mut().unwrap().push(first);
    assert_eq!(t.post("nurse.demo", &url, json!({ "mechanism": "flame", "method": "rule_of_nines", "regions": dup, "regularDressing": true })).await.status, 422);
    let ok = t
        .post("nurse.demo", &url, json!({ "injuryAt": iso_ago(2 * 3_600_000), "mechanism": "flame", "ageYears": 35, "weightKg": 70, "method": "rule_of_nines", "regions": regions(), "regularDressing": true }))
        .await;
    assert_eq!(ok.status, 201, "{}", ok.body);
    assert_eq!(ok.body["tbsa"]["tbsa"], 22.5);
    assert_eq!(ok.body["tbsa"]["byDepth"]["superficial"], 4.5);
    assert_eq!(ok.body["tbsa"]["byDepth"]["deep_partial"], 18.0);
    assert_eq!(ok.body["tbsa"]["byDepth"]["superficial_partial"], 4.5);
    assert_eq!(ok.body["care"]["level"], "secondary");
    t.env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn burn_fluids_estimate_governance_approval_and_authorization() {
    let t = T::new().await;
    let ep = id(&t.register(json!({ "presentation": "burn", "complaint": "Scald" })).await);
    let injury_at = iso_ago(2 * 3_600_000);
    let a = t
        .post("nurse.demo", &format!("/v1/ed/episodes/{ep}/burns"), json!({
            "injuryAt": injury_at, "mechanism": "scald", "ageYears": 30, "weightKg": 70, "method": "rule_of_nines",
            "regions": [{ "regionId": "trunk_ant", "fraction": 1, "depth": "superficial_partial" }, { "regionId": "trunk_post", "fraction": 1, "depth": "superficial_partial" }, { "regionId": "r_leg_ant", "fraction": 1, "depth": "deep_partial" }],
            "regularDressing": true,
        }))
        .await;
    assert_eq!(a.body["tbsa"]["tbsa"], 45.0);
    let aid = a.body["id"].clone();
    let est_url = format!("/v1/ed/episodes/{ep}/burns/fluid-estimate");
    // Missing maintenance option → 422
    assert_eq!(t.post("nurse.demo", &est_url, json!({ "assessmentId": aid, "protocol": "calc.burn-fluid.stg-in.modified-brooke", "population": "adult" })).await.status, 422);
    // Record 500 mL RL already given since the burn
    assert_eq!(
        t.post("nurse.demo", &format!("/v1/ed/episodes/{ep}/fluids"), json!({ "kind": "resuscitation", "fluid": "Ringer lactate", "volumeMl": 500, "startedAt": iso_ago(3_600_000) })).await.status,
        201
    );
    let est = t.post("nurse.demo", &est_url, json!({ "assessmentId": aid, "protocol": "calc.burn-fluid.stg-in.modified-brooke", "population": "adult", "adultMaintenance": "dns_2500_per_day" })).await;
    assert_eq!(est.status, 201, "{}", est.body);
    assert_eq!(est.body["result"]["rl24"], 6300.0);
    assert_eq!(est.body["result"]["firstHalf"], 3150.0);
    assert_eq!(est.body["result"]["remainingFirstHalf"], 2650.0);
    assert_eq!(est.body["contentStatus"], "in_review");
    let pid = est.body["id"].as_str().unwrap().to_string();
    let auth_url = format!("/v1/burns/fluid-plans/{pid}/authorize");
    let blocked = t.post("dr.demo", &auth_url, json!({})).await;
    assert_eq!(blocked.status, 409);
    assert_eq!(blocked.code(), "protocol_not_approved");

    let approve = "/v1/content/calc.burn-fluid.stg-in.modified-brooke/1.0.0/approve";
    assert_eq!(t.post("dr.demo", approve, json!({ "note": "Approved by burns committee", "reviewDue": "2027-11-01" })).await.status, 403);
    let ok = t.post("cmo.demo", approve, json!({ "note": "Approved by burns committee 2026-11", "reviewDue": "2027-11-01" })).await;
    assert_eq!(ok.status, 200, "{}", ok.body);
    let clash = t.post("cmo.demo", "/v1/content/calc.burn-fluid.np-stp.atls10/1.0.0/approve", json!({ "note": "Try conflicting protocol", "reviewDue": "2027-11-01" })).await;
    assert_eq!(clash.status, 409);
    assert_eq!(clash.code(), "conflicting_protocol_approved");

    assert_eq!(t.post("nurse.demo", &auth_url, json!({})).await.status, 403);
    assert_eq!(t.post("dr.demo", &auth_url, json!({ "note": "Start now" })).await.status, 200);
    let d = t.detail(&ep).await;
    assert_eq!((d["fluidPlans"][0]["status"].as_str(), d["fluidPlans"][0]["authorizedBy"].as_str()), (Some("authorized"), Some("Dr Demo Physician")));
    // A new assessment supersedes outstanding estimates (not the authorized order)
    let est2 = t.post("nurse.demo", &est_url, json!({ "assessmentId": aid, "protocol": "calc.burn-fluid.stg-in.modified-parkland", "population": "adult" })).await;
    let reassess = t
        .post("nurse.demo", &format!("/v1/ed/episodes/{ep}/burns"), json!({
            "injuryAt": injury_at, "mechanism": "scald", "ageYears": 30, "weightKg": 70, "method": "rule_of_nines",
            "regions": [{ "regionId": "trunk_ant", "fraction": 1, "depth": "superficial_partial" }], "regularDressing": true,
        }))
        .await;
    assert_eq!(est2.status, 201, "{}", est2.body);
    assert_eq!(reassess.status, 201, "{}", reassess.body);
    let plans = t.detail(&ep).await["fluidPlans"].as_array().unwrap().clone();
    let status_of = |pid: &Value| plans.iter().find(|p| p["id"] == *pid).unwrap()["status"].as_str().unwrap().to_string();
    assert_eq!(status_of(&est2.body["id"]), "superseded");
    assert_eq!(status_of(&json!(pid)), "authorized");
    t.env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn sepsis_screen_excludes_platelets_before_day_3() {
    let t = T::new().await;
    let ep = id(&t.register(json!({ "presentation": "burn", "complaint": "Flame burn" })).await);
    t.post("nurse.demo", &format!("/v1/ed/episodes/{ep}/burns"), json!({
        "injuryAt": iso_ago(3_600_000), "mechanism": "flame", "method": "rule_of_nines",
        "regions": [{ "regionId": "trunk_ant", "fraction": 0.5, "depth": "superficial_partial" }], "regularDressing": true,
    }))
    .await;
    let s = t.post("nurse.demo", &format!("/v1/ed/episodes/{ep}/burns/sepsis"), json!({ "criteria": ["temp", "hr", "platelets"] })).await;
    assert_eq!((s.body["count"].as_i64(), s.body["suspected"].as_bool()), (Some(2), Some(false)));
    t.env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn code_runner_scribe_idempotent_events_voids_takeover_and_end() {
    let t = T::new().await;
    let ep = id(&t.register(json!({ "presentation": "cardiac_arrest", "complaint": "Collapsed at work" })).await);
    let start = t.post("nurse.demo", "/v1/codes", json!({ "episodeId": ep, "population": "adult", "location": "ED resus 1" })).await;
    assert_eq!(start.status, 201, "{}", start.body);
    assert_eq!(t.post("dr.demo", "/v1/codes", json!({ "episodeId": ep, "population": "adult", "location": "ED resus 1" })).await.code(), "code_already_active");
    let d = t.detail(&ep).await;
    assert_eq!((d["episode"]["area"].as_str(), d["episode"]["status"].as_str()), (Some("resus"), Some("in_treatment")));
    let code = start.body["id"].as_str().unwrap().to_string();
    let ev = format!("/v1/codes/{code}/events");

    let e1 = json!({ "id": uuid(), "kind": "cpr_start", "tOffsetMs": 0 });
    let e2 = json!({ "id": uuid(), "kind": "rhythm_check", "tOffsetMs": 15_000, "data": { "rhythm": "vf" } });
    let e3 = json!({ "id": uuid(), "kind": "shock", "tOffsetMs": 25_000, "data": { "energyJ": 200 } });
    assert_eq!(t.post("dr.demo", &ev, json!({ "events": [e1] })).await.code(), "not_scribe");
    let first = t.post("nurse.demo", &ev, json!({ "events": [e1, e2, e3] })).await;
    assert_eq!(first.body["accepted"].as_array().map(|a| a.len()), Some(3), "{}", first.body);
    let retry = t.post("nurse.demo", &ev, json!({ "events": [e1, e2, e3] })).await;
    assert_eq!(retry.body["accepted"], json!([]));
    assert_eq!(retry.body["duplicates"], json!([e1["id"], e2["id"], e3["id"]]));
    let mut reused = e3.clone();
    reused["kind"] = json!("note");
    reused["data"] = json!({ "text": "x" });
    assert_eq!(t.post("nurse.demo", &ev, json!({ "events": [reused] })).await.code(), "event_id_reused");
    assert_eq!(t.post("nurse.demo", &ev, json!({ "events": [{ "id": uuid(), "kind": "drug", "tOffsetMs": 30_000, "data": { "drug": "epinephrine" } }] })).await.status, 400);

    let wrong = json!({ "id": uuid(), "kind": "drug", "tOffsetMs": 40_000, "data": { "drug": "amiodarone", "dose": "300 mg IV" } });
    t.post("nurse.demo", &ev, json!({ "events": [wrong] })).await;
    let wid = wrong["id"].as_str().unwrap();
    assert_eq!(t.post("nurse.demo", &format!("/v1/codes/{code}/events/{wid}/void"), json!({ "reason": "Documented on wrong patient" })).await.status, 200);

    assert_eq!(t.post("dr.demo", &format!("/v1/codes/{code}/scribe"), json!({ "reason": "Nurse moved to compressions" })).await.status, 200);
    let view = t.env.get(t.t("dr.demo"), &format!("/v1/codes/{code}")).await.body;
    assert_eq!(view["youAreScribe"], true);
    let voided = view["events"].as_array().unwrap().iter().find(|e| e["id"] == wid).unwrap().clone();
    assert_eq!(voided["voidReason"], "Documented on wrong patient");
    assert_eq!(view["serverState"]["shocks"], 1);
    assert_eq!(view["serverState"]["amiodaroneDoses"], 0);
    assert_eq!(view["serverState"]["lastRhythm"], "vf");
    assert_eq!((view["scribeChanges"][0]["from"].as_str(), view["scribeChanges"][0]["to"].as_str()), (Some("Demo Staff Nurse"), Some("Dr Demo Physician")));

    // Disposition is blocked while the code is active (except death)
    let ver = t.detail(&ep).await["episode"]["version"].clone();
    assert_eq!(t.post("dr.demo", &format!("/v1/ed/episodes/{ep}/disposition"), json!({ "expectedVersion": ver, "disposition": "admit", "note": "ICU" })).await.code(), "code_active");

    let end = t.post("dr.demo", &format!("/v1/codes/{code}/end"), json!({ "outcome": "rosc_sustained", "expectedVersion": view["session"]["version"] })).await;
    assert_eq!(end.status, 200, "{}", end.body);
    assert_eq!(t.post("dr.demo", &ev, json!({ "events": [{ "id": uuid(), "kind": "note", "tOffsetMs": 60_000, "data": { "text": "late" } }] })).await.code(), "code_ended");
    let back = t
        .post("dr.demo", &ev, json!({ "events": [{ "id": uuid(), "kind": "note", "tOffsetMs": 60_000, "entryMode": "back_entry", "entryNote": "Entered after code from paper record", "data": { "text": "IO access at 1 min" } }] }))
        .await;
    assert_eq!(back.status, 200, "{}", back.body);
    assert_eq!(t.post("dr.demo", &format!("/v1/codes/{code}/debrief"), json!({ "wentWell": "Early shock", "toImprove": "Pause times", "actions": "Drill monthly" })).await.status, 201);
    t.env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn disposition_and_departure_are_separate_and_closed_episodes_are_read_only() {
    let t = T::new().await;
    let reg = t.register(json!({})).await;
    let ep = id(&reg);
    let v = t.detail(&ep).await["episode"]["version"].clone();
    assert_eq!(t.post("nurse.demo", &format!("/v1/ed/episodes/{ep}/disposition"), json!({ "expectedVersion": v, "disposition": "discharge", "note": "Fine" })).await.status, 403);
    assert_eq!(t.post("dr.demo", &format!("/v1/ed/episodes/{ep}/depart"), json!({ "expectedVersion": v })).await.status, 422);
    let d = t.post("dr.demo", &format!("/v1/ed/episodes/{ep}/disposition"), json!({ "expectedVersion": v, "disposition": "admit", "note": "Admit surgery" })).await;
    let v2 = d.body["version"].clone();
    assert_eq!(t.post("nurse.demo", &format!("/v1/ed/episodes/{ep}/depart"), json!({ "expectedVersion": v2 })).await.status, 200);
    let det = t.detail(&ep).await;
    let mut targets: Vec<&str> = det["tasks"].as_array().unwrap().iter().map(|x| x["targetCode"].as_str().unwrap()).collect();
    targets.sort();
    assert_eq!(targets, vec!["Adm1a", "Mnt3a"]);
    assert_eq!(t.post("nurse.demo", &format!("/v1/ed/episodes/{ep}/triage"), json!({ "vitals": stable(), "redFlags": [], "needsObservation": false, "finalCategory": "GREEN" })).await.code(), "episode_closed");
    let no = reg["episodeNo"].as_str().unwrap();
    assert!(t.tasks_for("hk.demo", "Mnt3a").await.iter().any(|x| x["title"].as_str().unwrap().contains(no)));
    t.env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn registry_lists_protocols_with_review_notes_and_restricts_access() {
    let t = T::new().await;
    let r = t.env.get(t.t("dr.demo"), "/v1/content").await;
    let items = r.body["items"].as_array().unwrap();
    let tbsa = items.iter().find(|i| i["code"] == "calc.burn-tbsa").unwrap();
    assert!(tbsa["reviewNotes"].as_array().unwrap().iter().any(|n| n.as_str().unwrap().contains("Lund–Browder")));
    assert_eq!(items.iter().find(|i| i["code"] == "algo.pls.paediatric-arrest").unwrap()["status"], "not_configured");
    assert_eq!(t.env.get(t.t("hk.demo"), "/v1/content").await.status, 403);
    t.env.close().await;
}
