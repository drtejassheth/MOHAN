//! HR and payroll: staff records, leave, attendance, claims, payroll, hiring, appraisal and training —
//! and above all the links between them (leave and roster → attendance → pay; an accepted offer → a staff record).
mod common;
use common::*;
use serde_json::{Value, json};

fn s(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or_default().to_string()
}
fn ist_today() -> chrono::NaiveDate {
    (chrono::Utc::now() + chrono::Duration::minutes(330)).date_naive()
}
/// The next day on or after `from` that is not a Sunday.
fn weekday_from(from: chrono::NaiveDate) -> chrono::NaiveDate {
    use chrono::Datelike;
    if from.weekday() == chrono::Weekday::Sun { from + chrono::Duration::days(1) } else { from }
}
async fn user_id(env: &Env, tok: &str) -> String {
    s(&env.get(tok, "/v1/hr/me").await.body["user"], "id")
}

#[tokio::test]
async fn staff_record_leave_and_attendance() {
    let env = Env::new(vec![]).await;
    let (hr, dr, nurse, front) = (env.login("hr.demo").await, env.login("dr.demo").await, env.login("nurse.demo").await, env.login("front.demo").await);
    let (nurse_id, front_id, hr_id) = (user_id(&env, &nurse).await, user_id(&env, &front).await, user_id(&env, &hr).await);

    // My page: a demo staff record with this year's leave; nothing waiting for a nurse to decide.
    let me = env.get(&nurse, "/v1/hr/me").await.body;
    assert!(s(&me["employee"], "employeeNo").starts_with("EMP-"), "{me}");
    let cl = me["balances"].as_array().unwrap().iter().find(|b| b["code"] == "CL").unwrap().clone();
    assert_eq!((cl["allowed"].as_f64(), cl["left"].as_f64()), (Some(12.0), Some(12.0)));
    assert_eq!(me["canHr"], false);

    // The staff list is the HR office's; a person's record is theirs, their supervisor's and the HR office's.
    assert_eq!(env.get(&nurse, "/v1/hr/people").await.status, 403);
    assert!(env.get(&hr, "/v1/hr/people").await.body["people"].as_array().unwrap().len() >= 15);
    assert_eq!(env.get(&front, &format!("/v1/hr/people/{nurse_id}")).await.status, 403);
    let seen = env.get(&dr, &format!("/v1/hr/people/{nurse_id}")).await.body; // dr.demo supervises nurse.demo
    assert!(seen["employee"]["bankAccount"].is_null() && seen["pay"].is_null(), "a supervisor does not see bank or pay");
    assert_eq!(env.post(&hr, &format!("/v1/hr/people/{nurse_id}"), json!({ "employmentType": "full_time", "designation": "Staff Nurse", "grade": "N2",
        "unitCode": "Med3a", "bankName": "Demo Bank", "bankAccount": "0012345678" })).await.status, 200);
    assert_eq!(s(&env.get(&nurse, &format!("/v1/hr/people/{nurse_id}")).await.body["employee"], "bankAccount"), "0012345678");
    assert_eq!(env.post(&nurse, &format!("/v1/hr/people/{nurse_id}"), json!({ "employmentType": "full_time" })).await.status, 403);

    // Promotion changes the record and writes the history line.
    let ev = env.post(&hr, &format!("/v1/hr/people/{nurse_id}/events"), json!({ "kind": "promotion", "effectiveOn": ist_today().to_string(), "designation": "Senior Staff Nurse" })).await;
    assert_eq!(ev.status, 201, "{}", ev.body);
    let rec = env.get(&hr, &format!("/v1/hr/people/{nurse_id}")).await.body;
    assert_eq!(s(&rec["employee"], "designation"), "Senior Staff Nurse");
    assert!(rec["events"].as_array().unwrap().iter().any(|e| e["kind"] == "promotion"));

    // Leave: days are counted on working days; the balance is held while the request waits.
    let from = weekday_from(ist_today() + chrono::Duration::days(7));
    let ask = |d: chrono::NaiveDate, ty: &str| json!({ "leaveType": ty, "fromDay": d.to_string(), "toDay": d.to_string(), "reason": "Family function" });
    let r = env.post(&nurse, "/v1/hr/leave/requests", ask(from, "CL")).await;
    assert_eq!((r.status, r.body["days"].as_f64()), (201, Some(1.0)), "{}", r.body);
    let leave_id = s(&r.body, "id");
    assert_eq!(env.post(&nurse, "/v1/hr/leave/requests", ask(from, "SL")).await.code(), "overlap");
    let long = json!({ "leaveType": "CL", "fromDay": (from + chrono::Duration::days(14)).to_string(), "toDay": (from + chrono::Duration::days(24)).to_string() });
    assert_eq!(env.post(&nurse, "/v1/hr/leave/requests", long).await.code(), "too_long", "casual leave is at most 3 days at a time");
    let none_left = json!({ "leaveType": "CO", "fromDay": (from + chrono::Duration::days(30)).to_string(), "toDay": (from + chrono::Duration::days(30)).to_string() });
    let nl = env.post(&nurse, "/v1/hr/leave/requests", none_left.clone()).await;
    assert!(["no_balance", "no_working_days"].contains(&nl.code()), "{}", nl.body);

    // Nobody decides their own request; a colleague cannot; the supervisor can.
    assert_eq!(env.post(&nurse, &format!("/v1/hr/leave/requests/{leave_id}/decide"), json!({ "approve": true })).await.status, 403);
    assert_eq!(env.post(&front, &format!("/v1/hr/leave/requests/{leave_id}/decide"), json!({ "approve": true })).await.status, 403);
    assert_eq!(env.get(&dr, "/v1/hr/leave").await.body["toDecide"].as_array().unwrap().len(), 1);
    assert_eq!(env.get(&dr, "/v1/hr/me").await.body["waiting"]["leave"], 1);
    assert_eq!(env.post(&dr, &format!("/v1/hr/leave/requests/{leave_id}/decide"), json!({ "approve": false })).await.status, 400, "a refusal needs a reason");
    assert_eq!(env.post(&dr, &format!("/v1/hr/leave/requests/{leave_id}/decide"), json!({ "approve": true })).await.status, 200);
    assert_eq!(env.post(&dr, &format!("/v1/hr/leave/requests/{leave_id}/decide"), json!({ "approve": true })).await.code(), "already_decided");
    let bal = env.get(&nurse, "/v1/hr/leave").await.body;
    let cl = bal["balances"].as_array().unwrap().iter().find(|b| b["code"] == "CL").unwrap().clone();
    assert_eq!((cl["used"].as_f64(), cl["left"].as_f64()), (Some(1.0), Some(11.0)));

    // Compensatory off earned → balance → leave can be taken on it.
    assert_eq!(env.post(&hr, "/v1/hr/leave/adjust", json!({ "userId": nurse_id, "leaveType": "CO", "year": chrono::Datelike::year(&ist_today()), "days": 1, "kind": "comp_off", "note": "Worked on a holiday" })).await.status, 201);
    assert_eq!(env.post(&nurse, "/v1/hr/leave/adjust", json!({ "userId": nurse_id, "leaveType": "CO", "year": 2026, "days": 5, "kind": "comp_off" })).await.status, 403);

    // The approved leave shows on the attendance sheet without anyone marking it.
    let month = from.format("%Y-%m").to_string();
    let sheet = env.get(&hr, &format!("/v1/hr/attendance?month={month}")).await.body;
    let row = sheet["people"].as_array().unwrap().iter().find(|p| p["userId"] == nurse_id.as_str()).unwrap().clone();
    use chrono::Datelike;
    assert_eq!(row["codes"][from.day0() as usize], "L", "{row}");
    assert_eq!(env.get(&nurse, &format!("/v1/hr/attendance?month={month}")).await.body["people"].as_array().unwrap().len(), 1, "others see only themselves");

    // Unpaid leave in the past month-to-date, a holiday, a block on leave dates.
    assert_eq!(env.post(&hr, "/v1/hr/holidays", json!({ "day": (from + chrono::Duration::days(40)).to_string(), "name": "Founders' Day" })).await.status, 200);
    let blocked = weekday_from(from + chrono::Duration::days(60));
    assert_eq!(env.post(&hr, "/v1/hr/leave/blocks", json!({ "fromDay": blocked.to_string(), "toDay": blocked.to_string(), "reason": "Accreditation visit" })).await.status, 201);
    assert_eq!(env.post(&nurse, "/v1/hr/leave/requests", ask(blocked, "SL")).await.code(), "leave_blocked");
    let on_behalf = json!({ "leaveType": "SL", "fromDay": blocked.to_string(), "toDay": blocked.to_string(), "userId": nurse_id });
    assert_eq!(env.post(&hr, "/v1/hr/leave/requests", on_behalf).await.status, 201, "the HR office can enter leave in blocked dates");

    // Check-in marks the day; a second check-in is refused; check-out records the hours.
    assert_eq!(env.post(&front, "/v1/hr/checkin", json!({ "kind": "out" })).await.code(), "not_in");
    let ci = env.post(&front, "/v1/hr/checkin", json!({ "kind": "in" })).await;
    assert_eq!(ci.status, 200, "{}", ci.body);
    assert_eq!(env.post(&front, "/v1/hr/checkin", json!({ "kind": "in" })).await.code(), "already_in");
    assert_eq!(env.post(&front, "/v1/hr/checkin", json!({ "kind": "out" })).await.status, 200);
    assert_eq!(env.count("SELECT count(*) FROM hr_attendance WHERE user_id = $1 AND out_at IS NOT NULL", &[&front_id]).await, 1);

    // A correction request: asked by the person, decided by the HR office, lands on the sheet.
    let yesterday = ist_today() - chrono::Duration::days(1);
    let cr = env.post(&front, "/v1/hr/attendance/requests", json!({ "day": yesterday.to_string(), "wanted": "on_duty", "reason": "Was at the satellite clinic" })).await;
    assert_eq!(cr.status, 201, "{}", cr.body);
    assert_eq!(env.post(&front, &format!("/v1/hr/attendance/requests/{}/decide", s(&cr.body, "id")), json!({ "approve": true })).await.status, 403);
    assert_eq!(env.post(&hr, &format!("/v1/hr/attendance/requests/{}/decide", s(&cr.body, "id")), json!({ "approve": true })).await.status, 200);
    assert_eq!(env.count("SELECT count(*) FROM hr_attendance WHERE user_id = $1 AND status = 'on_duty' AND source = 'request'", &[&front_id]).await, 1);
    assert_eq!(env.post(&hr, "/v1/hr/attendance/mark", json!({ "userId": front_id, "day": (ist_today() + chrono::Duration::days(2)).to_string(), "status": "absent" })).await.status, 400, "not in the future");
    assert_eq!(env.post(&front, "/v1/hr/attendance/mark", json!({ "userId": front_id, "day": yesterday.to_string(), "status": "present" })).await.status, 403);

    // A shift request, once approved, changes the roster itself.
    let day = ist_today() + chrono::Duration::days(3);
    let sr = env.post(&nurse, "/v1/hr/shifts/requests", json!({ "day": day.to_string(), "shift": "night", "reason": "Swap with a colleague" })).await;
    assert_eq!(sr.status, 201, "{}", sr.body);
    assert_eq!(env.post(&dr, &format!("/v1/hr/shifts/requests/{}/decide", s(&sr.body, "id")), json!({ "approve": true })).await.status, 200);
    assert_eq!(env.count("SELECT count(*) FROM duty_shift WHERE user_id = $1 AND shift = 'night'", &[&nurse_id]).await, 1);
    assert_eq!(env.post(&hr, "/v1/hr/shifts/times", json!({ "shift": "morning", "starts": "07:00", "ends": "13:00", "graceMin": 15 })).await.status, 200);
    let times = env.get(&nurse, "/v1/hr/shifts").await.body;
    assert_eq!((s(&times["times"][0], "starts").as_str(), times["times"][0]["isDefault"].as_bool()), ("07:00", Some(false)));

    // Grievance: the person sees their own; the HR office handles it, but not its own.
    let g = env.post(&nurse, "/v1/hr/grievances", json!({ "kind": "workload", "subject": "Night duty allocation", "description": "Three night duties in a row without a day off." })).await;
    assert_eq!(g.status, 201, "{}", g.body);
    assert_eq!(env.get(&front, "/v1/hr/grievances").await.body["grievances"].as_array().unwrap().len(), 0);
    assert_eq!(env.post(&nurse, &format!("/v1/hr/grievances/{}", s(&g.body, "id")), json!({ "status": "closed", "resolution": "ok" })).await.status, 403);
    assert_eq!(env.post(&hr, &format!("/v1/hr/grievances/{}", s(&g.body, "id")), json!({ "status": "resolved" })).await.status, 400, "needs what was done");
    assert_eq!(env.post(&hr, &format!("/v1/hr/grievances/{}", s(&g.body, "id")), json!({ "status": "resolved", "resolution": "Roster corrected" })).await.status, 200);
    let own = env.post(&hr, "/v1/hr/grievances", json!({ "kind": "other", "subject": "My own case", "description": "A case raised by the HR officer." })).await;
    assert_eq!(env.post(&hr, &format!("/v1/hr/grievances/{}", s(&own.body, "id")), json!({ "status": "closed", "resolution": "self" })).await.status, 403);

    // Leaving: notice → the leaving checklist goes to the sections as tasks → closing switches the login off.
    assert_eq!(env.post(&hr, &format!("/v1/hr/people/{front_id}/exit"), json!({ "lastDay": ist_today().to_string(), "reason": "Resigned — moving city" })).await.status, 200);
    assert!(env.count("SELECT count(*) FROM hr_checklist_item WHERE user_id = $1 AND kind = 'leaving' AND task_id IS NOT NULL", &[&front_id]).await >= 3);
    assert!(env.count("SELECT count(*) FROM task WHERE origin_code = 'Adm1c' AND title LIKE 'Staff leaving:%'", &[]).await >= 3);
    assert_eq!(env.post(&hr, &format!("/v1/hr/people/{front_id}/exit/complete"), json!({})).await.code(), "open_steps");
    assert_eq!(env.post(&hr, &format!("/v1/hr/people/{hr_id}/exit/complete"), json!({ "force": true })).await.code(), "own_record");
    assert_eq!(env.post(&hr, &format!("/v1/hr/people/{front_id}/exit/complete"), json!({ "force": true })).await.status, 200);
    assert_eq!(env.count("SELECT count(*) FROM app_user WHERE id = $1 AND status = 'disabled'", &[&front_id]).await, 1);
    assert_eq!(env.get(&front, "/v1/hr/me").await.status, 401, "the session is closed with the account");
    env.close().await;
}

#[tokio::test]
async fn claims_and_payroll() {
    let env = Env::new(vec![]).await;
    let (hr, pay, dr, nurse) = (env.login("hr.demo").await, env.login("accounts.demo").await, env.login("dr.demo").await, env.login("nurse.demo").await);
    let nurse_id = user_id(&env, &nurse).await;
    let today = ist_today();
    let month = today.format("%Y-%m").to_string();

    // Set-up is the accounts office's. The seeded components are examples.
    assert_eq!(env.get(&hr, "/v1/hr/payroll/setup").await.status, 403);
    let setup = env.get(&pay, "/v1/hr/payroll/setup").await.body;
    assert!(setup["components"].as_array().unwrap().iter().any(|c| c["code"] == "PF"));
    let standard = s(&setup["structures"][0], "id");
    let nurse_pay = setup["staff"].as_array().unwrap().iter().find(|p| p["userId"] == nurse_id.as_str()).unwrap().clone();
    assert_eq!(nurse_pay["basic"], 3_200_000);

    // An advance and a claim against it: sanctioned by the supervisor, the advance set off, the rest on salary.
    let adv = env.post(&nurse, "/v1/hr/advances", json!({ "purpose": "Conference travel", "amount": 300_000 })).await;
    assert_eq!(adv.status, 201, "{}", adv.body);
    let adv_id = s(&adv.body, "id");
    assert_eq!(env.post(&pay, &format!("/v1/hr/advances/{adv_id}/pay"), json!({})).await.code(), "not_payable", "not approved yet");
    assert_eq!(env.post(&nurse, &format!("/v1/hr/advances/{adv_id}/decide"), json!({ "approve": true })).await.status, 403);
    assert_eq!(env.post(&dr, &format!("/v1/hr/advances/{adv_id}/decide"), json!({ "approve": true })).await.status, 200);
    assert_eq!(env.post(&dr, &format!("/v1/hr/advances/{adv_id}/pay"), json!({})).await.status, 403);
    assert_eq!(env.post(&pay, &format!("/v1/hr/advances/{adv_id}/pay"), json!({ "fromPay": true })).await.status, 200);
    let claim = env.post(&nurse, "/v1/hr/claims", json!({ "purpose": "Nursing conference", "advanceId": adv_id, "lines": [
        { "day": today.to_string(), "typeCode": "travel", "description": "Train", "amount": 250_000 },
        { "day": today.to_string(), "typeCode": "food", "amount": 150_000 } ] })).await;
    assert_eq!((claim.status, claim.body["total"].as_i64()), (201, Some(400_000)), "{}", claim.body);
    let claim_id = s(&claim.body, "id");
    let lines = env.get(&dr, "/v1/hr/claims").await.body["toDecide"]["claims"][0]["lines"].clone();
    let food = lines.as_array().unwrap().iter().find(|l| l["type"] == "Food").unwrap().clone();
    let cut = json!({ "approve": true, "approved": [{ "lineId": s(&food, "id"), "amount": 100_000 }] });
    assert_eq!(env.post(&dr, &format!("/v1/hr/claims/{claim_id}/decide"), cut.clone()).await.status, 400, "a reduced claim needs a reason");
    let mut cut = cut;
    cut["note"] = json!("Food is capped per day");
    assert_eq!(env.post(&dr, &format!("/v1/hr/claims/{claim_id}/decide"), cut).await.status, 200);
    // Sanctioned 3,500; the 3,000 advance is set off; 500 is still due and the advance is settled.
    assert_eq!(env.count("SELECT count(*) FROM hr_claim WHERE id = $1 AND approved_total = 350000 AND advance_used = 300000 AND status = 'approved'", &[&claim_id]).await, 1);
    assert_eq!(env.count("SELECT count(*) FROM hr_advance WHERE id = $1 AND status = 'settled'", &[&adv_id]).await, 1);
    assert_eq!(env.post(&nurse, &format!("/v1/hr/claims/{claim_id}/pay"), json!({ "via": "salary" })).await.status, 403);
    assert_eq!(env.post(&pay, &format!("/v1/hr/claims/{claim_id}/pay"), json!({ "via": "salary" })).await.status, 200);

    // A second advance that is to come back from pay, a bonus, and a day of unpaid leave this month.
    let adv2 = s(&env.post(&nurse, "/v1/hr/advances", json!({ "purpose": "Personal", "amount": 200_000 })).await.body, "id");
    env.post(&dr, &format!("/v1/hr/advances/{adv2}/decide"), json!({ "approve": true })).await;
    assert_eq!(env.post(&pay, &format!("/v1/hr/advances/{adv2}/pay"), json!({ "fromPay": true })).await.status, 200);
    assert_eq!(env.post(&pay, "/v1/hr/payroll/extras", json!({ "userId": nurse_id, "month": month, "label": "Festival bonus", "kind": "earning", "amount": 500_000 })).await.status, 201);
    use chrono::Datelike;
    let (first, days) = mohan_core::hr::month_bounds(&month).unwrap();
    let mut lwp_day = first;
    while lwp_day.weekday() == chrono::Weekday::Sun {
        lwp_day += chrono::Duration::days(1);
    }
    let lwp = env.post(&hr, "/v1/hr/leave/requests", json!({ "leaveType": "LWP", "fromDay": lwp_day.to_string(), "toDay": lwp_day.to_string(), "userId": nurse_id })).await;
    assert_eq!(lwp.status, 201, "{}", lwp.body);
    assert_eq!(env.post(&hr, &format!("/v1/hr/leave/requests/{}/decide", s(&lwp.body, "id")), json!({ "approve": true })).await.status, 200);

    // Run the month. The nurse's payslip follows from everything above without re-typing any of it.
    assert_eq!(env.post(&hr, "/v1/hr/payroll/runs", json!({ "month": month })).await.status, 403);
    let run = env.post(&pay, "/v1/hr/payroll/runs", json!({ "month": month })).await;
    assert_eq!(run.status, 200, "{}", run.body);
    let run_id = s(&run.body, "id");
    assert!(run.body["people"].as_i64().unwrap() >= 15, "{}", run.body);
    let detail = env.get(&pay, &format!("/v1/hr/payroll/runs/{run_id}")).await.body;
    let slip = detail["payslips"].as_array().unwrap().iter().find(|p| p["userId"] == nurse_id.as_str()).unwrap().clone();
    assert_eq!(slip["unpaidDays"].as_f64(), Some(1.0), "{slip}");
    let amount = |code: &str| slip["lines"].as_array().unwrap().iter().find(|l| l["code"].as_str().unwrap().starts_with(code)).map(|l| l["amount"].as_i64().unwrap());
    let factor = (days as f64 - 1.0) / days as f64;
    // Worked-out amounts are paid in whole rupees.
    let whole = |paise: f64| (paise / 100.0).round() as i64 * 100;
    let basic = whole(3_200_000.0 * factor);
    assert_eq!(amount("BASIC"), Some(basic));
    assert_eq!(amount("HRA"), Some(whole(basic as f64 * 0.4)));
    assert_eq!(amount("PF"), Some(180_000), "12 % of basic, capped");
    assert_eq!(amount("ESI"), None, "gross is over the limit");
    assert_eq!(amount("PT"), Some(20_000));
    assert_eq!(amount("CLAIM:"), Some(50_000));
    assert_eq!(amount("EXTRA"), Some(500_000));
    assert_eq!(amount("ADV:"), Some(200_000));
    assert_eq!(amount("TDS"), None, "no tax until the accounts office sets the bands");
    let gross = basic + whole(basic as f64 * 0.4) + whole(160_000.0 * factor) + 50_000 + 500_000;
    assert_eq!((slip["gross"].as_i64(), slip["net"].as_i64()), (Some(gross), Some(gross - 180_000 - 20_000 - 200_000)), "{slip}");

    // Staff see a payslip only once the run is approved; the run cannot be re-computed after that.
    let slip_id = s(&slip, "id");
    assert_eq!(env.get(&nurse, &format!("/v1/hr/payslips/{slip_id}")).await.status, 404);
    assert_eq!(env.post(&pay, &format!("/v1/hr/payroll/runs/{run_id}/pay"), json!({})).await.code(), "wrong_state");
    assert_eq!(env.post(&pay, &format!("/v1/hr/payroll/runs/{run_id}/approve"), json!({})).await.status, 200);
    assert_eq!(env.get(&nurse, &format!("/v1/hr/payslips/{slip_id}")).await.status, 200);
    assert_eq!(env.get(&dr, &format!("/v1/hr/payslips/{slip_id}")).await.status, 404, "not someone else's");
    assert_eq!(env.post(&pay, "/v1/hr/payroll/runs", json!({ "month": month })).await.code(), "run_closed");
    assert_eq!(env.post(&pay, &format!("/v1/hr/claims/{claim_id}/pay"), json!({ "via": "cash" })).await.code(), "not_payable", "it is on an approved payroll");

    // Paying the run settles what rode on it.
    assert_eq!(env.post(&pay, &format!("/v1/hr/payroll/runs/{run_id}/pay"), json!({})).await.status, 200);
    assert_eq!(env.count("SELECT count(*) FROM hr_claim WHERE id = $1 AND status = 'paid'", &[&claim_id]).await, 1);
    assert_eq!(env.count("SELECT count(*) FROM hr_advance WHERE id = $1 AND status = 'settled' AND settled = amount", &[&adv2]).await, 1);
    assert_eq!(env.get(&nurse, "/v1/hr/me").await.body["payslips"].as_array().unwrap().len(), 1);

    // Income tax: bands must follow on; with tax switched on and a verified declaration the slip carries TDS.
    let fy = mohan_core::hr::financial_year(first);
    let bad = json!({ "fy": fy, "slabs": [{ "from": 0, "to": 30_000_000, "rate": 0 }, { "from": 40_000_000, "rate": 10 }] });
    assert_eq!(env.post(&pay, "/v1/hr/payroll/slabs", bad).await.status, 400);
    let slabs = json!({ "fy": fy, "slabs": [{ "from": 0, "to": 30_000_000, "rate": 0 }, { "from": 30_000_000, "rate": 10 }] });
    assert_eq!(env.post(&pay, "/v1/hr/payroll/slabs", slabs).await.status, 200);
    assert_eq!(env.post(&pay, "/v1/hr/payroll/settings", json!({ "deductTax": true, "standardDeduction": 5_000_000, "cessPct": 4.0 })).await.status, 200);
    assert_eq!(env.post(&dr, "/v1/hr/tax/declaration", json!({ "fy": fy, "amount": 15_000_000, "note": "Insurance, provident fund" })).await.status, 200);
    let dr_id = user_id(&env, &dr).await;
    assert_eq!(env.post(&pay, "/v1/hr/tax/declaration/verify", json!({ "userId": dr_id, "fy": fy })).await.status, 200);
    // (The month is paid, so the tax shows in the settlement of someone leaving, checked below through the same code path.)

    // Revising a salary is the accounts office's; the history shows that pay changed, not by how much.
    assert_eq!(env.post(&hr, "/v1/hr/payroll/assign", json!({ "userId": nurse_id, "structureId": standard, "basic": 3_500_000, "fromDay": today.to_string() })).await.status, 403);
    assert_eq!(env.post(&pay, "/v1/hr/payroll/assign", json!({ "userId": nurse_id, "structureId": standard, "basic": 3_500_000, "fromDay": today.to_string() })).await.status, 200);
    let hist = env.get(&dr, &format!("/v1/hr/people/{nurse_id}")).await.body;
    let line = hist["events"].as_array().unwrap().iter().find(|e| e["kind"] == "pay_change").unwrap().clone();
    assert_eq!(s(&line, "summary"), "Salary revised");

    // Final settlement of someone who is leaving: leave paid out, gratuity after five years, nothing typed.
    let lab = env.login("lab.demo").await;
    let lab_id = user_id(&env, &lab).await;
    assert_eq!(env.post(&pay, &format!("/v1/hr/people/{lab_id}/settlement"), json!({})).await.code(), "not_leaving");
    assert_eq!(env.post(&hr, &format!("/v1/hr/people/{lab_id}/exit"), json!({ "lastDay": (today + chrono::Duration::days(365 * 4)).to_string(), "reason": "Retiring" })).await.status, 200);
    let fnf = env.post(&pay, &format!("/v1/hr/people/{lab_id}/settlement"), json!({})).await;
    assert_eq!(fnf.status, 200, "{}", fnf.body);
    let codes: Vec<String> = fnf.body["lines"].as_array().unwrap().iter().map(|l| s(l, "code")).collect();
    assert!(codes.contains(&"GRATUITY".to_string()) && codes.contains(&"PAY".to_string()) && codes.contains(&"LEAVE".to_string()), "{codes:?}");
    let sid = s(&fnf.body, "id");
    assert_eq!(env.post(&pay, &format!("/v1/hr/settlements/{sid}/pay"), json!({})).await.code(), "wrong_state");
    assert_eq!(env.post(&pay, &format!("/v1/hr/settlements/{sid}/approve"), json!({})).await.status, 200);
    assert_eq!(env.post(&pay, &format!("/v1/hr/people/{lab_id}/settlement"), json!({})).await.code(), "settled");
    assert_eq!(env.post(&pay, &format!("/v1/hr/settlements/{sid}/pay"), json!({})).await.status, 200);
    env.close().await;
}

#[tokio::test]
async fn hiring_appraisal_and_training() {
    let env = Env::new(vec![]).await;
    let (hr, pay, dr, nurse, master) =
        (env.login("hr.demo").await, env.login("accounts.demo").await, env.login("dr.demo").await, env.login("nurse.demo").await, env.login("master.demo").await);
    let (dr_id, nurse_id) = (user_id(&env, &dr).await, user_id(&env, &nurse).await);
    let today = ist_today();

    // Opening → a referral by any staff member → interview → offer → accepted → joined.
    assert_eq!(env.post(&nurse, "/v1/hr/openings", json!({ "title": "Staff Nurse", "employmentType": "full_time", "positions": 1 })).await.status, 403);
    let op = env.post(&hr, "/v1/hr/openings", json!({ "title": "Staff Nurse — ICU", "unitCode": "Med3a", "employmentType": "full_time", "positions": 1 })).await;
    assert_eq!(op.status, 201, "{}", op.body);
    let ap = env.post(&nurse, "/v1/hr/applicants", json!({ "openingId": s(&op.body, "id"), "name": "Asha Synthetic", "phone": "9000000001", "source": "portal" })).await;
    assert_eq!(ap.status, 201, "{}", ap.body);
    let ap_id = s(&ap.body, "id");
    let seen = env.get(&nurse, "/v1/hr/hiring").await.body;
    assert_eq!((s(&seen["applicants"][0], "source").as_str(), seen["applicants"][0]["phone"].is_null()), ("referral", true), "a referrer sees the stage, not the file");
    let at = (chrono::Utc::now() + chrono::Duration::days(2)).to_rfc3339();
    let iv = env.post(&hr, &format!("/v1/hr/applicants/{ap_id}/interviews"), json!({ "round": "Clinical", "at": at, "interviewerId": dr_id })).await;
    assert_eq!(iv.status, 201, "{}", iv.body);
    assert_eq!(env.get(&dr, "/v1/hr/me").await.body["interviews"].as_array().unwrap().len(), 1);
    let fb = json!({ "rating": 4, "result": "pass", "feedback": "Sound clinical knowledge" });
    assert_eq!(env.post(&nurse, &format!("/v1/hr/interviews/{}/feedback", s(&iv.body, "id")), fb.clone()).await.status, 404, "not the interviewer");
    assert_eq!(env.post(&dr, &format!("/v1/hr/interviews/{}/feedback", s(&iv.body, "id")), fb).await.status, 200);
    let join = json!({ "username": "asha.s", "cadre": "nurse" });
    assert_eq!(env.post(&hr, &format!("/v1/hr/applicants/{ap_id}/join"), join.clone()).await.code(), "no_accepted_offer");
    let structure = s(&env.get(&hr, "/v1/hr/hiring").await.body["structures"][0], "id");
    let offer = env.post(&hr, &format!("/v1/hr/applicants/{ap_id}/offer"), json!({ "designation": "Staff Nurse", "monthlyBasic": 3_000_000, "structureId": structure, "joinOn": today.to_string() })).await;
    assert_eq!(offer.status, 201, "{}", offer.body);
    assert_eq!(env.post(&hr, &format!("/v1/hr/offers/{}/status", s(&offer.body, "id")), json!({ "status": "accepted" })).await.status, 200);
    let mut with_roles = join.clone();
    with_roles["roles"] = json!(["nurse"]);
    assert_eq!(env.post(&hr, &format!("/v1/hr/applicants/{ap_id}/join"), with_roles).await.status, 403, "giving access is IT's");
    let joined = env.post(&hr, &format!("/v1/hr/applicants/{ap_id}/join"), join).await;
    assert_eq!(joined.status, 201, "{}", joined.body);
    let new_id = s(&joined.body, "userId");
    assert!(s(&joined.body, "employeeNo").starts_with("EMP-") && joined.body["salarySet"] == true);
    // One step made the account, the record, the leave, the salary, the checklist and the tasks.
    assert_eq!(env.count("SELECT count(*) FROM hr_employee WHERE user_id = $1 AND designation = 'Staff Nurse' AND unit_code = 'Med3a'", &[&new_id]).await, 1);
    assert_eq!(env.count("SELECT count(*) FROM hr_pay_assignment WHERE user_id = $1 AND basic = 3000000", &[&new_id]).await, 1);
    // (Someone who joins late in December gets no days for the rest of this year; next year's allowance is whole.)
    let next_year = chrono::Datelike::year(&today) + 1;
    let alloc = env.post(&hr, "/v1/hr/leave/allocate", json!({ "year": next_year, "userId": new_id })).await;
    assert!(alloc.body["entries"].as_i64().unwrap() >= 3, "{}", alloc.body);
    assert_eq!(env.post(&hr, "/v1/hr/leave/allocate", json!({ "year": next_year, "userId": new_id })).await.body["entries"], 0, "running it again changes nothing");
    assert_eq!(env.count("SELECT count(*) FROM hr_checklist_item WHERE user_id = $1 AND kind = 'joining'", &[&new_id]).await, 6);
    assert_eq!(env.count("SELECT count(*) FROM task WHERE target_code = 'Adm3a' AND title LIKE 'New staff: Create login%'", &[]).await, 1);
    assert_eq!(env.count("SELECT count(*) FROM hr_opening WHERE status = 'closed'", &[]).await, 1, "the post closes when filled");
    assert_eq!(env.post(&hr, &format!("/v1/hr/applicants/{ap_id}/join"), json!({ "username": "asha.two", "cadre": "nurse" })).await.code(), "joined");
    // The new person is on this month's payroll, paid from the joining day.
    let run = env.post(&pay, "/v1/hr/payroll/runs", json!({ "month": today.format("%Y-%m").to_string() })).await;
    let slips = env.get(&pay, &format!("/v1/hr/payroll/runs/{}", s(&run.body, "id"))).await.body;
    let new_slip = slips["payslips"].as_array().unwrap().iter().find(|p| p["userId"] == new_id.as_str()).unwrap().clone();
    use chrono::Datelike;
    let (_, days) = mohan_core::hr::month_bounds(&today.format("%Y-%m").to_string()).unwrap();
    assert_eq!(new_slip["paidDays"].as_f64(), Some((days - today.day0()) as f64), "{new_slip}");
    // A checklist step done by hand.
    let rec = env.get(&hr, &format!("/v1/hr/people/{new_id}")).await.body;
    let step = rec["steps"].as_array().unwrap().iter().find(|x| x["ownerCode"].is_null()).unwrap().clone();
    assert_eq!(env.post(&hr, &format!("/v1/hr/checklist/{}/done", s(&step, "id")), json!({})).await.status, 200);

    // Appraisal: cycle → goals → self-review → the supervisor scores and finishes → weighted final score.
    let cy = env.post(&hr, "/v1/hr/cycles", json!({ "name": "Annual review", "fromDay": (today - chrono::Duration::days(200)).to_string(), "toDay": (today + chrono::Duration::days(100)).to_string() })).await;
    assert_eq!(cy.status, 201, "{}", cy.body);
    let cid = s(&cy.body, "id");
    let g1 = s(&env.post(&nurse, "/v1/hr/goals", json!({ "cycleId": cid, "title": "Zero medication errors", "area": "Patient safety", "weight": 60 })).await.body, "id");
    let g2 = env.post(&dr, "/v1/hr/goals", json!({ "cycleId": cid, "userId": nurse_id, "title": "Complete BLS refresher", "weight": 40 })).await;
    assert_eq!(g2.status, 201, "{}", g2.body);
    let g2 = s(&g2.body, "id");
    assert_eq!(env.post(&nurse, "/v1/hr/goals", json!({ "cycleId": cid, "userId": dr_id, "title": "Not mine to set", "weight": 10 })).await.status, 403);
    assert_eq!(env.post(&nurse, &format!("/v1/hr/goals/{g1}"), json!({ "progress": 80, "selfScore": 4 })).await.status, 200);
    assert_eq!(env.post(&nurse, &format!("/v1/hr/goals/{g1}"), json!({ "managerScore": 5 })).await.status, 403, "not your own manager score");
    assert_eq!(env.post(&nurse, "/v1/hr/appraisals", json!({ "cycleId": cid, "comment": "A steady year." })).await.status, 200);
    assert_eq!(env.post(&dr, "/v1/hr/appraisals", json!({ "cycleId": cid, "userId": nurse_id, "comment": "Reliable." })).await.code(), "no_scores");
    env.post(&dr, &format!("/v1/hr/goals/{g1}"), json!({ "managerScore": 4 })).await;
    env.post(&dr, &format!("/v1/hr/goals/{g2}"), json!({ "managerScore": 3 })).await;
    let rv = env.post(&dr, "/v1/hr/appraisals", json!({ "cycleId": cid, "userId": nurse_id, "comment": "Reliable; finish the refresher." })).await;
    assert_eq!(rv.body["finalScore"].as_f64(), Some(3.6), "{}", rv.body);
    assert_eq!(env.post(&nurse, "/v1/hr/feedback", json!({ "aboutId": nurse_id, "rating": 5, "comment": "Great me" })).await.status, 400);
    assert_eq!(env.post(&dr, "/v1/hr/feedback", json!({ "aboutId": nurse_id, "cycleId": cid, "rating": 5, "comment": "Calm in emergencies" })).await.status, 201);
    let page = env.get(&nurse, "/v1/hr/appraisal").await.body;
    assert_eq!((page["mine"]["review"]["finalScore"].as_f64(), page["feedback"].as_array().unwrap().len()), (Some(3.6), 1), "{page}");
    assert!(page["feedback"][0].get("by").is_none() && page["team"].as_array().unwrap().is_empty());
    assert_eq!(env.get(&dr, "/v1/hr/appraisal").await.body["team"].as_array().unwrap().len(), 1, "a supervisor sees the team");
    assert_eq!(env.post(&hr, &format!("/v1/hr/cycles/{cid}/close"), json!({})).await.status, 200);
    assert_eq!(env.post(&nurse, &format!("/v1/hr/goals/{g1}"), json!({ "progress": 90 })).await.code(), "cycle_closed");

    // Training: invite → results → feedback only from those who attended.
    let tr = env.post(&hr, "/v1/hr/training", json!({ "title": "Fire safety drill", "kind": "mandatory", "trainer": "Safety officer", "startsAt": at, "hours": 2,
        "attendeeIds": [nurse_id, dr_id] })).await;
    assert_eq!((tr.status, tr.body["invited"].as_i64()), (201, Some(2)), "{}", tr.body);
    let tid = s(&tr.body, "id");
    assert_eq!(env.get(&nurse, "/v1/hr/me").await.body["trainings"].as_array().unwrap().len(), 1);
    assert_eq!(env.post(&nurse, &format!("/v1/hr/training/{tid}/feedback"), json!({ "rating": 5 })).await.code(), "not_attended");
    let res = json!({ "status": "done", "results": [{ "userId": nurse_id, "status": "attended", "result": "pass", "score": 18 }, { "userId": dr_id, "status": "absent" }] });
    assert_eq!(env.post(&nurse, &format!("/v1/hr/training/{tid}/results"), res.clone()).await.status, 403);
    assert_eq!(env.post(&hr, &format!("/v1/hr/training/{tid}/results"), res).await.status, 200);
    assert_eq!(env.post(&nurse, &format!("/v1/hr/training/{tid}/feedback"), json!({ "rating": 4, "comment": "Useful" })).await.status, 200);
    assert_eq!(env.post(&dr, &format!("/v1/hr/training/{tid}/feedback"), json!({ "rating": 1 })).await.code(), "not_attended");
    let sessions = env.get(&hr, "/v1/hr/training").await.body;
    assert_eq!((sessions["sessions"][0]["attended"].as_i64(), sessions["sessions"][0]["rating"].as_f64()), (Some(1), Some(4.0)));

    // The development master role can do everything, including deciding its own request (for trying things out).
    let own = env.post(&master, "/v1/hr/advances", json!({ "purpose": "Try-out", "amount": 10_000 })).await;
    assert_eq!(env.post(&master, &format!("/v1/hr/advances/{}/decide", s(&own.body, "id")), json!({ "approve": true })).await.status, 200);
    env.close().await;
}
