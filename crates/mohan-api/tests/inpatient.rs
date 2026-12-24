// The discharge summary, the nursing chart (medicines given, intake and output), tax on bills and deposits.
mod common;
use common::*;
use serde_json::{Value, json};

fn s(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or_else(|| panic!("{k} missing in {v}")).to_string()
}

/// A patient arrives on the ward and the doctor issues a prescription. Returns (patient, visit).
async fn admitted(env: &Env, front: &str, dr: &str, given: &str) -> (String, String) {
    let r = env.post_idem(front, "/v1/arrivals", json!({ "givenName": given, "familyName": "Desai", "unit": "Med3a", "complaint": "Fever and cough", "sexAdmin": "female", "ageYears": 61 })).await;
    assert_eq!(r.status, 201, "{}", r.body);
    let (pid, vid) = (s(&r.body, "patientId"), s(&r.body, "visitId"));
    assert_eq!(env.post(dr, &format!("/v1/patients/{pid}/allergies"), json!({ "allergen": "Sulfa", "kind": "drug", "severity": "moderate", "reaction": "Rash" })).await.status, 201);
    let base = format!("/v1/patients/{pid}/prescriptions");
    let d = env
        .post(
            dr,
            &format!("{base}/draft"),
            json!({
                "diagnosis": "Community-acquired pneumonia",
                "meds": [
                    { "composition": "Azithromycin (500mg)", "form": "Tablet", "dose": "1 tab", "timing": "1-0-0", "n": 5, "unit": "days" },
                    { "composition": "Paracetamol (650mg)", "form": "Tablet", "dose": "1 tab", "timing": "SOS", "note": "If fever" }
                ],
                "advice": "Steam inhalation", "followUp": "After 1 week"
            }),
        )
        .await;
    assert_eq!(d.status, 200, "{}", d.body);
    let issued = env.post(dr, &format!("{base}/draft/issue"), json!({})).await;
    assert_eq!(issued.status, 201, "{}", issued.body);
    (pid, vid)
}

#[tokio::test(flavor = "multi_thread")]
async fn the_discharge_summary_gathers_the_stay_and_a_doctor_finalises_it() {
    let env = Env::new(vec![]).await;
    let (dr, nurse, front) = (env.login("dr.demo").await, env.login("nurse.demo").await, env.login("front.demo").await);
    let (_pid, vid) = admitted(&env, &front, &dr, "Kokila").await;
    let url = format!("/v1/visits/{vid}/discharge-summary");

    // Opening it brings what the hospital already knows.
    let start = env.get(&dr, &url).await;
    assert_eq!(start.status, 200, "{}", start.body);
    assert!(start.body["summary"].is_null());
    let g = &start.body["gathered"];
    assert_eq!(g["diagnosis"], "Community-acquired pneumonia");
    assert_eq!(g["allergies"], json!(["Sulfa (Rash)"]));
    assert_eq!(g["medicines"], "1. Tab. AZITHROMYCIN 500mg — 1 tab · 1-0-0 (morning) · for 5 days\n2. Tab. PARACETAMOL 650mg — 1 tab · SOS (only when needed) — If fever", "{}", g["medicines"]);
    assert_eq!(g["followUp"], "After 1 week");
    assert_eq!(start.body["patient"]["name"], "Kokila Desai");
    assert_eq!(start.body["unitName"], mohan_core::catalog::subdivision_name("Med3a"));
    assert_eq!((start.body["canWrite"].clone(), start.body["canFinalise"].clone()), (json!(true), json!(true)));
    assert_eq!(env.get(&front, &url).await.status, 403, "the front office does not read the chart");
    assert_eq!(env.get(&dr, &format!("/v1/visits/{}/discharge-summary", uuid())).await.status, 404);

    // A nurse drafts; only a doctor finalises, and only when the stay is described.
    let draft = json!({ "outcome": "discharged", "diagnosis": "Community-acquired pneumonia", "medicines": g["medicines"], "followUp": "After 1 week" });
    let d = env.post(&nurse, &url, draft.clone()).await;
    assert_eq!(d.status, 200, "{}", d.body);
    assert_eq!(d.body["summary"]["status"], "draft");
    assert!(d.body["summary"]["number"].is_null());
    assert_eq!(d.body["canFinalise"], false);
    let mut fin = draft.clone();
    fin["finalise"] = json!(true);
    assert_eq!(env.post(&nurse, &url, fin.clone()).await.status, 403);
    let early = env.post(&dr, &url, fin.clone()).await;
    assert_eq!(early.status, 400, "{}", early.body);
    assert_eq!(early.body["error"]["details"].as_array().unwrap().len(), 2, "{}", early.body);
    assert_eq!(env.post(&dr, &url, json!({ "outcome": "cured" })).await.status, 400);
    fin["course"] = json!("Treated with antibiotics and oxygen. Fever settled on day 3.");
    fin["conditionEnd"] = json!("Afebrile, eating well, walking without support.");
    let done = env.post(&dr, &url, fin.clone()).await;
    assert_eq!(done.status, 200, "{}", done.body);
    let number = s(&done.body["summary"], "number");
    assert!(number.starts_with("DS-"), "{number}");
    assert_eq!(done.body["summary"]["status"], "final");
    assert_eq!(done.body["summary"]["finalisedBy"], "Dr Demo Physician");
    assert_eq!(done.body["summary"]["writtenBy"], "Demo Staff Nurse");

    // Final is locked; a doctor reopens it with a reason and it keeps its number.
    assert_eq!(env.post(&dr, &url, fin.clone()).await.code(), "summary_final");
    assert_eq!(env.post(&nurse, &format!("{url}/reopen"), json!({ "reason": "Wrong follow-up date" })).await.status, 403);
    assert_eq!(env.post(&dr, &format!("{url}/reopen"), json!({ "reason": "" })).await.status, 400);
    let open = env.post(&dr, &format!("{url}/reopen"), json!({ "reason": "Wrong follow-up date" })).await;
    assert_eq!(open.status, 200, "{}", open.body);
    assert_eq!((open.body["summary"]["status"].clone(), open.body["summary"]["amendReason"].clone()), (json!("draft"), json!("Wrong follow-up date")));
    assert_eq!(env.post(&dr, &format!("{url}/reopen"), json!({ "reason": "Again" })).await.code(), "not_final");
    fin["followUp"] = json!("After 10 days");
    let again = env.post(&dr, &url, fin).await;
    assert_eq!(again.body["summary"]["number"], json!(number));
    assert_eq!(again.body["summary"]["followUp"], "After 10 days");
    assert_eq!(env.count("SELECT count(*)::int FROM audit_event WHERE action LIKE 'discharge.%'", &[]).await, 4);
    env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_nursing_chart_records_doses_and_fluids() {
    let env = Env::new(vec![]).await;
    let (dr, nurse, front) = (env.login("dr.demo").await, env.login("nurse.demo").await, env.login("front.demo").await);
    let (_pid, vid) = admitted(&env, &front, &dr, "Savita").await;
    let url = format!("/v1/visits/{vid}/nursing");

    let start = env.get(&nurse, &url).await;
    assert_eq!(start.status, 200, "{}", start.body);
    let meds = start.body["medicines"].as_array().unwrap().clone();
    assert_eq!(meds.len(), 2);
    assert_eq!(meds[0]["medicine"], "Tab. AZITHROMYCIN 500mg");
    assert_eq!(meds[0]["dose"], "1 tab · 1-0-0 (morning) · for 5 days");
    assert_eq!((meds[0]["count"].clone(), meds[0]["last"].clone()), (json!(0), Value::Null));
    assert_eq!(start.body["canWrite"], true);
    assert_eq!(env.get(&front, &url).await.status, 403);

    // Doses: given, held (a reason is needed), refused.
    let give = |outcome: &str, reason: Option<&str>| json!({ "medicine": meds[0]["medicine"], "dose": "1 tab", "prescriptionId": meds[0]["prescriptionId"], "line": 1, "outcome": outcome, "reason": reason });
    let g = env.post(&nurse, &format!("/v1/visits/{vid}/medicines-given"), give("given", None)).await;
    assert_eq!(g.status, 201, "{}", g.body);
    assert_eq!(g.body["medicines"][0]["count"], 1);
    assert_eq!(g.body["medicines"][0]["last"]["outcome"], "given");
    assert_eq!(g.body["medicines"][0]["last"]["by"], "Demo Staff Nurse");
    assert_eq!(env.post(&nurse, &format!("/v1/visits/{vid}/medicines-given"), give("held", None)).await.status, 400);
    assert_eq!(env.post(&nurse, &format!("/v1/visits/{vid}/medicines-given"), give("skipped", Some("x"))).await.status, 400);
    let held = env.post(&nurse, &format!("/v1/visits/{vid}/medicines-given"), give("held", Some("Vomiting"))).await;
    assert_eq!(held.status, 201, "{}", held.body);
    assert_eq!(held.body["medicines"][0]["count"], 1, "a held dose is not a dose given");
    assert_eq!(held.body["given"].as_array().unwrap().len(), 2);
    assert_eq!(env.post(&front, &format!("/v1/visits/{vid}/medicines-given"), give("given", None)).await.status, 403);
    let future = (chrono::Utc::now() + chrono::Duration::hours(2)).to_rfc3339();
    let mut late = give("given", None);
    late["at"] = json!(future);
    assert_eq!(env.post(&nurse, &format!("/v1/visits/{vid}/medicines-given"), late).await.status, 400);

    // Intake and output, with the day's totals.
    let io = format!("/v1/visits/{vid}/intake-output");
    assert_eq!(env.post(&nurse, &io, json!({ "direction": "in", "kind": "Oral", "volumeMl": 500 })).await.status, 201);
    assert_eq!(env.post(&nurse, &io, json!({ "direction": "in", "kind": "IV fluid", "volumeMl": 1000, "note": "Normal saline" })).await.status, 201);
    assert_eq!(env.post(&nurse, &io, json!({ "direction": "in", "kind": "Urine", "volumeMl": 100 })).await.status, 400, "urine is not an intake");
    assert_eq!(env.post(&nurse, &io, json!({ "direction": "out", "kind": "Urine", "volumeMl": 0 })).await.status, 400);
    let out = env.post(&nurse, &io, json!({ "direction": "out", "kind": "Urine", "volumeMl": 700 })).await;
    assert_eq!(out.status, 201, "{}", out.body);
    assert_eq!((out.body["days"][0]["in"].clone(), out.body["days"][0]["out"].clone()), (json!(1500), json!(700)));
    assert_eq!(out.body["fluids"].as_array().unwrap().len(), 3);

    // A mistake is struck out with a reason; it stays on the chart but leaves the totals.
    let wrong = out.body["fluids"].as_array().unwrap().iter().find(|f| f["kind"] == "IV fluid").map(|f| s(f, "id")).unwrap();
    assert_eq!(env.post(&nurse, &format!("/v1/nursing/fluid/{wrong}/strike"), json!({ "reason": "" })).await.status, 400);
    let struck = env.post(&nurse, &format!("/v1/nursing/fluid/{wrong}/strike"), json!({ "reason": "Wrong patient" })).await;
    assert_eq!(struck.status, 200, "{}", struck.body);
    assert_eq!(struck.body["days"][0]["in"], 500);
    assert_eq!(struck.body["fluids"].as_array().unwrap().len(), 3);
    assert_eq!(env.post(&nurse, &format!("/v1/nursing/fluid/{wrong}/strike"), json!({ "reason": "Again" })).await.code(), "already_struck");
    let dose = s(&held.body["given"][1], "id");
    let s2 = env.post(&nurse, &format!("/v1/nursing/medicine/{dose}/strike"), json!({ "reason": "Entered twice" })).await;
    assert_eq!(s2.status, 200, "{}", s2.body);
    assert_eq!(s2.body["medicines"][0]["count"], 0);
    assert_eq!(env.post(&nurse, &format!("/v1/nursing/other/{dose}/strike"), json!({ "reason": "x y z" })).await.status, 404);

    // Once the stay has ended the chart can be read but not added to.
    let v = env.count("SELECT version FROM patient_visit WHERE id = $1::uuid", &[&vid]).await;
    assert_eq!(env.post(&dr, &format!("/v1/visits/{vid}/close"), json!({ "expectedVersion": v, "reason": "Discharged home" })).await.status, 200);
    assert_eq!(env.post(&nurse, &io, json!({ "direction": "in", "kind": "Oral", "volumeMl": 100 })).await.code(), "visit_closed");
    let after = env.get(&nurse, &url).await;
    assert_eq!((after.status, after.body["canWrite"].clone()), (200, json!(false)));
    env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn tax_is_added_to_taxed_services_and_deposits_pay_bills() {
    let env = Env::new(vec![]).await;
    let (cash, front, dr) = (env.login("bill.demo").await, env.login("front.demo").await, env.login("dr.demo").await);
    let r = env.post_idem(&front, "/v1/arrivals", json!({ "givenName": "Hasmukh", "familyName": "Joshi", "unit": "Med2a", "complaint": "Check-up" })).await;
    assert_eq!(r.status, 201, "{}", r.body);
    let pid = s(&r.body, "patientId");

    // A taxed service: tax is charged on the amount after discount.
    assert_eq!(env.post(&cash, "/v1/services", json!({ "code": "COSM-1", "name": "Cosmetic procedure", "category": "Procedures", "price": 1000, "taxPct": 55 })).await.status, 400);
    let svc = env.post(&cash, "/v1/services", json!({ "code": "COSM-1", "name": "Cosmetic procedure", "category": "Procedures", "price": 1000, "taxPct": 18 })).await;
    assert_eq!(svc.status, 201, "{}", svc.body);
    let listed = env.get(&cash, "/v1/services").await.body;
    let mine = listed["services"].as_array().unwrap().iter().find(|x| x["code"] == "COSM-1").unwrap().clone();
    assert_eq!(mine["taxPct"].as_f64(), Some(18.0));
    assert_eq!(env.post(&cash, &format!("/v1/services/{}", s(&svc.body, "id")), json!({ "price": 1000, "active": true })).await.status, 200);
    assert_eq!(env.get(&cash, "/v1/services").await.body["services"].as_array().unwrap().iter().find(|x| x["code"] == "COSM-1").unwrap()["taxPct"].as_f64(), Some(18.0), "left out: kept");
    assert_eq!(env.post(&cash, &format!("/v1/patients/{pid}/charges"), json!({ "serviceId": s(&svc.body, "id") })).await.status, 201);
    let bills = env.get(&cash, &format!("/v1/patients/{pid}/bills")).await.body;
    assert_eq!(bills["depositBalance"], 0);
    let bid = s(&bills["bills"][0], "id");
    let bill = env.get(&cash, &format!("/v1/bills/{bid}")).await.body;
    let before = bill["bill"]["gross"].as_i64().unwrap();
    assert_eq!(bill["bill"]["tax"], 18000);
    assert_eq!(bill["bill"]["net"], before + 18000);
    let line = bill["lines"].as_array().unwrap().iter().find(|l| l["description"] == "Cosmetic procedure").unwrap().clone();
    assert_eq!((line["taxPct"].as_f64(), line["taxPaise"].as_i64()), (Some(18.0), Some(18000)));
    assert_eq!(env.post(&cash, &format!("/v1/bill-lines/{}/discount", s(&line, "id")), json!({ "amount": 100, "reason": "Staff relative" })).await.status, 200);
    let bill = env.get(&cash, &format!("/v1/bills/{bid}")).await.body;
    assert_eq!(bill["bill"]["tax"], 16200);
    assert_eq!(bill["taxLines"].as_array().unwrap().len(), 1);
    assert_eq!((bill["taxLines"][0]["taxPct"].as_f64(), bill["taxLines"][0]["taxable"].as_i64(), bill["taxLines"][0]["tax"].as_i64()), (Some(18.0), Some(90000), Some(16200)));
    let net = bill["bill"]["net"].as_i64().unwrap();
    assert_eq!(net, before - 10000 + 16200);
    assert_eq!(bill["bill"]["balance"], net);

    // Deposits: taken, used to pay a bill, and what is left can be given back — never more.
    let dep = format!("/v1/patients/{pid}/deposits");
    assert_eq!(env.post(&dr, &dep, json!({ "amount": 300, "mode": "cash" })).await.status, 403);
    assert_eq!(env.post(&cash, &dep, json!({ "amount": 300, "mode": "upi" })).await.status, 400, "a UPI deposit needs its reference");
    assert_eq!(env.post(&cash, &dep, json!({ "amount": 50, "mode": "refund" })).await.status, 400, "nothing to give back yet");
    let taken = env.post(&cash, &dep, json!({ "amount": 300, "mode": "cash", "note": "Admission advance" })).await;
    assert_eq!(taken.status, 201, "{}", taken.body);
    assert!(s(&taken.body, "receiptNo").starts_with("D-"));
    assert_eq!(taken.body["balance"], 30000);
    let pay = format!("/v1/bills/{bid}/payments");
    let too_much = env.post(&cash, &pay, json!({ "amount": 500, "mode": "deposit" })).await;
    assert_eq!(too_much.status, 400, "{}", too_much.body);
    assert!(too_much.body["error"]["message"].as_str().unwrap().contains("left in the deposit"), "{}", too_much.body);
    let paid = env.post(&cash, &pay, json!({ "amount": 200, "mode": "deposit" })).await;
    assert_eq!(paid.status, 201, "{}", paid.body);
    assert_eq!(paid.body["balance"], net - 20000);
    let state = env.get(&cash, &dep).await.body;
    assert_eq!(state["balance"], 10000);
    assert_eq!(state["entries"].as_array().unwrap().len(), 1);
    assert_eq!(state["used"][0]["amountPaise"], 20000);
    assert_eq!(env.post(&cash, &dep, json!({ "amount": 150, "mode": "refund" })).await.status, 400);
    let back = env.post(&cash, &dep, json!({ "amount": 100, "mode": "refund" })).await;
    assert_eq!((back.status, back.body["balance"].clone()), (201, json!(0)), "{}", back.body);
    assert_eq!(env.get(&cash, &format!("/v1/patients/{pid}/bills")).await.body["depositBalance"], 0);

    // The day's collection counts the deposit when it was taken, not again when it paid the bill.
    assert_eq!(env.post(&cash, &pay, json!({ "amount": 50, "mode": "cash" })).await.status, 201);
    let day = env.get(&cash, "/v1/payments/summary").await.body;
    assert_eq!(day["depositsTotal"], 20000, "{day}");
    assert_eq!(day["fromDeposit"], 20000);
    assert_eq!(day["total"], 20000 + 5000);
    env.close().await;
}
