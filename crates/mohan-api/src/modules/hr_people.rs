//! Adm1c — staff records and the staff member's working life: joining, confirmation, promotion, transfer,
//! leaving; checklists, documents, skills and grievances; and each person's own HR page.
//! Features modelled on Frappe HRMS (employee lifecycle); MOHAN's own code.
use crate::app::{AppState, Body_, Cx, St, created, ok, take};
use crate::db::{RowExt, Tx};
use crate::error::{ApiError, ApiResult};
use crate::modules::chart::{opt_text, req_text};
use crate::modules::ed_common::*;
use crate::modules::hr_common::*;
use crate::modules::tasks::{NewTask, insert_task};
use crate::p;
use crate::platform::audit::{Audit, append_audit};
use crate::platform::authz::{require_permission, res, res_id};
use crate::platform::context::Ctx;
use axum::extract::Path;
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Extension, Router, extract::State};
use chrono::Datelike;
use serde::Deserialize;
use serde_json::{Value, json};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/v1/hr/me", get(me))
        .route("/v1/hr/checkin", post(checkin))
        .route("/v1/hr/people", get(people))
        .route("/v1/hr/people/{id}", get(person).post(save_person))
        .route("/v1/hr/people/{id}/events", post(add_event))
        .route("/v1/hr/people/{id}/exit", post(start_exit))
        .route("/v1/hr/people/{id}/exit/withdraw", post(withdraw_exit))
        .route("/v1/hr/people/{id}/exit/complete", post(complete_exit))
        .route("/v1/hr/people/{id}/checklist", post(give_checklist))
        .route("/v1/hr/checklist/{id}/done", post(step_done))
        .route("/v1/hr/people/{id}/documents", post(add_document))
        .route("/v1/hr/documents/{id}/remove", post(remove_document))
        .route("/v1/hr/people/{id}/skills", post(set_skill))
        .route("/v1/hr/grievances", get(grievances).post(raise_grievance))
        .route("/v1/hr/grievances/{id}", post(handle_grievance))
}

const EMPLOYEE: &str = r#"e.employee_no AS "employeeNo", e.joined_on AS "joinedOn", e.confirmed_on AS "confirmedOn",
    e.employment_type AS "employmentType", e.designation, e.grade, e.unit_code AS "unitCode", e.status, e.last_day AS "lastDay",
    e.exit_reason AS "exitReason""#;

/// The signed-in person's own HR page: record, today's attendance, leave left, what waits for their decision.
async fn me(State(st): St, Extension(ctx): Cx) -> ApiResult<Response> {
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let uid = &ctx.user.id;
    let now = today();
    let employee = q
        .opt(
            &format!(
                r#"SELECT {EMPLOYEE}, e.gender, e.birth_date AS "birthDate", e.emergency_name AS "emergencyName", e.emergency_phone AS "emergencyPhone",
                          e.pay_mode AS "payMode", e.bank_name AS "bankName", e.bank_account AS "bankAccount", sup.display_name AS supervisor
                     FROM hr_employee e LEFT JOIN staff_profile s ON s.user_id = e.user_id LEFT JOIN app_user sup ON sup.id = s.supervisor_id
                    WHERE e.user_id = $1"#
            ),
            &p![uid],
        )
        .await?;
    let shift = q.opt("SELECT shift FROM duty_shift WHERE facility_id = $1 AND user_id = $2 AND day = $3::date", &p![&ctx.facility_id, uid, now.to_string()]).await?.map(|r| r.s("shift"));
    let mark = q
        .opt(r#"SELECT status, in_at AS "inAt", out_at AS "outAt", late_min AS "lateMin", worked_min AS "workedMin" FROM hr_attendance WHERE user_id = $1 AND day = $2::date"#, &p![uid, now.to_string()])
        .await?;
    let dp = decide_params(&ctx);
    let mut waiting = json!({});
    for (name, table) in [("leave", "hr_leave_request"), ("attendance", "hr_attendance_request"), ("shifts", "hr_shift_request"), ("claims", "hr_claim"), ("advances", "hr_advance"), ("travel", "hr_travel_request")] {
        let n = q.one(&format!("SELECT count(*)::int AS n FROM {table} a WHERE a.status = 'pending' AND {}", decidable("a")), &dp).await?.i("n");
        waiting[name] = json!(n);
    }
    let supervisees = q.one("SELECT count(*)::int AS n FROM staff_profile WHERE supervisor_id = $1", &p![uid]).await?.i("n");
    let steps = q
        .rows(
            r#"SELECT c.id, c.kind, c.title, c.owner_code AS "ownerCode" FROM hr_checklist_item c LEFT JOIN task t ON t.id = c.task_id
                WHERE c.user_id = $1 AND c.done_at IS NULL AND COALESCE(t.status, '') <> 'completed' ORDER BY c.created_at, c.title"#,
            &p![uid],
        )
        .await?;
    let interviews = q
        .rows(
            r#"SELECT i.id, i.round, i.at, a.name AS applicant, o.title AS opening FROM hr_interview i
                 JOIN hr_applicant a ON a.id = i.applicant_id JOIN hr_opening o ON o.id = a.opening_id
                WHERE i.interviewer_id = $1 AND i.status = 'planned' AND o.facility_id = $2 ORDER BY i.at"#,
            &p![uid, &ctx.facility_id],
        )
        .await?;
    let trainings = q
        .rows(
            r#"SELECT t.id, t.title, t.kind, t.starts_at AS "startsAt", t.place FROM hr_training t JOIN hr_training_attendee a ON a.training_id = t.id
                WHERE a.user_id = $1 AND t.status = 'planned' AND t.facility_id = $2 ORDER BY t.starts_at"#,
            &p![uid, &ctx.facility_id],
        )
        .await?;
    let payslips = q
        .rows(
            r#"SELECT s.id, s.month, s.net, r.status FROM hr_payslip s JOIN hr_payroll_run r ON r.id = s.run_id
                WHERE s.user_id = $1 AND r.status IN ('approved','paid') ORDER BY s.month DESC LIMIT 6"#,
            &p![uid],
        )
        .await?;
    let fy = mohan_core::hr::financial_year(now);
    let declaration = q
        .opt(r#"SELECT amount, note, (verified_at IS NOT NULL) AS verified FROM hr_tax_declaration WHERE user_id = $1 AND fy = $2"#, &p![uid, &fy])
        .await?;
    ensure_leave_year(&q, &ctx, uid, now.year()).await?;
    let bal = balances(&q, uid, now.year()).await?;
    q.commit().await?;
    Ok(ok(json!({
        "user": ctx.user, "employee": employee, "canHr": ctx.has(HR), "canPay": ctx.has(PAY), "supervisees": supervisees,
        "today": { "day": now.to_string(), "shift": shift, "mark": mark },
        "balances": bal, "waiting": waiting, "steps": steps, "interviews": interviews, "trainings": trainings, "payslips": payslips,
        "fy": fy, "declaration": declaration,
    })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CheckIn {
    kind: String,
}

/// Check in or out. The day's attendance mark follows from the times and the rostered shift's hours.
async fn checkin(State(st): St, Extension(ctx): Cx, body: Result<Body_<CheckIn>, ApiError>) -> ApiResult<Response> {
    let b = take(body, "Invalid check-in")?;
    let mut errs = vec![];
    check_enum(&mut errs, "kind", &b.kind, &["in", "out"]);
    finish_checks("Invalid check-in", errs)?;
    let uid = &ctx.user.id;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let now = chrono::Utc::now();
    let ist = now + chrono::Duration::minutes(330);
    let mut day = ist.date_naive();
    if b.kind == "out" {
        // A night shift is checked out of the next morning: use yesterday's open mark if today has none.
        let open_today = q.opt("SELECT 1 AS x FROM hr_attendance WHERE user_id = $1 AND day = $2::date AND in_at IS NOT NULL", &p![uid, day.to_string()]).await?.is_some();
        let y = day - chrono::Duration::days(1);
        if !open_today
            && q.opt("SELECT 1 AS x FROM hr_attendance WHERE user_id = $1 AND day = $2::date AND in_at IS NOT NULL AND out_at IS NULL AND in_at > now() - interval '18 hours'", &p![uid, y.to_string()])
                .await?
                .is_some()
        {
            day = y;
        }
    }
    let existing = q.opt("SELECT in_at, out_at, source FROM hr_attendance WHERE user_id = $1 AND day = $2::date FOR UPDATE", &p![uid, day.to_string()]).await?;
    let in_at = existing.as_ref().and_then(|e| e.os("in_at")).and_then(|s| parse_time(&s));
    if b.kind == "in" && in_at.is_some() {
        return Err(ApiError::conflict("already_in", "You have already checked in today"));
    }
    if b.kind == "out" && in_at.is_none() {
        return Err(ApiError::conflict("not_in", "Check in first"));
    }
    q.exec("INSERT INTO hr_checkin (facility_id, user_id, at, kind, created_by) VALUES ($1,$2,now(),$3,$2)", &p![&ctx.facility_id, uid, &b.kind]).await?;
    let shift = q.opt("SELECT shift FROM duty_shift WHERE facility_id = $1 AND user_id = $2 AND day = $3::date", &p![&ctx.facility_id, uid, day.to_string()]).await?.map(|r| r.s("shift"));
    let window = match shift.as_deref() {
        Some(s) => shift_window(&q, &ctx, s).await?,
        None => None,
    };
    let midnight = day.and_hms_opt(0, 0, 0).unwrap_or_default() - chrono::Duration::minutes(330);
    let minutes = |t: chrono::DateTime<chrono::Utc>| (t.naive_utc() - midnight).num_minutes() as i32;
    let (start, end) = if b.kind == "in" { (now, None) } else { (in_at.unwrap_or(now), Some(now)) };
    let m = mohan_core::hr::mark_day(window, minutes(start), end.map(minutes));
    // A mark the HR office made by hand keeps its status; the times are still recorded.
    q.exec(
        "INSERT INTO hr_attendance (user_id, day, facility_id, status, in_at, out_at, late_min, worked_min, overtime_min, source)
         VALUES ($1, $2::date, $3, $4, $5::timestamptz, $6::timestamptz, $7, $8, $9, 'checkin')
         ON CONFLICT (user_id, day) DO UPDATE SET in_at = EXCLUDED.in_at, out_at = EXCLUDED.out_at, late_min = EXCLUDED.late_min,
           worked_min = EXCLUDED.worked_min, overtime_min = EXCLUDED.overtime_min, updated_at = now(),
           status = CASE WHEN hr_attendance.source = 'checkin' THEN EXCLUDED.status ELSE hr_attendance.status END",
        &p![uid, day.to_string(), &ctx.facility_id, m.status, start.to_rfc3339(), end.map(|e| e.to_rfc3339()), m.late_min, m.worked_min, m.overtime_min],
    )
    .await?;
    q.commit().await?;
    Ok(ok(json!({ "day": day.to_string(), "mark": m })))
}

/// Everyone who works here, with their staff record (HR office and accounts).
async fn people(State(st): St, Extension(ctx): Cx) -> ApiResult<Response> {
    if !ctx.has(PAY) {
        require_permission(&st.db, &ctx, HR, res("hr_employee")).await?;
    }
    let rows = st
        .db
        .rows(
            &format!(
                r#"SELECT u.id, u.username, u.display_name AS "displayName", u.status AS "accountStatus", {EMPLOYEE}, s.cadre,
                          sup.display_name AS supervisor,
                          (SELECT count(*) FROM hr_checklist_item c LEFT JOIN task t ON t.id = c.task_id
                            WHERE c.user_id = u.id AND c.done_at IS NULL AND COALESCE(t.status, '') <> 'completed')::int AS "openSteps"
                     FROM app_user u LEFT JOIN hr_employee e ON e.user_id = u.id
                     LEFT JOIN staff_profile s ON s.user_id = u.id LEFT JOIN app_user sup ON sup.id = s.supervisor_id
                    WHERE u.org_id = $2 AND (e.facility_id = $1
                       OR (e.user_id IS NULL AND EXISTS (SELECT 1 FROM user_role ur WHERE ur.user_id = u.id AND ur.facility_id = $1)))
                    ORDER BY (e.status = 'left') NULLS FIRST, u.display_name"#
            ),
            &p![&ctx.facility_id, &ctx.org_id],
        )
        .await?;
    Ok(ok(json!({ "people": rows, "canHr": ctx.has(HR), "canPay": ctx.has(PAY) })))
}

/// One person's record with history, checklist, documents and skills.
async fn person(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let name = staff_name(&q, &ctx, &id).await?;
    may_see(&q, &ctx, &id).await?;
    // Personal and bank details are for the person, the HR office and accounts; a supervisor sees the working record.
    let private = id == ctx.user.id || ctx.has(HR) || ctx.has(PAY);
    let mut employee = q
        .opt(
            &format!(
                r#"SELECT {EMPLOYEE}, e.gender, e.birth_date AS "birthDate", e.emergency_name AS "emergencyName", e.emergency_phone AS "emergencyPhone",
                          e.pay_mode AS "payMode", e.bank_name AS "bankName", e.bank_account AS "bankAccount" FROM hr_employee e WHERE e.user_id = $1"#
            ),
            &p![&id],
        )
        .await?;
    if let (Some(e), false) = (employee.as_mut(), private) {
        for k in ["birthDate", "emergencyName", "emergencyPhone", "payMode", "bankName", "bankAccount"] {
            e[k] = Value::Null;
        }
    }
    let events = q
        .rows(
            r#"SELECT v.id, v.kind, v.effective_on AS "effectiveOn", v.summary, u.display_name AS "by" FROM hr_staff_event v
                 JOIN app_user u ON u.id = v.created_by WHERE v.user_id = $1 ORDER BY v.effective_on DESC, v.created_at DESC"#,
            &p![&id],
        )
        .await?;
    let steps = q
        .rows(
            r#"SELECT c.id, c.kind, c.title, c.owner_code AS "ownerCode", (c.done_at IS NOT NULL OR COALESCE(t.status, '') = 'completed') AS done,
                      COALESCE(c.done_at, CASE WHEN t.status = 'completed' THEN t.updated_at END) AS "doneAt"
                 FROM hr_checklist_item c LEFT JOIN task t ON t.id = c.task_id WHERE c.user_id = $1 ORDER BY c.kind, c.created_at, c.title"#,
            &p![&id],
        )
        .await?;
    let documents = q
        .rows(
            r#"SELECT d.id, d.kind, d.title, d.valid_until AS "validUntil", d.note,
                      (d.valid_until IS NOT NULL AND d.valid_until < current_date) AS expired FROM hr_document d WHERE d.user_id = $1 ORDER BY d.created_at"#,
            &p![&id],
        )
        .await?;
    let skills = q.rows(r#"SELECT skill, level, assessed_on AS "assessedOn" FROM hr_staff_skill WHERE user_id = $1 ORDER BY skill"#, &p![&id]).await?;
    let pay = if id == ctx.user.id || ctx.has(PAY) {
        q.opt(
            r#"SELECT a.basic, a.from_day AS "fromDay", s.name AS structure, a.structure_id AS "structureId" FROM hr_pay_assignment a
                 JOIN hr_pay_structure s ON s.id = a.structure_id WHERE a.user_id = $1 AND a.from_day <= current_date ORDER BY a.from_day DESC LIMIT 1"#,
            &p![&id],
        )
        .await?
    } else {
        None
    };
    let bal = balances(&q, &id, today().year()).await?;
    q.commit().await?;
    Ok(ok(json!({
        "id": id, "displayName": name, "employee": employee, "events": events, "steps": steps, "documents": documents, "skills": skills,
        "pay": pay, "balances": bal, "canHr": ctx.has(HR), "canPay": ctx.has(PAY),
    })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PersonIn {
    #[serde(default)]
    joined_on: Option<String>,
    #[serde(default)]
    confirmed_on: Option<String>,
    employment_type: String,
    #[serde(default)]
    designation: Option<String>,
    #[serde(default)]
    grade: Option<String>,
    #[serde(default)]
    unit_code: Option<String>,
    #[serde(default)]
    gender: Option<String>,
    #[serde(default)]
    birth_date: Option<String>,
    #[serde(default)]
    emergency_name: Option<String>,
    #[serde(default)]
    emergency_phone: Option<String>,
    #[serde(default)]
    pay_mode: Option<String>,
    #[serde(default)]
    bank_name: Option<String>,
    #[serde(default)]
    bank_account: Option<String>,
}

pub const EMPLOYMENT: &[&str] = &["full_time", "part_time", "contract", "intern", "visiting"];

/// Create a staff record (needs the joining date) or correct one. A new record gets the next staff number.
async fn save_person(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<PersonIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, HR, res_id("hr_employee", &id)).await?;
    let b = take(body, "Invalid staff record")?;
    let mut errs = vec![];
    check_enum(&mut errs, "employmentType", &b.employment_type, EMPLOYMENT);
    let joined = date_opt(&mut errs, "joinedOn", &b.joined_on);
    let confirmed = date_opt(&mut errs, "confirmedOn", &b.confirmed_on);
    let birth = date_opt(&mut errs, "birthDate", &b.birth_date);
    let designation = opt_text(&mut errs, "designation", &b.designation, 80);
    let grade = opt_text(&mut errs, "grade", &b.grade, 40);
    let unit = b.unit_code.clone().filter(|u| !u.is_empty());
    if unit.as_deref().is_some_and(|u| !mohan_core::catalog::is_subdivision_code(u)) {
        errs.push("unitCode: unknown section".into());
    }
    let gender = b.gender.clone().filter(|g| !g.is_empty());
    if let Some(g) = &gender {
        check_enum(&mut errs, "gender", g, &["female", "male", "other"]);
    }
    let pay_mode = b.pay_mode.clone().filter(|m| !m.is_empty()).unwrap_or_else(|| "bank".into());
    check_enum(&mut errs, "payMode", &pay_mode, &["bank", "cash", "cheque"]);
    let em_name = opt_text(&mut errs, "emergencyName", &b.emergency_name, 80);
    let em_phone = opt_text(&mut errs, "emergencyPhone", &b.emergency_phone, 20);
    let bank = opt_text(&mut errs, "bankName", &b.bank_name, 80);
    let account = opt_text(&mut errs, "bankAccount", &b.bank_account, 34);
    if account.as_deref().is_some_and(|a| !a.chars().all(|c| c.is_ascii_alphanumeric())) {
        errs.push("bankAccount: letters and digits only".into());
    }
    if let (Some(j), Some(c)) = (joined, confirmed) {
        if c < j {
            errs.push("confirmedOn: cannot be before the joining date".into());
        }
    }
    if joined.is_some_and(|j| j > today() + chrono::Duration::days(366)) {
        errs.push("joinedOn: too far ahead".into());
    }
    if birth.is_some_and(|d| d > today() - chrono::Duration::days(365 * 14)) {
        errs.push("birthDate: not a working age".into());
    }
    finish_checks("Invalid staff record", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    staff_name(&q, &ctx, &id).await?;
    let exists = q.opt("SELECT facility_id FROM hr_employee WHERE user_id = $1 FOR UPDATE", &p![&id]).await?;
    let s = |d: Option<chrono::NaiveDate>| d.map(|x| x.to_string());
    let number = match exists {
        Some(e) => {
            if e.s("facility_id") != ctx.facility_id {
                return Err(ApiError::conflict("other_facility", "This person's staff record is kept at another campus"));
            }
            q.exec(
                "UPDATE hr_employee SET joined_on = COALESCE($2::date, joined_on), confirmed_on = $3::date, employment_type = $4, designation = $5, grade = $6,
                        unit_code = $7, gender = $8, birth_date = $9::date, emergency_name = $10, emergency_phone = $11, pay_mode = $12, bank_name = $13,
                        bank_account = $14, updated_at = now() WHERE user_id = $1",
                &p![&id, s(joined), s(confirmed), &b.employment_type, designation, grade, unit, gender, s(birth), em_name, em_phone, &pay_mode, bank, account],
            )
            .await?;
            None
        }
        None => {
            let Some(j) = joined else { return Err(ApiError::bad_request("joinedOn: give the joining date")) };
            let no = new_employee(&q, &ctx, &id, j, &b.employment_type, designation.as_deref(), unit.as_deref()).await?;
            q.exec(
                "UPDATE hr_employee SET confirmed_on = $2::date, grade = $3, gender = $4, birth_date = $5::date, emergency_name = $6, emergency_phone = $7,
                        pay_mode = $8, bank_name = $9, bank_account = $10 WHERE user_id = $1",
                &p![&id, s(confirmed), grade, gender, s(birth), em_name, em_phone, &pay_mode, bank, account],
            )
            .await?;
            Some(no)
        }
    };
    append_audit(&q, &Audit::new("hr.staff_record", "success").by(&ctx).resource("hr_employee", &id).details(json!({ "new": number.is_some() }))).await?;
    q.commit().await?;
    Ok(ok(json!({ "ok": true, "employeeNo": number })))
}

/// Open a staff record with the next staff number and its first history line.
pub async fn new_employee(q: &Tx<'_>, ctx: &Ctx, user_id: &str, joined: chrono::NaiveDate, employment: &str, designation: Option<&str>, unit: Option<&str>) -> ApiResult<String> {
    // Staff numbers run across the organization, so they are counted on its first campus.
    let home = q.one("SELECT id FROM facility WHERE org_id = $1 ORDER BY code LIMIT 1", &p![&ctx.org_id]).await?.s("id");
    let no = mohan_core::hr::employee_no(next_seq(q, &home, "employee").await?);
    q.exec(
        "INSERT INTO hr_employee (user_id, facility_id, employee_no, joined_on, employment_type, designation, unit_code) VALUES ($1,$2,$3,$4::date,$5,$6,$7)",
        &p![user_id, &ctx.facility_id, &no, joined.to_string(), employment, designation, unit],
    )
    .await?;
    event(q, ctx, user_id, "joined", joined, &format!("Joined{}", designation.map(|d| format!(" as {d}")).unwrap_or_default())).await?;
    // The leave allowance follows from the joining date: nobody has to enter it separately.
    allocate_leave(q, ctx, user_id, joined, joined.year().max(today().year())).await?;
    Ok(no)
}

pub async fn event(q: &Tx<'_>, ctx: &Ctx, user_id: &str, kind: &str, on: chrono::NaiveDate, summary: &str) -> ApiResult<()> {
    q.exec(
        "INSERT INTO hr_staff_event (user_id, kind, effective_on, summary, created_by) VALUES ($1,$2,$3::date,$4,$5)",
        &p![user_id, kind, on.to_string(), summary, &ctx.user.id],
    )
    .await?;
    Ok(())
}

/// The person's staff record here, locked for a change (404 when there is none at this campus).
async fn employee_here(q: &Tx<'_>, ctx: &Ctx, id: &str) -> ApiResult<Value> {
    if !is_uuid(id) {
        return Err(ApiError::not_found("Staff record"));
    }
    q.opt("SELECT e.*, u.display_name FROM hr_employee e JOIN app_user u ON u.id = e.user_id WHERE e.user_id = $1 AND e.facility_id = $2 FOR UPDATE OF e", &p![id, &ctx.facility_id])
        .await?
        .ok_or_else(|| ApiError::not_found("Staff record"))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct EventIn {
    kind: String,
    effective_on: String,
    #[serde(default)]
    summary: Option<String>,
    #[serde(default)]
    designation: Option<String>,
    #[serde(default)]
    grade: Option<String>,
    #[serde(default)]
    unit_code: Option<String>,
}

/// Confirmation, promotion, transfer or a note. The staff record is changed in the same step.
async fn add_event(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<EventIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, HR, res_id("hr_employee", &id)).await?;
    let b = take(body, "Invalid entry")?;
    let mut errs = vec![];
    check_enum(&mut errs, "kind", &b.kind, &["confirmed", "promotion", "transfer", "note"]);
    let on = date_req(&mut errs, "effectiveOn", &b.effective_on);
    let note = opt_text(&mut errs, "summary", &b.summary, 300);
    let designation = opt_text(&mut errs, "designation", &b.designation, 80);
    let grade = opt_text(&mut errs, "grade", &b.grade, 40);
    let unit = b.unit_code.clone().filter(|u| !u.is_empty());
    match b.kind.as_str() {
        "promotion" if designation.is_none() && grade.is_none() => errs.push("designation: give the new designation or grade".into()),
        "transfer" if unit.as_deref().is_none_or(|u| !mohan_core::catalog::is_subdivision_code(u)) => errs.push("unitCode: choose the section".into()),
        "note" if note.is_none() => errs.push("summary: write the note".into()),
        _ => {}
    }
    finish_checks("Invalid entry", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let e = employee_here(&q, &ctx, &id).await?;
    let extra = note.as_ref().map(|n| format!(" — {n}")).unwrap_or_default();
    let summary = match b.kind.as_str() {
        "confirmed" => {
            q.exec("UPDATE hr_employee SET confirmed_on = $2::date, updated_at = now() WHERE user_id = $1", &p![&id, on.to_string()]).await?;
            format!("Confirmed in service{extra}")
        }
        "promotion" => {
            q.exec(
                "UPDATE hr_employee SET designation = COALESCE($2, designation), grade = COALESCE($3, grade), updated_at = now() WHERE user_id = $1",
                &p![&id, designation.clone(), grade.clone()],
            )
            .await?;
            let to = [designation, grade.map(|g| format!("grade {g}"))].into_iter().flatten().collect::<Vec<_>>().join(", ");
            format!("Promoted to {to}{extra}")
        }
        "transfer" => {
            q.exec("UPDATE hr_employee SET unit_code = $2, updated_at = now() WHERE user_id = $1", &p![&id, unit.clone()]).await?;
            format!("Moved from {} to {}{extra}", e.os("unit_code").unwrap_or_else(|| "no section".into()), unit.unwrap_or_default())
        }
        _ => note.unwrap_or_default(),
    };
    event(&q, &ctx, &id, &b.kind, on, &summary).await?;
    append_audit(&q, &Audit::new("hr.staff_event", "success").by(&ctx).resource("hr_employee", &id).details(json!({ "kind": b.kind }))).await?;
    q.commit().await?;
    Ok(created(json!({ "summary": summary })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ExitIn {
    last_day: String,
    reason: String,
}

/// Record that someone is leaving: notice period starts and the leaving checklist goes out to the sections.
async fn start_exit(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<ExitIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, HR, res_id("hr_employee", &id)).await?;
    let b = take(body, "Invalid leaving entry")?;
    let mut errs = vec![];
    let last = date_req(&mut errs, "lastDay", &b.last_day);
    let reason = req_reason(&mut errs, &b.reason);
    finish_checks("Invalid leaving entry", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let e = employee_here(&q, &ctx, &id).await?;
    if e.s("status") == "left" {
        return Err(ApiError::conflict("already_left", "This person has already left"));
    }
    if last.to_string() < e.s("joined_on") {
        return Err(ApiError::bad_request("lastDay: cannot be before the joining date"));
    }
    q.exec("UPDATE hr_employee SET status = 'notice', last_day = $2::date, exit_reason = $3, updated_at = now() WHERE user_id = $1", &p![&id, last.to_string(), &reason]).await?;
    event(&q, &ctx, &id, "notice", today(), &format!("Leaving on {last} — {reason}")).await?;
    let steps = start_checklist(&q, &ctx, &id, &e.s("display_name"), "leaving").await?;
    append_audit(&q, &Audit::new("hr.exit_start", "success").by(&ctx).resource("hr_employee", &id)).await?;
    q.commit().await?;
    Ok(ok(json!({ "ok": true, "steps": steps })))
}

fn req_reason(errs: &mut Vec<String>, s: &str) -> String {
    check_len(errs, "reason", s, 3, 300);
    s.trim().to_string()
}

async fn withdraw_exit(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, HR, res_id("hr_employee", &id)).await?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let e = employee_here(&q, &ctx, &id).await?;
    if e.s("status") != "notice" {
        return Err(ApiError::conflict("not_leaving", "This person is not in a notice period"));
    }
    q.exec("UPDATE hr_employee SET status = 'active', last_day = NULL, exit_reason = NULL, updated_at = now() WHERE user_id = $1", &p![&id]).await?;
    q.exec("DELETE FROM hr_checklist_item WHERE user_id = $1 AND kind = 'leaving' AND done_at IS NULL AND task_id IS NULL", &p![&id]).await?;
    event(&q, &ctx, &id, "note", today(), "Leaving withdrawn; stays in service").await?;
    append_audit(&q, &Audit::new("hr.exit_withdraw", "success").by(&ctx).resource("hr_employee", &id)).await?;
    q.commit().await?;
    Ok(ok(json!({ "ok": true })))
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Force {
    #[serde(default)]
    force: bool,
}

/// The person has left: the record closes and their login is switched off.
async fn complete_exit(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<Force>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, HR, res_id("hr_employee", &id)).await?;
    let b = take(body, "Invalid request")?;
    if id == ctx.user.id {
        return Err(ApiError::conflict("own_record", "Someone else must close your own record"));
    }
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let e = employee_here(&q, &ctx, &id).await?;
    if e.s("status") != "notice" {
        return Err(ApiError::conflict("not_leaving", "Record the leaving date first"));
    }
    let open = q
        .one(
            "SELECT count(*)::int AS n FROM hr_checklist_item c LEFT JOIN task t ON t.id = c.task_id
              WHERE c.user_id = $1 AND c.kind = 'leaving' AND c.done_at IS NULL AND COALESCE(t.status, '') <> 'completed'",
            &p![&id],
        )
        .await?
        .i("n");
    if open > 0 && !b.force {
        return Err(ApiError::conflict("open_steps", format!("{open} leaving step(s) are still open")).with(json!({ "openSteps": open })));
    }
    q.exec("UPDATE hr_employee SET status = 'left', updated_at = now() WHERE user_id = $1", &p![&id]).await?;
    q.exec("UPDATE app_user SET status = 'disabled' WHERE id = $1", &p![&id]).await?;
    q.exec("UPDATE session SET revoked_at = now() WHERE user_id = $1 AND revoked_at IS NULL", &p![&id]).await?;
    q.exec("UPDATE hr_leave_request SET status = 'cancelled', decision_note = 'Left service' WHERE user_id = $1 AND status = 'pending'", &p![&id]).await?;
    let last = chrono::NaiveDate::parse_from_str(&e.s("last_day"), "%Y-%m-%d").unwrap_or_else(|_| today());
    event(&q, &ctx, &id, "left", last, "Left service; login switched off").await?;
    append_audit(&q, &Audit::new("hr.exit_complete", "success").by(&ctx).resource("hr_employee", &id).details(json!({ "openSteps": open }))).await?;
    q.commit().await?;
    Ok(ok(json!({ "ok": true })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KindIn {
    kind: String,
}

async fn give_checklist(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<KindIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, HR, res_id("hr_employee", &id)).await?;
    let b = take(body, "Invalid checklist")?;
    let mut errs = vec![];
    check_enum(&mut errs, "kind", &b.kind, &["joining", "leaving"]);
    finish_checks("Invalid checklist", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let e = employee_here(&q, &ctx, &id).await?;
    let steps = start_checklist(&q, &ctx, &id, &e.s("display_name"), &b.kind).await?;
    q.commit().await?;
    Ok(ok(json!({ "steps": steps })))
}

async fn step_done(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, HR, res_id("hr_checklist_item", &id)).await?;
    if !is_uuid(&id) {
        return Err(ApiError::not_found("Step"));
    }
    let n = st
        .db
        .exec(
            "UPDATE hr_checklist_item c SET done_at = now(), done_by = $2 FROM hr_employee e
              WHERE c.id = $1 AND e.user_id = c.user_id AND e.facility_id = $3 AND c.done_at IS NULL",
            &p![&id, &ctx.user.id, &ctx.facility_id],
        )
        .await?;
    if n == 0 {
        return Err(ApiError::not_found("Open step"));
    }
    Ok(ok(json!({ "ok": true })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DocIn {
    kind: String,
    title: String,
    #[serde(default)]
    valid_until: Option<String>,
    #[serde(default)]
    note: Option<String>,
}

/// Note a document held for the person (offer letter, contract, certificate, insurance). The paper or scan
/// itself stays in the hospital's files; this is the register of what is held and when it runs out.
async fn add_document(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<DocIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, HR, res_id("hr_employee", &id)).await?;
    let b = take(body, "Invalid document")?;
    let mut errs = vec![];
    check_enum(&mut errs, "kind", &b.kind, &["offer", "contract", "certificate", "registration", "identity", "insurance", "other"]);
    let title = req_text(&mut errs, "title", &b.title, 2, 120);
    let until = date_opt(&mut errs, "validUntil", &b.valid_until).map(|d| d.to_string());
    let note = opt_text(&mut errs, "note", &b.note, 300);
    finish_checks("Invalid document", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    employee_here(&q, &ctx, &id).await?;
    let d = q
        .one("INSERT INTO hr_document (user_id, kind, title, valid_until, note, created_by) VALUES ($1,$2,$3,$4::date,$5,$6) RETURNING id", &p![&id, &b.kind, title, until, note, &ctx.user.id])
        .await?;
    q.commit().await?;
    Ok(created(json!({ "id": d.s("id") })))
}

async fn remove_document(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, HR, res_id("hr_document", &id)).await?;
    if !is_uuid(&id) {
        return Err(ApiError::not_found("Document"));
    }
    let n = st
        .db
        .exec("DELETE FROM hr_document d USING hr_employee e WHERE d.id = $1 AND e.user_id = d.user_id AND e.facility_id = $2", &p![&id, &ctx.facility_id])
        .await?;
    if n == 0 {
        return Err(ApiError::not_found("Document"));
    }
    Ok(ok(json!({ "ok": true })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SkillIn {
    skill: String,
    /// 1 (learning) to 5 (teaches others); 0 removes the skill.
    level: i64,
}

/// Rate a skill for someone (the HR office or their supervisor).
async fn set_skill(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<SkillIn>, ApiError>) -> ApiResult<Response> {
    let b = take(body, "Invalid skill")?;
    let mut errs = vec![];
    let skill = req_text(&mut errs, "skill", &b.skill, 2, 60);
    check_num(&mut errs, "level", Some(b.level as f64), 0.0, 5.0);
    finish_checks("Invalid skill", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    staff_name(&q, &ctx, &id).await?;
    may_decide(&q, &ctx, &id).await?;
    if b.level == 0 {
        q.exec("DELETE FROM hr_staff_skill WHERE user_id = $1 AND lower(skill) = lower($2)", &p![&id, &skill]).await?;
    } else {
        q.exec(
            "INSERT INTO hr_staff_skill (user_id, skill, level, assessed_by) VALUES ($1,$2,$3,$4)
             ON CONFLICT (user_id, skill) DO UPDATE SET level = $3, assessed_on = current_date, assessed_by = $4",
            &p![&id, &skill, b.level, &ctx.user.id],
        )
        .await?;
    }
    q.commit().await?;
    Ok(ok(json!({ "ok": true })))
}

/// Grievances: the HR office sees all of them; everyone else sees their own.
async fn grievances(State(st): St, Extension(ctx): Cx) -> ApiResult<Response> {
    let rows = st
        .db
        .rows(
            r#"SELECT g.id, g.case_no AS "caseNo", g.kind, g.subject, g.description, g.status, g.resolution, g.created_at AS "createdAt",
                      g.closed_at AS "closedAt", u.display_name AS "raisedBy", h.display_name AS "handledBy", (g.raised_by = $2) AS mine
                 FROM hr_grievance g JOIN app_user u ON u.id = g.raised_by LEFT JOIN app_user h ON h.id = g.handled_by
                WHERE g.facility_id = $1 AND (g.raised_by = $2 OR $3::boolean) ORDER BY (g.status IN ('resolved','closed')), g.created_at DESC LIMIT 200"#,
            &p![&ctx.facility_id, &ctx.user.id, ctx.has(HR)],
        )
        .await?;
    Ok(ok(json!({ "grievances": rows, "canHr": ctx.has(HR) })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GrievanceIn {
    kind: String,
    subject: String,
    description: String,
}

/// Raise a grievance. The HR office is told that a new case exists; what it says stays inside the case.
async fn raise_grievance(State(st): St, Extension(ctx): Cx, body: Result<Body_<GrievanceIn>, ApiError>) -> ApiResult<Response> {
    let b = take(body, "Invalid grievance")?;
    let mut errs = vec![];
    check_enum(&mut errs, "kind", &b.kind, &["workplace", "conduct", "pay", "safety", "workload", "other"]);
    let subject = req_text(&mut errs, "subject", &b.subject, 3, 120);
    let description = req_text(&mut errs, "description", &b.description, 10, 2000);
    finish_checks("Invalid grievance", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let no = format!("GRV-{:04}", next_seq(&q, &ctx.facility_id, "grievance").await?);
    let g = q
        .one(
            "INSERT INTO hr_grievance (facility_id, case_no, raised_by, kind, subject, description) VALUES ($1,$2,$3,$4,$5,$6) RETURNING id",
            &p![&ctx.facility_id, &no, &ctx.user.id, &b.kind, subject, description],
        )
        .await?;
    insert_task(&q, &ctx, NewTask { origin_code: HR_UNIT, target_code: HR_UNIT, title: format!("New staff grievance {no}"), priority: "routine", subject: None }).await?;
    append_audit(&q, &Audit::new("hr.grievance_raise", "success").by(&ctx).resource("hr_grievance", g.s("id"))).await?;
    q.commit().await?;
    Ok(created(json!({ "id": g.s("id"), "caseNo": no })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GrievanceStep {
    status: String,
    #[serde(default)]
    resolution: Option<String>,
}

async fn handle_grievance(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<GrievanceStep>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, HR, res_id("hr_grievance", &id)).await?;
    let b = take(body, "Invalid step")?;
    let mut errs = vec![];
    check_enum(&mut errs, "status", &b.status, &["looking_into", "resolved", "closed"]);
    let resolution = opt_text(&mut errs, "resolution", &b.resolution, 1000);
    if b.status != "looking_into" && resolution.is_none() {
        errs.push("resolution: say what was done".into());
    }
    finish_checks("Invalid step", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let g = match is_uuid(&id) {
        true => q.opt("SELECT raised_by, status FROM hr_grievance WHERE id = $1 AND facility_id = $2 FOR UPDATE", &p![&id, &ctx.facility_id]).await?,
        false => None,
    }
    .ok_or_else(|| ApiError::not_found("Grievance"))?;
    if g.s("raised_by") == ctx.user.id && !is_master(&ctx) {
        return Err(ApiError::forbidden("Someone else must handle your own grievance"));
    }
    if g.s("status") == "closed" {
        return Err(ApiError::conflict("closed", "This case is closed"));
    }
    q.exec(
        "UPDATE hr_grievance SET status = $2, resolution = COALESCE($3, resolution), handled_by = $4,
                closed_at = CASE WHEN $2 IN ('resolved','closed') THEN now() ELSE NULL END WHERE id = $1",
        &p![&id, &b.status, resolution, &ctx.user.id],
    )
    .await?;
    append_audit(&q, &Audit::new("hr.grievance_step", "success").by(&ctx).resource("hr_grievance", &id).details(json!({ "status": b.status }))).await?;
    q.commit().await?;
    Ok(ok(json!({ "ok": true })))
}
