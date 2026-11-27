// Med2a — records shared from the RADHA app: import a file made by RADHA, correct it, send it back.
// The fixture is a real .radha file produced by RADHA for its synthetic demo patient.
mod common;
use common::*;
use mohan_api::radha_share;
use serde_json::{Value, json};

const FILE: &str = include_str!("fixtures/radha-demo.radha");
const CODE: &str = include_str!("fixtures/radha-demo.code");

fn hba1c_index(rec: &Value) -> (usize, usize) {
    let reports = rec["payload"]["reports"].as_array().unwrap();
    for (i, r) in reports.iter().enumerate() {
        if r["date"] == "2024-03-12" {
            let j = r["rows"].as_array().unwrap().iter().position(|x| x["key"] == "hba1c").unwrap();
            return (i, j);
        }
    }
    panic!("2024 report not found");
}

#[tokio::test(flavor = "multi_thread")]
async fn import_edit_and_send_back() {
    let env = Env::new(vec![]).await;
    let dr = env.login("dr.demo").await;
    let nurse = env.login("nurse.demo").await;

    // Wrong code and wrong file are refused with readable messages.
    let bad = env.post(&dr, "/v1/radha/import", json!({ "file": FILE, "code": "AAAA-BBBB-CCCC" })).await;
    assert_eq!(bad.status, 422, "{}", bad.body);
    assert_eq!(bad.code(), "share_code");
    let not_share = env.post(&dr, "/v1/radha/import", json!({ "file": "{\"hello\":1}", "code": CODE })).await;
    assert_eq!(not_share.status, 400);

    // A nurse has no RADHA permissions; a doctor does.
    let denied = env.post(&nurse, "/v1/radha/import", json!({ "file": FILE, "code": CODE })).await;
    assert_eq!(denied.status, 403);

    let imp = env.post(&dr, "/v1/radha/import", json!({ "file": FILE, "code": CODE.to_lowercase(), "fileName": "demo.radha" })).await;
    assert_eq!(imp.status, 201, "{}", imp.body);
    let id = imp.body["id"].as_str().unwrap().to_string();
    // The same file twice gives the same record.
    let again = env.post(&dr, "/v1/radha/import", json!({ "file": FILE, "code": CODE })).await;
    assert_eq!(again.status, 200);
    assert_eq!(again.body["id"], id.as_str());
    assert_eq!(again.body["alreadyImported"], true);

    let list = env.get(&dr, "/v1/radha/records").await;
    assert_eq!(list.status, 200);
    let row = &list.body["records"][0];
    assert_eq!(row["patientName"], "Ramesh Kumar Patel");
    assert_eq!(row["reportCount"], 2);
    assert_eq!(row["latestReport"], "2024-03-12");

    let rec = env.get(&dr, &format!("/v1/radha/records/{id}")).await.body;
    assert_eq!(rec["version"], 1);
    assert!(rec["payload"]["patient"]["record"]["waistCm"].is_number());
    let (i, j) = hba1c_index(&rec);

    // Corrections: a lab value (same unit → standard value and status follow), notes, the clinical record, conditions.
    let edits = json!({ "version": 1, "note": "Reviewed in OPD", "edits": [
        { "path": format!("/reports/{i}/rows/{j}/rawValue"), "value": 5.4 },
        { "path": format!("/reports/{i}/doctorNotes"), "value": "Repeat HbA1c in 3 months." },
        { "path": "/patient/record/waistCm", "value": 97 },
        { "path": "/patient/medications", "value": "Metformin 500 mg twice daily" },
        { "path": "/patient/conditions/ckd", "value": true },
    ]});
    let ed = env.post(&dr, &format!("/v1/radha/records/{id}/edits"), edits.clone()).await;
    assert_eq!(ed.status, 200, "{}", ed.body);
    assert_eq!(ed.body["version"], 2);
    assert_eq!(ed.body["changed"], 5);
    // Sending the same changes against the old version is a conflict, not a silent overwrite.
    let stale = env.post(&dr, &format!("/v1/radha/records/{id}/edits"), edits).await;
    assert_eq!(stale.status, 409);
    // Fields outside the allowed list are refused.
    let refused = env.post(&dr, &format!("/v1/radha/records/{id}/edits"),
        json!({ "version": 2, "edits": [{ "path": "/patient/id", "value": "x" }, { "path": "/reports/0/rows/0/value", "value": 1 }] })).await;
    assert_eq!(refused.status, 400);
    assert_eq!(refused.body["error"]["details"].as_array().unwrap().len(), 2);

    let rec2 = env.get(&dr, &format!("/v1/radha/records/{id}")).await.body;
    let hb = &rec2["payload"]["reports"][i]["rows"][j];
    assert_eq!(hb["rawValue"], 5.4);
    assert_eq!(hb["value"], 5.4);
    assert_eq!(hb["status"], "normal");
    assert_eq!(hb["editedBy"], "doctor");
    let rev = &rec2["payload"]["revisions"][0];
    assert_eq!(rev["summary"], "Reviewed in OPD");
    assert_eq!(rev["by"]["app"], "MOHAN");
    assert_eq!(rev["changes"].as_array().unwrap().len(), 5);

    // Send back: a new file with a new code that decrypts to the corrected record.
    let ex = env.post(&dr, &format!("/v1/radha/records/{id}/export"), json!({})).await;
    assert_eq!(ex.status, 201, "{}", ex.body);
    let out: Value = serde_json::from_str(ex.body["file"].as_str().unwrap()).unwrap();
    assert_eq!(out["createdBy"]["role"], "doctor");
    assert!(!ex.body["file"].as_str().unwrap().contains("Ramesh"));
    let back = radha_share::decrypt(&out, ex.body["code"].as_str().unwrap()).unwrap();
    assert_eq!(back["from"]["app"], "MOHAN");
    assert_eq!(back["basedOn"], rec2["shareId"]);
    assert_eq!(back["reports"][i]["rows"][j]["rawValue"], 5.4);
    assert_eq!(back["patient"]["medications"], "Metformin 500 mg twice daily");

    // Every step is audited.
    assert_eq!(env.count("SELECT count(*) FROM audit_event WHERE action IN ('radha.import','radha.edit','radha.export')", &[]).await, 3);
    env.close().await;
}
