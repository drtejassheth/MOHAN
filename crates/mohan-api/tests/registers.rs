// Registers: the hospital's logbooks. One set of calls serves all of them; these tests cover access by section,
// checking of entries, numbering, due dates, statuses, history, patient papers and what a printed paper is given.
mod common;
use common::*;
use serde_json::{Value, json};

fn s(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or_else(|| panic!("{k} missing in {v}")).to_string()
}

fn day(offset: i64) -> String {
    (chrono::Utc::now().date_naive() + chrono::Duration::days(offset)).format("%Y-%m-%d").to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_register_is_kept_by_its_section() {
    let env = Env::new(vec![]).await;
    let (master, dr, front) = (env.login("master.demo").await, env.login("dr.demo").await, env.login("front.demo").await);
    // The master account sees every register; a doctor sees only those about patients they write papers for.
    let all = env.get(&master, "/v1/registers").await;
    assert_eq!(all.status, 200, "{}", all.body);
    assert_eq!(all.body["registers"].as_array().unwrap().len(), mohan_core::registers::REGISTERS.len());
    let mine: Vec<String> = env.get(&dr, "/v1/registers").await.body["registers"].as_array().unwrap().iter().map(|r| s(r, "code")).collect();
    assert!(mine.contains(&"certificate".to_string()) && mine.contains(&"consent".to_string()) && mine.contains(&"incident".to_string()), "{mine:?}");
    assert!(!mine.contains(&"equipment".to_string()) && !mine.contains(&"expense".to_string()), "{mine:?}");
    let one = env.get(&master, "/v1/registers?section=Mnt1a").await.body;
    assert_eq!(one["registers"].as_array().unwrap().len(), 1);
    assert_eq!(one["registers"][0]["name"], "Equipment");
    assert_eq!(one["registers"][0]["canWork"], true);
    assert_eq!(env.get(&dr, "/v1/registers/equipment").await.status, 403);
    assert_eq!(env.post(&dr, "/v1/registers/equipment", json!({ "data": { "name": "Monitor" } })).await.status, 403);
    assert_eq!(env.get(&master, "/v1/registers/no-such").await.status, 404);

    // Entries are checked against the register's description.
    let bad = env.post(&master, "/v1/registers/equipment", json!({ "data": { "serial": "X1", "nextService": "soon" } })).await;
    assert_eq!(bad.status, 400, "{}", bad.body);
    assert!(bad.body["error"]["details"].as_array().unwrap().len() >= 2, "{}", bad.body);
    assert_eq!(env.post(&master, "/v1/registers/equipment", json!({ "data": { "name": "Monitor" }, "status": "Lost" })).await.status, 400);
    assert_eq!(env.post(&master, "/v1/registers/equipment", json!({ "data": { "name": "Monitor" }, "patientId": uuid() })).await.status, 400, "not a patient register");

    let made = env.post(&master, "/v1/registers/equipment", json!({ "data": { "name": " Defibrillator ", "serial": "DF-77", "location": "Emergency", "nextService": day(5), "amcTill": day(40) }, "note": "Bought second-hand" })).await;
    assert_eq!(made.status, 201, "{}", made.body);
    let id = s(&made.body, "id");
    assert_eq!(made.body["title"], "Defibrillator");
    assert_eq!(made.body["status"], "In use");
    assert_eq!(made.body["dueOn"], json!(day(5)), "the earliest due date");
    assert!(made.body["number"].is_null());
    assert_eq!(made.body["history"][0]["kind"], "created");
    assert_eq!(made.body["history"][0]["note"], "Bought second-hand");
    let overdue = env.post(&master, "/v1/registers/equipment", json!({ "data": { "name": "Autoclave", "nextService": day(-3) } })).await;
    assert_eq!(overdue.status, 201, "{}", overdue.body);
    let far = env.post(&master, "/v1/registers/equipment", json!({ "data": { "name": "X-ray", "nextService": day(200) } })).await;
    assert_eq!(far.status, 201);

    let list = env.get(&master, "/v1/registers/equipment").await.body;
    assert_eq!(list["entries"].as_array().unwrap().len(), 3);
    assert_eq!(list["entries"][0]["title"], "Autoclave", "soonest due first");
    assert_eq!(env.get(&master, "/v1/registers/equipment?q=df-77").await.body["entries"].as_array().unwrap().len(), 1);
    let counts = env.get(&master, "/v1/registers?section=Mnt1a").await.body["registers"][0].clone();
    assert_eq!((counts["open"].clone(), counts["dueSoon"].clone(), counts["overdue"].clone()), (json!(3), json!(2), json!(1)));
    let due = env.get(&master, "/v1/registers/due").await.body;
    let titles: Vec<String> = due["due"].as_array().unwrap().iter().map(|d| s(d, "title")).collect();
    assert_eq!(titles, vec!["Autoclave", "Defibrillator"]);
    assert_eq!(due["due"][0]["registerName"], "Equipment");
    assert!(env.get(&front, "/v1/registers/due").await.body["due"].as_array().unwrap().is_empty(), "the front desk keeps no register with due dates");

    // Changing: the data, the status (with history), and closing takes the entry off the open list and the due list.
    let v = made.body["version"].as_i64().unwrap();
    let changed = env.post(&master, &format!("/v1/register-entries/{id}"), json!({ "data": { "name": "Defibrillator", "serial": "DF-77", "nextService": day(90) }, "version": v })).await;
    assert_eq!(changed.status, 200, "{}", changed.body);
    assert_eq!(changed.body["dueOn"], json!(day(90)));
    assert!(changed.body["data"]["location"].is_null(), "a field left out is cleared");
    let stale = env.post(&master, &format!("/v1/register-entries/{id}"), json!({ "status": "Under repair", "version": v })).await;
    assert_eq!((stale.status, stale.code()), (409, "changed_meanwhile"));
    assert_eq!(env.post(&master, &format!("/v1/register-entries/{id}"), json!({})).await.status, 400, "nothing to change");
    let closed = env.post(&master, &format!("/v1/register-entries/{id}"), json!({ "status": "Condemned", "note": "Beyond repair" })).await;
    assert_eq!(closed.status, 200, "{}", closed.body);
    assert_eq!(closed.body["closed"], true);
    let kinds: Vec<String> = closed.body["history"].as_array().unwrap().iter().map(|h| s(h, "kind")).collect();
    assert_eq!(kinds, vec!["created", "changed", "status"]);
    assert_eq!(closed.body["history"][2]["note"], "In use → Condemned. Beyond repair");
    assert_eq!(env.get(&master, "/v1/registers/equipment").await.body["entries"].as_array().unwrap().len(), 2);
    assert_eq!(env.get(&master, "/v1/registers/equipment?show=closed").await.body["entries"].as_array().unwrap().len(), 1);
    assert_eq!(env.get(&master, "/v1/registers/equipment?show=all").await.body["entries"].as_array().unwrap().len(), 3);
    assert_eq!(env.get(&dr, &format!("/v1/register-entries/{id}")).await.status, 403);
    assert_eq!(env.get(&master, &format!("/v1/register-entries/{}", uuid())).await.status, 404);
    assert!(env.count("SELECT count(*)::int FROM audit_event WHERE action IN ('register.add','register.change')", &[]).await >= 5);
    env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn papers_about_a_patient_are_numbered_and_printed_on_the_letterhead() {
    let env = Env::new(vec![]).await;
    let (dr, front, master) = (env.login("dr.demo").await, env.login("front.demo").await, env.login("master.demo").await);
    let a = env.post_idem(&front, "/v1/arrivals", json!({ "givenName": "Ramesh", "familyName": "Shah", "unit": "Med2a", "complaint": "Fever", "sexAdmin": "male", "ageYears": 42 })).await;
    assert_eq!(a.status, 201, "{}", a.body);
    let pid = s(&a.body, "patientId");

    // A doctor writes a certificate from the patient's page.
    assert_eq!(env.post(&dr, "/v1/registers/certificate", json!({ "data": { "kind": "Sick leave", "diagnosis": "Viral fever" } })).await.status, 400, "the patient is needed");
    assert_eq!(env.post(&dr, "/v1/registers/certificate", json!({ "data": { "kind": "Sick leave" }, "patientId": uuid() })).await.status, 404);
    let cert = env.post(&dr, "/v1/registers/certificate", json!({ "data": { "kind": "Sick leave", "diagnosis": "Viral fever", "from": "2026-12-24", "to": "2026-12-27" }, "patientId": pid })).await;
    assert_eq!(cert.status, 201, "{}", cert.body);
    assert!(s(&cert.body, "number").starts_with("CERT-"), "{}", cert.body["number"]);
    assert_eq!(cert.body["patientName"], "Ramesh Shah");
    assert_eq!(cert.body["print"]["title"], "Sick leave");
    assert!(s(&cert.body["print"], "wording").contains("{diagnosis}"));
    assert!(cert.body["print"]["hospital"]["name"].is_string());
    assert_eq!(cert.body["print"]["patient"]["name"], "Ramesh Shah");
    let second = env.post(&dr, "/v1/registers/certificate", json!({ "data": { "kind": "Fitness certificate", "from": "2026-12-28" }, "patientId": pid })).await;
    assert!(s(&second.body, "number").ends_with("00002"), "{}", second.body["number"]);
    let consent = env.post(&dr, "/v1/registers/consent", json!({ "data": { "kind": "Procedure or surgery", "procedure": "Appendicectomy", "doctor": "Mehta", "signer": "Ramesh Shah", "relation": "Self", "language": "Gujarati" }, "patientId": pid })).await;
    assert_eq!(consent.status, 201, "{}", consent.body);
    assert!(s(&consent.body, "number").starts_with("CON-"));
    assert_eq!(consent.body["print"]["sign"].as_array().unwrap().len(), 3);

    // The patient's papers: what this person may see, and where they may add.
    let papers = env.get(&dr, &format!("/v1/patients/{pid}/papers")).await;
    assert_eq!(papers.status, 200, "{}", papers.body);
    assert_eq!(papers.body["entries"].as_array().unwrap().len(), 3);
    assert_eq!(papers.body["entries"][0]["registerName"], "Consents");
    assert_eq!(papers.body["entries"][0]["prints"], true);
    let can_add: Vec<String> = papers.body["registers"].as_array().unwrap().iter().map(|r| s(r, "code")).collect();
    assert!(can_add.contains(&"certificate".to_string()) && can_add.contains(&"diet-order".to_string()) && !can_add.contains(&"claim".to_string()), "{can_add:?}");
    // The front desk writes no clinical papers; it can still report an incident about the patient.
    let fp = env.get(&front, &format!("/v1/patients/{pid}/papers")).await.body;
    assert!(fp["entries"].as_array().unwrap().is_empty());
    assert_eq!(fp["registers"].as_array().unwrap().iter().map(|r| s(r, "code")).collect::<Vec<_>>(), vec!["incident"]);
    let inc = env.post(&front, "/v1/registers/incident", json!({ "data": { "kind": "Fall", "date": "2026-12-24", "place": "Waiting hall", "what": "Slipped on a wet floor" }, "patientId": pid })).await;
    assert_eq!(inc.status, 201, "{}", inc.body);
    assert!(s(&inc.body, "number").starts_with("INC-"));
    assert_eq!(env.get(&front, &format!("/v1/register-entries/{}", s(&cert.body, "id"))).await.status, 403);
    // The medical records section sees the certificates and can search them by patient.
    let found = env.get(&master, "/v1/registers/certificate?q=ramesh").await.body;
    assert_eq!(found["entries"].as_array().unwrap().len(), 2);
    assert_eq!(found["entries"][0]["patientUhid"], a.body["uhid"]);
    // Cancelling a certificate keeps it on record.
    let gone = env.post(&dr, &format!("/v1/register-entries/{}", s(&cert.body, "id")), json!({ "status": "Cancelled", "note": "Wrong dates" })).await;
    assert_eq!((gone.status, gone.body["closed"].clone()), (200, json!(true)), "{}", gone.body);
    assert_eq!(env.get(&master, "/v1/registers/certificate").await.body["entries"].as_array().unwrap().len(), 1);
    env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn each_hospital_keeps_its_own_registers() {
    let env = Env::new(vec![]).await;
    let master = env.login("master.demo").await;
    let other = env.login_at("master.demo", "FAC-02").await;
    let made = env.post(&master, "/v1/registers/waste-log", json!({ "data": { "date": "2026-12-24", "yellow": 4.5, "red": 2, "collector": "City Waste Co" } })).await;
    assert_eq!(made.status, 201, "{}", made.body);
    assert_eq!(made.body["closed"], true, "a daily record is complete when written");
    assert_eq!(env.get(&master, "/v1/registers/waste-log?show=all").await.body["entries"].as_array().unwrap().len(), 1);
    assert!(env.get(&other, "/v1/registers/waste-log?show=all").await.body["entries"].as_array().unwrap().is_empty());
    assert_eq!(env.get(&other, &format!("/v1/register-entries/{}", s(&made.body, "id"))).await.status, 404);
    env.close().await;
}
