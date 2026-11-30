// Features from the wider OpenMRS family: chart, orders and results, pharmacy and stock, billing, theatre,
// forms, reminders, reports, FHIR export, staff and user administration — and the automatic steps between them.
mod common;
use common::*;
use serde_json::{Value, json};

fn s(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or_else(|| panic!("{k} missing in {v}")).to_string()
}

fn soon(mins: i64) -> String {
    (chrono::Utc::now() + chrono::Duration::minutes(mins)).to_rfc3339()
}

async fn arrive(env: &Env, tok: &str, body: Value) -> String {
    let r = env.post_idem(tok, "/v1/arrivals", body).await;
    assert_eq!(r.status, 201, "{}", r.body);
    s(&r.body, "patientId")
}

async fn open_bill(env: &Env, tok: &str, pid: &str) -> Value {
    let bills = env.get(tok, &format!("/v1/patients/{pid}/bills")).await.body;
    let id = bills["bills"].as_array().unwrap().iter().find(|b| b["status"] == "open").map(|b| s(b, "id")).expect("open bill");
    env.get(tok, &format!("/v1/bills/{id}")).await.body
}

#[tokio::test(flavor = "multi_thread")]
async fn chart_records_alert_and_search() {
    let env = Env::new(vec![]).await;
    let (dr, nurse, front, hk) = (env.login("dr.demo").await, env.login("nurse.demo").await, env.login("front.demo").await, env.login("hk.demo").await);
    let pid = arrive(&env, &front, json!({ "givenName": "Suneeta", "familyName": "Sharma", "unit": "Med2a", "complaint": "Fever", "phone": "98765 43210" })).await;

    // Sound-alike search and UHID check digit.
    let found = env.get(&front, "/v1/patients?q=Sunita").await.body;
    assert_eq!(found["patients"][0]["id"], pid.as_str());
    assert_eq!(found["patients"][0]["soundsLike"], true);
    let uhid = s(&env.get(&front, &format!("/v1/patients/{pid}")).await.body["patient"], "uhid");
    let last = uhid.chars().last().unwrap().to_digit(10).unwrap();
    let typo = format!("{}{}", &uhid[..uhid.len() - 1], (last + 1) % 10);
    assert_eq!(env.get(&front, &format!("/v1/patients?q={typo}")).await.body["uhidTypo"], true);

    // Vitals: critical SpO2 makes an urgent to-do for the OPD.
    let v = env.post(&nurse, &format!("/v1/patients/{pid}/vitals"), json!({ "bpSystolic": 150, "bpDiastolic": 95, "pulse": 110, "spo2": 86, "weightKg": 70, "heightCm": 175 })).await;
    assert_eq!(v.status, 201, "{}", v.body);
    assert_eq!(v.body["flags"]["spo2"], "critical");
    assert_eq!(v.body["flags"]["pulse"], "abnormal");
    assert_eq!(v.body["bmi"], 22.9);
    assert_eq!(env.post(&nurse, &format!("/v1/patients/{pid}/vitals"), json!({ "bpSystolic": 80, "bpDiastolic": 90 })).await.status, 400);
    let tasks = env.get(&nurse, "/v1/clinical-tasks?unit=Med2a").await.body;
    assert!(tasks["tasks"][0]["title"].as_str().unwrap().contains("Critical vital signs"));

    // Allergy, note with diagnoses → problem list, flag; banner shows them.
    assert_eq!(env.post(&dr, &format!("/v1/patients/{pid}/allergies"), json!({ "allergen": "Amoxicillin", "kind": "drug", "severity": "severe", "reaction": "Rash" })).await.status, 201);
    assert_eq!(env.post(&dr, &format!("/v1/patients/{pid}/allergies"), json!({ "allergen": "amoxicillin", "kind": "drug", "severity": "mild" })).await.code(), "duplicate_allergy");
    let n = env.post(&dr, &format!("/v1/patients/{pid}/notes"), json!({ "subjective": "Fever 3 days", "plan": "Check malaria and dengue", "diagnoses": ["Acute febrile illness", "Hypertension"] })).await;
    assert_eq!(n.status, 201, "{}", n.body);
    assert_eq!(n.body["problemsAdded"].as_array().unwrap().len(), 2);
    assert_eq!(env.post(&dr, &format!("/v1/patients/{pid}/flags"), json!({ "kind": "fall_risk" })).await.status, 201);
    let detail = env.get(&front, &format!("/v1/patients/{pid}")).await.body;
    let kinds: Vec<&str> = detail["flags"].as_array().unwrap().iter().map(|f| f["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, vec!["allergy", "fall_risk"]);

    // Vaccination with next dose → a reminder is queued (patient has a phone).
    let today = chrono::Utc::now().date_naive();
    let im = env.post(&nurse, &format!("/v1/patients/{pid}/immunizations"), json!({ "vaccine": "Tetanus toxoid", "doseNo": 1, "givenOn": today.to_string(), "nextDue": (today + chrono::Duration::days(30)).to_string() })).await;
    assert_eq!((im.status, im.body["reminderQueued"].as_bool()), (201, Some(true)));
    assert_eq!(env.get(&front, "/v1/messages?status=later").await.body["later"], 1);

    // Drug reaction (moderate) adds a drug allergy; body mark; file with checked content type.
    let r = env.post(&dr, &format!("/v1/patients/{pid}/reactions"), json!({ "drug": "Ibuprofen", "reaction": "Gastric pain", "severity": "moderate", "action": "stopped" })).await;
    assert_eq!(r.body["allergyAdded"], true);
    assert_eq!(env.post(&nurse, &format!("/v1/patients/{pid}/marks"), json!({ "view": "front", "x": 40.5, "y": 60, "label": "Abrasion left knee" })).await.status, 201);
    use base64::Engine;
    let png = base64::engine::general_purpose::STANDARD.encode([0x89, b'P', b'N', b'G', 1, 2, 3]);
    assert_eq!(env.post(&nurse, &format!("/v1/patients/{pid}/attachments"), json!({ "fileName": "x.png", "mimeType": "image/png", "dataBase64": png, "caption": "Old prescription" })).await.status, 201);
    let fake = base64::engine::general_purpose::STANDARD.encode(b"MZ not an image");
    assert_eq!(env.post(&nurse, &format!("/v1/patients/{pid}/attachments"), json!({ "fileName": "y.png", "mimeType": "image/png", "dataBase64": fake })).await.status, 400);

    let chart = env.get(&nurse, &format!("/v1/patients/{pid}/chart")).await.body;
    assert_eq!(chart["allergies"].as_array().unwrap().len(), 2);
    assert_eq!(chart["conditions"].as_array().unwrap().len(), 2);
    assert_eq!(chart["attachments"][0]["caption"], "Old prescription");
    let hits = env.get(&dr, &format!("/v1/patients/{pid}/chart/search?q=malaria")).await.body;
    assert_eq!(hits["hits"][0]["kind"], "note");
    assert_eq!(env.get(&hk, &format!("/v1/patients/{pid}/chart")).await.status, 403);
    assert_eq!(env.post(&front, &format!("/v1/patients/{pid}/vitals"), json!({ "pulse": 80 })).await.status, 403);
    env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn orders_results_pharmacy_stock_and_billing() {
    let env = Env::new(vec![]).await;
    let (dr, front, lab, rad, pharm, cash, nurse) = (
        env.login("dr.demo").await, env.login("front.demo").await, env.login("lab.demo").await, env.login("rad.demo").await,
        env.login("pharm.demo").await, env.login("bill.demo").await, env.login("nurse.demo").await,
    );
    let pid = arrive(&env, &front, json!({ "givenName": "Ravi", "unit": "Med2a", "complaint": "Weakness" })).await;
    // Arriving in OPD charged the consultation automatically.
    let b = open_bill(&env, &cash, &pid).await;
    assert_eq!(b["lines"][0]["description"], "OPD consultation");
    assert_eq!(b["bill"]["net"], 30000);

    // Lab: order (billed), duplicate refused, collect (sample no.), results with a critical potassium.
    let o = env.post(&dr, &format!("/v1/patients/{pid}/orders"), json!({ "kind": "lab", "conceptCode": "ELEC", "priority": "urgent" })).await;
    assert_eq!(o.status, 201, "{}", o.body);
    let oid = s(&o.body, "id");
    assert_eq!(env.post(&dr, &format!("/v1/patients/{pid}/orders"), json!({ "kind": "lab", "conceptCode": "ELEC" })).await.code(), "duplicate_order");
    assert_eq!(env.post(&nurse, &format!("/v1/patients/{pid}/orders"), json!({ "kind": "lab", "conceptCode": "CBC" })).await.status, 403);
    assert_eq!(env.get(&lab, "/v1/lab/worklist").await.body["counts"]["ordered"], 1);
    assert_eq!(env.post(&lab, &format!("/v1/orders/{oid}/results"), json!({ "values": [] })).await.code(), "not_collected");
    let c = env.post(&lab, &format!("/v1/orders/{oid}/collect"), json!({})).await;
    assert!(s(&c.body, "sampleNo").starts_with('S'));
    assert_eq!(env.post(&lab, &format!("/v1/orders/{oid}/results"), json!({ "values": [{ "code": "NA", "value": "138" }] })).await.status, 400, "every component needed");
    let r = env.post(&lab, &format!("/v1/orders/{oid}/results"), json!({ "values": [{ "code": "NA", "value": "138" }, { "code": "K", "value": "6.9" }] })).await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.body["critical"].as_array().unwrap().len(), 1);
    let tasks = env.get(&dr, "/v1/clinical-tasks?unit=Med2a").await.body;
    assert!(tasks["tasks"].as_array().unwrap().iter().any(|t| t["title"].as_str().unwrap().starts_with("Critical result")));
    let orders = env.get(&dr, &format!("/v1/patients/{pid}/orders")).await.body;
    let k = orders["orders"][0]["results"].as_array().unwrap().iter().find(|x| x["code"] == "K").unwrap().clone();
    assert_eq!(k["flag"], "critical_high");

    // A cancelled order's charge is withdrawn.
    let o2 = env.post(&dr, &format!("/v1/patients/{pid}/orders"), json!({ "kind": "lab", "conceptCode": "TROPI" })).await;
    assert_eq!(env.post(&dr, &format!("/v1/orders/{}/cancel", s(&o2.body, "id")), json!({ "reason": "Ordered in error" })).await.status, 200);

    // Imaging: schedule then report.
    let x = env.post(&dr, &format!("/v1/patients/{pid}/orders"), json!({ "kind": "imaging", "conceptCode": "XR-CHEST" })).await;
    let xid = s(&x.body, "id");
    assert_eq!(env.post(&rad, &format!("/v1/orders/{xid}/schedule"), json!({ "at": soon(30) })).await.status, 200);
    assert_eq!(env.post(&rad, &format!("/v1/orders/{xid}/report"), json!({ "findings": "Lungs clear. Heart size normal.", "impression": "Normal chest X-ray" })).await.status, 200);

    // Medicine: allergy warning, override with reason; quantity from dose × frequency × days.
    let drugs = env.get(&dr, "/v1/orderables").await.body["drugs"].as_array().unwrap().clone();
    let item = |code: &str| s(drugs.iter().find(|d| d["code"] == code).unwrap(), "id");
    assert_eq!(env.post(&dr, &format!("/v1/patients/{pid}/allergies"), json!({ "allergen": "Paracetamol", "kind": "drug", "severity": "mild" })).await.status, 201);
    let rx = json!({ "kind": "drug", "itemId": item("PCM-500"), "dose": 1, "doseUnit": "tab", "frequency": "TDS", "durationDays": 5 });
    assert_eq!(env.post(&dr, &format!("/v1/patients/{pid}/orders"), rx.clone()).await.code(), "allergy_warning");
    let mut rx2 = rx.clone();
    rx2["allergyOverride"] = json!("Mild intolerance only; benefit outweighs risk");
    let p = env.post(&dr, &format!("/v1/patients/{pid}/orders"), rx2).await;
    assert_eq!(p.status, 201, "{}", p.body);
    let rid = s(&p.body, "id");
    let q = env.get(&pharm, "/v1/pharmacy/queue").await.body;
    let row = q["orders"].as_array().unwrap().iter().find(|o| o["id"] == rid.as_str()).unwrap().clone();
    assert_eq!(row["quantity"], 15.0);
    assert_eq!(row["allergies"][0], "Paracetamol");

    // Partial dispense takes the soon-expiring batch first; the rest completes it. Stock and bill follow.
    let d1 = env.post(&pharm, &format!("/v1/orders/{rid}/dispense"), json!({ "quantity": 10 })).await;
    assert_eq!(d1.status, 200, "{}", d1.body);
    assert_eq!(d1.body["batches"][0]["batchNo"], "SYN-A");
    assert_eq!(d1.body["completed"], false);
    assert_eq!(env.post(&pharm, &format!("/v1/orders/{rid}/dispense"), json!({ "quantity": 6 })).await.status, 400);
    assert_eq!(env.post(&pharm, &format!("/v1/orders/{rid}/dispense"), json!({ "quantity": 5 })).await.body["completed"], true);
    let stock = env.get(&pharm, "/v1/stock").await.body;
    let pcm = stock["items"].as_array().unwrap().iter().find(|i| i["code"] == "PCM-500").unwrap().clone();
    assert_eq!(pcm["onHand"], 985.0);
    // Not enough unexpired stock → refused.
    let big = env.post(&dr, &format!("/v1/patients/{pid}/orders"), json!({ "kind": "drug", "itemId": item("ONDAN-4"), "dose": 4, "doseUnit": "mg", "frequency": "SOS", "quantity": 40 })).await;
    assert_eq!(env.post(&pharm, &format!("/v1/orders/{}/dispense", s(&big.body, "id")), json!({ "quantity": 40 })).await.code(), "insufficient_stock");

    // Bill: consult 300 + ELEC 450 + X-ray 400 + 15 × ₹2 paracetamol = ₹1,180 (troponin withdrawn).
    let b = open_bill(&env, &cash, &pid).await;
    assert_eq!(b["bill"]["net"], 118000, "{}", b);
    let bill_id = s(&b["bill"], "id");
    let line = s(b["lines"].as_array().unwrap().iter().find(|l| l["description"] == "OPD consultation").unwrap(), "id");
    assert_eq!(env.post(&cash, &format!("/v1/bill-lines/{line}/discount"), json!({ "amount": 100, "reason": "Senior citizen" })).await.status, 200);
    assert_eq!(env.post(&cash, &format!("/v1/bills/{bill_id}/payments"), json!({ "amount": 2000, "mode": "cash" })).await.status, 400, "more than due");
    assert_eq!(env.post(&cash, &format!("/v1/bills/{bill_id}/payments"), json!({ "amount": 500, "mode": "upi" })).await.status, 400, "UPI needs a reference");
    let pay = env.post(&cash, &format!("/v1/bills/{bill_id}/payments"), json!({ "amount": 1080, "mode": "upi", "reference": "UPI123456" })).await;
    assert_eq!((pay.status, pay.body["balance"].as_i64()), (201, Some(0)), "{}", pay.body);
    assert!(s(&pay.body, "receiptNo").starts_with("R-"));
    assert_eq!(env.post(&cash, &format!("/v1/bills/{bill_id}/void"), json!({ "reason": "Testing void" })).await.code(), "bill_has_payments");
    assert_eq!(env.post(&cash, &format!("/v1/bills/{bill_id}/finalize"), json!({})).await.status, 200);
    assert_eq!(env.get(&cash, "/v1/payments/summary").await.body["total"], 108000);
    assert_eq!(env.post(&front, &format!("/v1/bills/{bill_id}/payments"), json!({ "amount": 1, "mode": "cash" })).await.status, 403);

    // Stock: receive, issue to a section FEFO, count, reorder list.
    let store = env.login("store.demo").await;
    let ns = item("NS-500");
    assert_eq!(env.post(&store, "/v1/stock/receive", json!({ "itemId": ns, "batchNo": "ns-77", "expiryDate": "2030-01-01", "qty": 100, "supplier": "Synthetic Pharma" })).await.status, 201);
    let iss = env.post(&store, "/v1/stock/issue", json!({ "itemId": ns, "qty": 70, "unitCode": "Med1a" })).await;
    assert_eq!(iss.body["batches"][0]["batchNo"], "SYN-A", "{}", iss.body);
    assert_eq!(env.get(&store, &format!("/v1/stock/items/{ns}/ledger")).await.body["entries"][0]["kind"], "issue");
    let reorder = env.get(&store, "/v1/stock/reorder").await.body;
    assert!(reorder["items"].as_array().unwrap().iter().any(|i| i["code"] == "ONDAN-4"));
    env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn theatre_forms_reminders_reports_fhir_and_admin() {
    let env = Env::new(vec![]).await;
    let (dr, front, cmo, admin, auditor, nurse, mrd) = (
        env.login("dr.demo").await, env.login("front.demo").await, env.login("cmo.demo").await, env.login("admin.demo").await,
        env.login("auditor.demo").await, env.login("nurse.demo").await, env.login("mrd.demo").await,
    );
    let pid = arrive(&env, &front, json!({ "givenName": "Meena", "unit": "Med3a", "complaint": "Gallstones", "phone": "9000000001", "sexAdmin": "female", "ageYears": 45 })).await;
    let pid2 = arrive(&env, &front, json!({ "givenName": "Arjun", "unit": "Med2a", "complaint": "Hernia" })).await;

    // Theatre: book, clash refused, pre-op to-do made, start, finish → note + charge.
    let at = soon(240);
    let book = |p: &str, theatre: &str, start: &str| json!({ "patientId": p, "procedure": "Laparoscopic cholecystectomy", "theatre": theatre, "surgeon": "Dr Demo Physician",
        "anaesthesia": "general", "startsAt": start, "durationMin": 90 });
    let s1 = env.post(&dr, "/v1/theatre", book(&pid, "OT-1", &at)).await;
    assert_eq!(s1.status, 201, "{}", s1.body);
    assert_eq!(env.post(&dr, "/v1/theatre", book(&pid2, "OT-1", &soon(270))).await.code(), "theatre_busy");
    assert_eq!(env.post(&dr, "/v1/theatre", book(&pid, "OT-2", &soon(260))).await.code(), "patient_busy");
    assert_eq!(env.post(&front, "/v1/theatre", book(&pid2, "OT-2", &at)).await.status, 403);
    let sid = s(&s1.body, "id");
    assert_eq!(env.post(&dr, &format!("/v1/theatre/{sid}/finish"), json!({ "notes": "Uneventful" })).await.code(), "invalid_transition");
    assert_eq!(env.post(&dr, &format!("/v1/theatre/{sid}/start"), json!({})).await.status, 200);
    assert_eq!(env.post(&dr, &format!("/v1/theatre/{sid}/finish"), json!({ "notes": "Gall bladder removed. Uneventful." })).await.status, 200);
    let chart = env.get(&dr, &format!("/v1/patients/{pid}/chart")).await.body;
    assert_eq!(chart["notes"][0]["kind"], "procedure");
    assert!(chart["tasks"].as_array().unwrap().iter().any(|t| t["title"].as_str().unwrap().starts_with("Pre-op checks")));
    let bill = open_bill(&env, &env.login("bill.demo").await, &pid).await;
    assert!(bill["lines"].as_array().unwrap().iter().any(|l| l["description"].as_str().unwrap().starts_with("Theatre charges")));

    // Forms: design (draft), nurses cannot design, publish, fill with checks, back-entry by records.
    let fields = json!([
        { "key": "smoker", "label": "Smoker", "type": "yesno", "required": true },
        { "key": "cigs", "label": "Cigarettes a day", "type": "number", "min": 0, "max": 100 },
        { "key": "advice", "label": "Advice given", "type": "choice", "options": ["Quit", "Reduce", "None"] },
    ]);
    assert_eq!(env.post(&nurse, "/v1/forms", json!({ "name": "Tobacco screen", "fields": fields })).await.status, 403);
    let f = env.post(&cmo, "/v1/forms", json!({ "name": "Tobacco screen", "unitCode": "Med2a", "fields": fields })).await;
    assert_eq!(f.status, 201, "{}", f.body);
    let fid = s(&f.body, "id");
    let ans = json!({ "formId": fid, "answers": { "smoker": "yes", "cigs": 10, "advice": "Quit" } });
    assert_eq!(env.post(&nurse, &format!("/v1/patients/{pid2}/forms"), ans.clone()).await.code(), "form_not_published");
    assert_eq!(env.post(&cmo, &format!("/v1/forms/{fid}/publish"), json!({})).await.status, 200);
    assert_eq!(env.post(&nurse, &format!("/v1/patients/{pid2}/forms"), json!({ "formId": fid, "answers": { "cigs": 500 } })).await.status, 400);
    assert_eq!(env.post(&nurse, &format!("/v1/patients/{pid2}/forms"), ans).await.status, 201);
    assert_eq!(env.post(&mrd, &format!("/v1/patients/{pid}/forms"), json!({ "formId": fid, "answers": { "smoker": false }, "backEntry": true })).await.status, 201);
    let resp = env.get(&dr, &format!("/v1/patients/{pid2}/forms")).await.body;
    assert_eq!(resp["responses"][0]["answers"]["smoker"], true);

    // Reminders: booking queues one (patient has a phone); cancelling the booking cancels it.
    let a = env.post(&front, "/v1/appointments", json!({ "patientId": pid, "unitCode": "Med2a", "startsAt": soon(60 * 24 * 3), "durationMin": 15 })).await;
    assert_eq!(a.status, 201, "{}", a.body);
    let later = env.get(&front, "/v1/messages?status=later").await.body;
    assert!(later["messages"][0]["text"].as_str().unwrap().contains("Meena has an appointment"));
    assert_eq!(env.post(&front, &format!("/v1/appointments/{}/cancel", s(&a.body, "id")), json!({ "expectedVersion": 1, "reason": "Patient request" })).await.status, 200);
    assert_eq!(env.get(&front, "/v1/messages?status=later").await.body["later"], 0);
    assert_eq!(env.post(&front, "/v1/messages", json!({ "patientId": pid2, "text": "Please come for review" })).await.code(), "no_phone");
    let m = env.post(&front, "/v1/messages", json!({ "patientId": pid, "text": "Your reports are ready" })).await;
    assert_eq!(m.status, 201);
    let due = env.get(&front, "/v1/messages?status=due").await.body;
    let mid = s(&due["messages"][0], "id");
    assert_eq!(env.post(&front, &format!("/v1/messages/{mid}/sent"), json!({ "channel": "whatsapp" })).await.status, 200);
    assert_eq!(env.post(&front, &format!("/v1/messages/{mid}/sent"), json!({ "channel": "sms" })).await.code(), "not_queued");

    // Reports: summary, find patients (saved as a list), monthly DHIS2 figures.
    let sum = env.get(&auditor, "/v1/reports/summary").await;
    assert_eq!(sum.status, 200, "{}", sum.body);
    assert_eq!(sum.body["totals"]["operations"], 1);
    assert_eq!(env.get(&nurse, "/v1/reports/summary").await.status, 403);
    let co = env.post(&auditor, "/v1/reports/cohort", json!({ "sex": "female", "ageMin": 40, "inHospital": true, "saveAs": "Women over 40 in hospital" })).await;
    assert_eq!(co.status, 200, "{}", co.body);
    assert_eq!(co.body["patients"].as_array().unwrap().len(), 1);
    let lid = s(&co.body["savedList"], "id");
    assert_eq!(env.get(&dr, &format!("/v1/lists/{lid}")).await.body["members"][0]["label"], "Meena");
    let mon = env.get(&admin, "/v1/reports/monthly").await.body;
    assert_eq!(mon["orgUnit"], "FAC-01");
    assert!(mon["dataValues"].as_array().unwrap().iter().any(|d| d["dataElement"] == "MOHAN_SURGERIES" && d["value"] == "1"));

    // FHIR: a collection bundle with the patient, encounter and procedure note's data.
    let b = env.get(&dr, &format!("/v1/fhir/Patient/{pid}/everything")).await.body;
    assert_eq!(b["resourceType"], "Bundle");
    let types: Vec<&str> = b["entry"].as_array().unwrap().iter().map(|e| e["resource"]["resourceType"].as_str().unwrap()).collect();
    assert!(types.contains(&"Patient") && types.contains(&"Encounter"), "{types:?}");
    assert_eq!(env.get(&front, &format!("/v1/fhir/Patient/{pid}")).await.status, 403);

    // Staff and users: profile, roster, new user with a role, no self-lockout.
    let staff = env.get(&admin, "/v1/staff").await.body;
    let drid = s(staff["staff"].as_array().unwrap().iter().find(|x| x["username"] == "dr.demo").unwrap(), "id");
    assert_eq!(env.post(&admin, &format!("/v1/staff/{drid}/profile"), json!({ "cadre": "doctor", "registrationNo": "KMC-12345" })).await.status, 400, "needs council");
    assert_eq!(env.post(&admin, &format!("/v1/staff/{drid}/profile"), json!({ "cadre": "doctor", "council": "Karnataka Medical Council", "registrationNo": "KMC-12345",
        "validUntil": (chrono::Utc::now().date_naive() + chrono::Duration::days(20)).to_string() })).await.status, 200);
    let staff = env.get(&admin, "/v1/staff").await.body;
    assert_eq!(staff["staff"].as_array().unwrap().iter().find(|x| x["username"] == "dr.demo").unwrap()["expiringSoon"], true);
    let day = chrono::Utc::now().date_naive().to_string();
    assert_eq!(env.post(&admin, "/v1/roster", json!({ "userId": drid, "day": day, "shift": "night", "unitCode": "Med1a" })).await.status, 200);
    assert_eq!(env.get(&nurse, "/v1/roster").await.body["shifts"][0]["shift"], "night");
    assert_eq!(env.post(&nurse, "/v1/roster", json!({ "userId": drid, "day": day, "shift": "off" })).await.status, 403);
    let u = env.post(&admin, "/v1/admin/users", json!({ "username": "lab2.demo", "displayName": "Second Lab Tech", "roles": ["lab_tech"] })).await;
    assert_eq!(u.status, 201, "{}", u.body);
    assert_eq!(env.post(&admin, "/v1/admin/users", json!({ "username": "lab2.demo", "displayName": "Again", "roles": ["lab_tech"] })).await.code(), "duplicate_username");
    assert_eq!(env.post(&admin, "/v1/admin/users", json!({ "username": "x.demo", "displayName": "Master", "roles": ["dev_master"] })).await.status, 400);
    let me = s(&env.get(&admin, "/v1/me").await.body["user"], "id");
    assert_eq!(env.post(&admin, &format!("/v1/admin/users/{me}/roles"), json!({ "role": "sysadmin", "grant": false })).await.code(), "own_admin_role");
    assert_eq!(env.post(&admin, &format!("/v1/admin/users/{me}/status"), json!({ "status": "disabled" })).await.code(), "own_account");
    assert_eq!(env.get(&dr, "/v1/admin/users").await.status, 403);
    env.close().await;
}
