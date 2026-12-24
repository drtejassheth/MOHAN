// The prescription writer (brought over from RADHA) and the hospital's details it prints from: drafts, hints,
// issue, the automatic steps (vitals to the chart, coded diagnoses to the problem list, the pharmacy's queue),
// cancel, repeat, templates, My medicines and the pharmacy giving medicines from stock.
mod common;
use common::*;
use serde_json::{Value, json};

fn s(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or_else(|| panic!("{k} missing in {v}")).to_string()
}

async fn arrive(env: &Env, tok: &str, given: &str) -> String {
    let r = env.post_idem(tok, "/v1/arrivals", json!({ "givenName": given, "familyName": "Patel", "unit": "Med2a", "complaint": "Fever" })).await;
    assert_eq!(r.status, 201, "{}", r.body);
    s(&r.body, "patientId")
}

#[tokio::test(flavor = "multi_thread")]
async fn hospital_details_are_kept_once_and_checked() {
    let env = Env::new(vec![]).await;
    let (admin, dr) = (env.login("admin.demo").await, env.login("dr.demo").await);
    let h = env.get(&dr, "/v1/hospital").await;
    assert_eq!(h.status, 200, "{}", h.body);
    assert_eq!(h.body["canEdit"], false);
    assert_eq!(h.body["rxPaper"], "A4");
    let body = json!({ "name": "Shree Hospital", "address": "1 Station Road, Anand 388001", "phone": "02692 000000", "email": "desk@example.org",
        "registrationNo": "CE/2026/0042", "gstin": "24ABCDE1234F1Z5", "timings": "9 am to 8 pm", "rxPaper": "A5", "logo": "data:image/png;base64,iVBORw0KGgo=" });
    assert_eq!(env.post(&dr, "/v1/hospital", body.clone()).await.status, 403);
    let saved = env.post(&admin, "/v1/hospital", body.clone()).await;
    assert_eq!(saved.status, 200, "{}", saved.body);
    assert_eq!(saved.body["name"], "Shree Hospital");
    assert_eq!(saved.body["rxPaper"], "A5");
    assert_eq!(saved.body["gstin"], "24ABCDE1234F1Z5");
    assert!(saved.body["logo"].as_str().unwrap().starts_with("data:image/png"));
    // Leaving the logo out keeps it; an empty one removes it.
    let mut again = body.clone();
    again.as_object_mut().unwrap().remove("logo");
    assert!(env.post(&admin, "/v1/hospital", again.clone()).await.body["logo"].is_string());
    again["logo"] = json!("");
    assert!(env.post(&admin, "/v1/hospital", again).await.body["logo"].is_null());
    for (k, bad) in [("gstin", json!("12345")), ("email", json!("not an email")), ("rxPaper", json!("Letter")), ("logo", json!("data:image/svg+xml;base64,PHN2Zz4=")), ("name", json!("x"))] {
        let mut b = body.clone();
        b[k] = bad;
        assert_eq!(env.post(&admin, "/v1/hospital", b).await.status, 400, "{k}");
    }
    env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn search_lists_for_medicines_and_diagnoses() {
    let env = Env::new(vec![]).await;
    let (dr, front) = (env.login("dr.demo").await, env.login("front.demo").await);
    let c = env.get(&dr, "/v1/rx/compositions?q=pan%2040").await;
    assert_eq!(c.status, 200, "{}", c.body);
    assert_eq!(c.body["compositions"][0]["composition"], "Pantoprazole (40mg)");
    assert_eq!(c.body["compositions"][0]["form"], "Tablet");
    assert!(c.body["compositions"].as_array().unwrap().len() <= 12);
    assert!(env.get(&dr, "/v1/rx/compositions?q=p").await.body["compositions"].as_array().unwrap().is_empty());
    assert_eq!(env.get(&front, "/v1/rx/compositions?q=pan").await.status, 403);
    let i = env.get(&dr, "/v1/rx/icd?q=type%202%20diab").await.body;
    assert!(i["results"].as_array().unwrap().iter().any(|e| e["code"] == "5A11" && e["title"] == "Type 2 diabetes mellitus"), "{i}");
    assert!(i["notice"].as_str().unwrap().contains("CC BY-ND"));
    assert_eq!(env.get(&dr, "/v1/rx/icd?q=5a11").await.body["results"][0]["code"], "5A11");
    let r = env.get(&dr, "/v1/rx/rxnorm?composition=Paracetamol%20(650mg)").await.body;
    assert_eq!(r["ingredients"][0]["name"], "acetaminophen");
    assert_eq!(r["ingredients"][0]["us"], true);
    env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn write_issue_supply_cancel_and_repeat_a_prescription() {
    let env = Env::new(vec![]).await;
    let (dr, dr2, front, nurse, pharm) =
        (env.login("dr.demo").await, env.login("dr2.demo").await, env.login("front.demo").await, env.login("nurse.demo").await, env.login("pharm.demo").await);
    let pid = arrive(&env, &front, "Kiran").await;
    let base = format!("/v1/patients/{pid}/prescriptions");

    // What the chart already holds comes along: allergy, vitals taken by the nurse, a test ordered in this visit.
    assert_eq!(env.post(&dr, &format!("/v1/patients/{pid}/allergies"), json!({ "allergen": "Penicillin", "kind": "drug", "severity": "severe" })).await.status, 201);
    assert_eq!(env.post(&nurse, &format!("/v1/patients/{pid}/vitals"), json!({ "bpSystolic": 130, "bpDiastolic": 85, "pulse": 88, "weightKg": 64 })).await.status, 201);
    assert_eq!(env.post(&dr, &format!("/v1/patients/{pid}/orders"), json!({ "kind": "lab", "conceptCode": "CBC" })).await.status, 201);
    let start = env.get(&dr, &base).await;
    assert_eq!(start.status, 200, "{}", start.body);
    assert_eq!(start.body["canWrite"], true);
    assert_eq!(start.body["allergies"], json!(["Penicillin"]));
    assert_eq!(start.body["vitals"]["bpSystolic"], 130.0);
    assert_eq!(start.body["vitals"]["weightKg"], 64.0);
    assert_eq!(start.body["orderedTests"].as_array().unwrap().len(), 1);
    assert!(start.body["draft"].is_null());
    assert_eq!(start.body["pad"]["registrationNo"], "DEMO-00001");
    assert!(start.body["pad"]["problems"].as_array().unwrap().is_empty());
    // The nurse reads prescriptions with the chart but cannot write one; the front office cannot read them.
    assert_eq!(env.get(&nurse, &base).await.body["canWrite"], false);
    assert_eq!(env.get(&front, &base).await.status, 403);
    assert_eq!(env.post(&nurse, &format!("{base}/draft"), json!({ "advice": "Rest" })).await.status, 403);

    // A draft: empty rows are dropped, text is tidied, hints come back.
    let draft = json!({
        "vitals": { "bpSystolic": 130, "bpDiastolic": 85, "pulse": 88, "weightKg": 64, "tempC": 38.4 },
        "complaints": "  Fever 3 days\nBody ache ",
        "diagnosis": "Acute tonsillitis",
        "dx": [{ "code": "CA03", "title": "Acute tonsillitis" }, { "code": "CA03", "title": "again" }, { "code": "bad code", "title": "x" }],
        "meds": [
            { "composition": "Amoxycillin  (500mg) + Clavulanic Acid (125mg)", "form": "Tablet", "dose": "1 tab", "timing": "1-0-1", "food": "After food", "n": 5, "unit": "days" },
            { "composition": "Paracetamol (500mg)", "brand": "Dolo", "form": "Tablet", "dose": "1 tab", "timing": "1-1-1", "n": "3", "unit": "days", "note": "If fever" },
            { "composition": "Aceclofenac (100mg) + Paracetamol (325mg)", "form": "Tablet", "dose": "1 tab", "timing": "SOS" },
            { "composition": "", "brand": "" }
        ],
        "advice": "Plenty of fluids", "tests": "CBC", "followUp": "After 5 days"
    });
    let d = env.post(&dr, &format!("{base}/draft"), draft.clone()).await;
    assert_eq!(d.status, 200, "{}", d.body);
    assert_eq!(d.body["status"], "draft");
    assert_eq!(d.body["meds"].as_array().unwrap().len(), 3);
    assert_eq!(d.body["meds"][0]["composition"], "Amoxycillin (500mg) + Clavulanic Acid (125mg)");
    assert_eq!(d.body["meds"][1]["n"], 3);
    assert_eq!(d.body["dx"].as_array().unwrap().len(), 1);
    assert_eq!(d.body["complaints"], "Fever 3 days\nBody ache");
    assert_eq!(d.body["lines"][1]["label"], "Tab. PARACETAMOL 500mg (Dolo)");
    assert_eq!(d.body["lines"][1]["doseLine"], "1 tab · 1-1-1 (morning, afternoon and night) · for 3 days");
    let kinds: Vec<&str> = d.body["warnings"].as_array().unwrap().iter().map(|w| w["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, vec!["allergy", "duplicate"], "{}", d.body["warnings"]);
    assert_eq!(d.body["warnings"][0]["meds"], json!([1]));
    assert_eq!(d.body["summary"], "Acute tonsillitis · 3 medicines · tests");
    // Saving again updates the same draft; another doctor has their own; nobody else sees a draft.
    let d2 = env.post(&dr, &format!("{base}/draft"), draft.clone()).await;
    assert_eq!(d2.body["id"], d.body["id"]);
    assert_eq!(d2.body["version"], 2);
    assert!(env.get(&dr2, &base).await.body["draft"].is_null());
    let rid = s(&d.body, "id");
    assert_eq!(env.get(&dr2, &format!("/v1/prescriptions/{rid}")).await.status, 404);
    let preview = env.get(&dr, &format!("/v1/prescriptions/{rid}")).await.body;
    assert_eq!(preview["preview"], true);
    assert_eq!(preview["printed"]["doctor"]["registrationNo"], "DEMO-00001");
    assert_eq!(preview["printed"]["patient"]["name"], "Kiran Patel");
    // Checks: bad vitals, too long, a date in the future, unknown fields.
    assert_eq!(env.post(&dr, &format!("{base}/draft"), json!({ "vitals": { "bpSystolic": 80, "bpDiastolic": 90 } })).await.status, 400);
    assert_eq!(env.post(&dr, &format!("{base}/draft"), json!({ "followUp": "x".repeat(301) })).await.status, 400);
    assert_eq!(env.post(&dr, &format!("{base}/draft"), json!({ "rxDate": "2099-01-01" })).await.status, 400);
    assert_eq!(env.post(&dr, &format!("{base}/draft"), json!({ "surprise": 1 })).await.status, 400);

    // Issue: a number, a locked copy of what is printed, and the automatic steps.
    let issued = env.post(&dr, &format!("{base}/draft/issue"), json!({})).await;
    assert_eq!(issued.status, 201, "{}", issued.body);
    let no = s(&issued.body, "rxNo");
    assert!(no.starts_with("PR-") && no.ends_with("-00001"), "{no}");
    assert_eq!(issued.body["status"], "issued");
    assert_eq!(issued.body["supply"], "waiting");
    assert_eq!(issued.body["automatic"], json!({ "vitalsCharted": true, "problemsAdded": 1, "sentToPharmacy": true }));
    assert_eq!(issued.body["printed"]["patient"]["name"], "Kiran Patel");
    assert_eq!(issued.body["printed"]["doctor"]["name"], "Dr Demo Physician");
    assert_eq!(issued.body["printed"]["hospital"]["name"], "Demo Hospital — Main Campus");
    assert_eq!(issued.body["printed"]["allergies"], "Penicillin");
    // Only the temperature was new to the chart; the diagnosis with its code is on the problem list.
    assert_eq!(env.count("SELECT count(*)::int FROM vital_sign WHERE patient_id = $1", &[&pid]).await, 2);
    assert_eq!(env.count("SELECT count(*)::int FROM vital_sign WHERE patient_id = $1 AND temp_c = 38.4 AND bp_systolic IS NULL AND pulse IS NULL", &[&pid]).await, 1);
    assert_eq!(env.count("SELECT count(*)::int FROM condition WHERE patient_id = $1 AND icd_code = 'CA03' AND name = 'Acute tonsillitis'", &[&pid]).await, 1);
    assert_eq!(env.count("SELECT count(*)::int FROM audit_event WHERE action = 'rx.issue' AND resource_id = $1", &[&rid]).await, 1);
    // The draft is gone; the prescription is in the history for everyone who reads the chart.
    let after = env.get(&nurse, &base).await.body;
    assert_eq!(after["prescriptions"].as_array().unwrap().len(), 1);
    assert_eq!(after["prescriptions"][0]["rxNo"], no.as_str());
    assert!(env.get(&dr, &base).await.body["draft"].is_null());
    assert_eq!(env.post(&dr, &format!("{base}/draft/issue"), json!({})).await.status, 404);

    // Pharmacy: the prescription is waiting, each medicine matched to stock where the hospital keeps it.
    assert_eq!(env.get(&dr, "/v1/pharmacy/prescriptions").await.status, 403);
    let q = env.get(&pharm, "/v1/pharmacy/prescriptions").await;
    assert_eq!(q.status, 200, "{}", q.body);
    let p = &q.body["prescriptions"][0];
    assert_eq!(p["rxNo"], no.as_str());
    assert_eq!(p["patientLabel"], "Kiran Patel");
    assert_eq!(p["allergies"], json!(["Penicillin"]));
    assert_eq!(p["warnings"].as_array().unwrap().len(), 2);
    assert!(p["lines"][0]["matches"].as_array().unwrap().is_empty(), "no co-amoxiclav in the demo stock");
    assert_eq!(p["lines"][1]["suggestedQuantity"], 9.0);
    let para = &p["lines"][1]["matches"][0];
    assert_eq!(para["name"], "Paracetamol");
    assert_eq!(para["sameStrength"], true);
    assert_eq!(para["onHand"], 1000.0);
    assert!(p["lines"][2]["suggestedQuantity"].is_null());
    assert_eq!(env.get(&pharm, &format!("/v1/prescriptions/{rid}")).await.status, 200);
    let item = s(para, "id");
    // Give paracetamol from stock: earliest expiry first, stock and bill follow, the patient's orders show it.
    let give = env.post(&pharm, &format!("/v1/prescriptions/{rid}/supply"), json!({ "line": 2, "itemId": item, "quantity": 9 })).await;
    assert_eq!(give.status, 200, "{}", give.body);
    assert_eq!(give.body["batches"][0]["batchNo"], "SYN-A");
    assert_eq!(give.body["completed"], false);
    assert_eq!(env.count("SELECT sum(qty)::int FROM stock_batch WHERE item_id = $1", &[&item]).await, 991);
    assert_eq!(env.count("SELECT count(*)::int FROM bill_line l JOIN bill b ON b.id = l.bill_id WHERE b.patient_id = $1 AND l.source = 'dispense' AND l.qty = 9", &[&pid]).await, 1);
    assert_eq!(env.count("SELECT count(*)::int FROM clinical_order WHERE prescription_id = $1 AND status = 'completed' AND dispensed_qty = 9", &[&rid]).await, 1);
    assert_eq!(env.post(&pharm, &format!("/v1/prescriptions/{rid}/supply"), json!({ "line": 2, "itemId": item, "quantity": 1 })).await.code(), "already_done");
    assert_eq!(env.post(&pharm, &format!("/v1/prescriptions/{rid}/supply"), json!({ "line": 9, "outside": true })).await.status, 400);
    assert_eq!(env.post(&pharm, &format!("/v1/prescriptions/{rid}/supply"), json!({ "line": 3, "itemId": item, "quantity": 100000 })).await.status, 400);
    assert_eq!(env.post(&pharm, &format!("/v1/prescriptions/{rid}/supply"), json!({ "line": 3, "itemId": item, "quantity": 5000 })).await.code(), "insufficient_stock");
    assert_eq!(env.post(&pharm, &format!("/v1/prescriptions/{rid}/supply"), json!({ "line": 1, "outside": true })).await.body["completed"], false);
    let waiting = env.get(&pharm, "/v1/pharmacy/prescriptions").await.body;
    assert_eq!(waiting["prescriptions"][0]["lines"][0]["supply"]["outcome"], "outside");
    assert_eq!(waiting["prescriptions"][0]["lines"][1]["supply"]["itemName"], "Paracetamol");
    // The rest is bought outside: the prescription leaves the queue.
    let closed = env.post(&pharm, &format!("/v1/prescriptions/{rid}/supply/close"), json!({})).await;
    assert_eq!(closed.body["markedOutside"], 1, "{}", closed.body);
    assert!(env.get(&pharm, "/v1/pharmacy/prescriptions").await.body["prescriptions"].as_array().unwrap().is_empty());
    assert_eq!(env.get(&dr, &format!("/v1/prescriptions/{rid}")).await.body["supply"], "done");
    assert_eq!(env.post(&pharm, &format!("/v1/prescriptions/{rid}/supply/close"), json!({})).await.code(), "not_waiting");

    // Save as a template and to My medicines; both are offered again.
    let tpl = env.post(&dr, "/v1/rx/templates", json!({ "name": "Tonsillitis", "shared": true, "body": { "diagnosis": "Acute tonsillitis", "dx": draft["dx"], "meds": draft["meds"], "advice": "Plenty of fluids" } })).await;
    assert_eq!(tpl.status, 201, "{}", tpl.body);
    let mine = env.get(&dr, "/v1/rx/templates").await.body;
    assert_eq!(mine["templates"][0]["name"], "Tonsillitis");
    assert_eq!(mine["templates"][0]["body"]["meds"].as_array().unwrap().len(), 3);
    assert_eq!(mine["templates"][0]["mine"], true);
    let theirs = env.get(&dr2, "/v1/rx/templates").await.body;
    assert_eq!(theirs["templates"][0]["mine"], false, "a shared template is offered to the hospital's other doctors");
    assert_eq!(env.post(&dr2, &format!("/v1/rx/templates/{}/remove", s(&tpl.body, "id")), json!({})).await.status, 404);
    assert_eq!(env.post(&dr, "/v1/rx/templates", json!({ "name": "Empty", "body": {} })).await.status, 400);
    let fav = env.post(&dr, "/v1/rx/favourites", json!({ "composition": "Paracetamol (650mg)", "brand": "Dolo 650", "form": "Tablet", "dose": "1 tab", "timing": "1-0-1" })).await;
    assert_eq!(fav.status, 201, "{}", fav.body);
    assert_eq!(env.post(&dr, "/v1/rx/favourites", json!({ "brand": "Dolo 650" })).await.status, 400);
    let found = env.get(&dr, "/v1/rx/compositions?q=dolo").await.body;
    assert_eq!(found["mine"][0]["composition"], "Paracetamol (650mg)");
    assert_eq!(found["mine"][0]["timing"], "1-0-1");
    assert!(env.get(&dr2, "/v1/rx/compositions?q=dolo").await.body["mine"].as_array().unwrap().is_empty());
    assert_eq!(env.post(&dr, &format!("/v1/rx/favourites/{}/remove", s(&fav.body, "id")), json!({})).await.status, 200);

    // Repeat: medicines, diagnosis, codes, advice and tests come along; that visit's complaints and vitals do not.
    let rep = env.post(&dr2, &format!("/v1/prescriptions/{rid}/repeat"), json!({})).await;
    assert_eq!(rep.status, 201, "{}", rep.body);
    assert_eq!(rep.body["repeatOf"], rid.as_str());
    assert_eq!(rep.body["meds"].as_array().unwrap().len(), 3);
    assert_eq!(rep.body["dx"][0]["code"], "CA03");
    assert!(rep.body["complaints"].is_null());
    assert_eq!(rep.body["vitals"], json!({}));
    assert_eq!(env.post(&dr2, &format!("/v1/prescriptions/{rid}/repeat"), json!({})).await.code(), "draft_exists");
    assert_eq!(env.post(&dr2, &format!("/v1/prescriptions/{rid}/repeat"), json!({ "replace": true })).await.status, 201);
    assert_eq!(env.post(&dr2, &format!("{base}/draft/discard"), json!({})).await.body["discarded"], true);

    // Cancel: with a reason; it stays in the history.
    assert_eq!(env.post(&dr, &format!("/v1/prescriptions/{rid}/cancel"), json!({ "reason": "x" })).await.status, 400);
    assert_eq!(env.post(&nurse, &format!("/v1/prescriptions/{rid}/cancel"), json!({ "reason": "Wrong patient" })).await.status, 403);
    let c = env.post(&dr, &format!("/v1/prescriptions/{rid}/cancel"), json!({ "reason": "Changed the antibiotic" })).await;
    assert_eq!(c.status, 200, "{}", c.body);
    assert_eq!(c.body["alreadyDispensed"], 1);
    let hist = env.get(&dr, &base).await.body;
    assert_eq!(hist["prescriptions"][0]["status"], "cancelled");
    assert_eq!(hist["prescriptions"][0]["cancelReason"], "Changed the antibiotic");
    assert_eq!(env.post(&dr, &format!("/v1/prescriptions/{rid}/cancel"), json!({ "reason": "Again" })).await.code(), "not_issued");
    env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_prescription_needs_a_registration_number_and_something_written() {
    let env = Env::new(vec![]).await;
    let (dr, front) = (env.login("dr.demo").await, env.login("front.demo").await);
    let pid = arrive(&env, &front, "Meena").await;
    let base = format!("/v1/patients/{pid}/prescriptions");
    // Nothing written.
    assert_eq!(env.post(&dr, &format!("{base}/draft"), json!({ "complaints": "Cough" })).await.status, 200);
    let r = env.post(&dr, &format!("{base}/draft/issue"), json!({})).await;
    assert_eq!(r.code(), "not_ready");
    assert!(r.body["error"]["details"][0]["message"].as_str().unwrap().contains("at least one medicine"), "{}", r.body);
    // A brand without its composition.
    assert_eq!(env.post(&dr, &format!("{base}/draft"), json!({ "meds": [{ "brand": "Dolo 650" }] })).await.status, 200);
    let r = env.post(&dr, &format!("{base}/draft/issue"), json!({})).await;
    assert!(r.body["error"]["details"][0]["message"].as_str().unwrap().contains("composition"), "{}", r.body);
    // No registration number on the doctor's record.
    env.db.exec("UPDATE staff_profile SET registration_no = NULL WHERE user_id = (SELECT id FROM app_user WHERE username = 'dr.demo')", &[]).await.unwrap();
    assert_eq!(env.post(&dr, &format!("{base}/draft"), json!({ "advice": "Steam inhalation" })).await.status, 200);
    let r = env.post(&dr, &format!("{base}/draft/issue"), json!({})).await;
    assert_eq!(r.code(), "not_ready");
    assert!(r.body["error"]["details"][0]["message"].as_str().unwrap().contains("registration number"), "{}", r.body);
    assert_eq!(env.get(&dr, "/v1/rx/pad").await.body["problems"].as_array().unwrap().len(), 1);
    // The doctor enters it once; advice alone is then enough, and nothing goes to the pharmacy.
    assert_eq!(env.post(&dr, "/v1/rx/pad", json!({ "registrationNo": "G-12345", "qualification": "MBBS, MD", "council": "Gujarat Medical Council" })).await.status, 200);
    let ok = env.post(&dr, &format!("{base}/draft/issue"), json!({})).await;
    assert_eq!(ok.status, 201, "{}", ok.body);
    assert_eq!(ok.body["supply"], "none");
    assert_eq!(ok.body["printed"]["doctor"]["registrationNo"], "G-12345");
    assert_eq!(ok.body["automatic"]["sentToPharmacy"], false);
    env.close().await;
}
