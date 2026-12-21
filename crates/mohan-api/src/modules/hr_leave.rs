//! Adm1c — leave, attendance and shift requests. Approved leave, the duty roster and hospital holidays make up
//! the attendance sheet by themselves; check-ins and the HR office's marks fill in the rest; payroll reads the
//! sheet. Features modelled on Frappe HRMS (leave and attendance); MOHAN's own code.
use crate::app::{AppState, Body_, Cx, St, created, ok, take};
use crate::db::{RowExt, Tx};
use crate::error::{ApiError, ApiResult};
use crate::modules::chart::{opt_text, req_text};
use crate::modules::ed_common::*;
use crate::modules::hr_common::*;
use crate::p;
use crate::platform::audit::{Audit, append_audit};
use crate::platform::authz::{require_permission, res, res_id};
use crate::platform::context::Ctx;
use axum::extract::{Path, Query};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Extension, Router, extract::State};
use chrono::{Datelike, NaiveDate};
use serde::Deserialize;
use serde_json::{Value, json};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/v1/hr/leave", get(leave))
        .route("/v1/hr/leave/requests", post(apply))
        .route("/v1/hr/leave/requests/{id}/decide", post(decide))
        .route("/v1/hr/leave/requests/{id}/cancel", post(cancel))
        .route("/v1/hr/leave/balances", get(all_balances))
        .route("/v1/hr/leave/allocate", post(allocate))
        .route("/v1/hr/leave/adjust", post(adjust))
        .route("/v1/hr/leave/types", post(save_type))
        .route("/v1/hr/holidays", post(save_holiday))
        .route("/v1/hr/holidays/remove", post(remove_holiday))
        .route("/v1/hr/leave/blocks", post(add_block))
        .route("/v1/hr/leave/blocks/{id}/remove", post(remove_block))
        .route("/v1/hr/attendance", get(attendance))
        .route("/v1/hr/attendance/mark", post(mark))
        .route("/v1/hr/attendance/requests", post(ask_correction))
        .route("/v1/hr/attendance/requests/{id}/decide", post(decide_correction))
        .route("/v1/hr/shifts", get(shifts))
        .route("/v1/hr/shifts/times", post(save_shift_time))
        .route("/v1/hr/shifts/requests", post(ask_shift))
        .route("/v1/hr/shifts/requests/{id}/decide", post(decide_shift))
}

const REQUEST: &str = r#"r.id, r.user_id AS "userId", u.display_name AS name, r.leave_type AS "leaveType", t.name AS "typeName", r.from_day AS "fromDay",
    r.to_day AS "toDay", r.half_day AS "halfDay", r.days::float AS days, r.reason, r.status, d.display_name AS "decidedBy",
    r.decision_note AS "decisionNote", r.created_at AS "createdAt"
    FROM hr_leave_request r JOIN app_user u ON u.id = r.user_id JOIN hr_leave_type t ON t.code = r.leave_type LEFT JOIN app_user d ON d.id = r.decided_by"#;

#[derive(Deserialize)]
struct YearQ {
    year: Option<i32>,
}

/// The leave page: my balances and requests, what waits for my decision, the year's holidays.
async fn leave(State(st): St, Extension(ctx): Cx, Query(qs): Query<YearQ>) -> ApiResult<Response> {
    let year = qs.year.filter(|y| (2000..=2100).contains(y)).unwrap_or_else(|| today().year());
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let types = q
        .rows(
            r#"SELECT code, name, days_per_year::float AS "daysPerYear", paid, needs_balance AS "needsBalance", carry_max::float AS "carryMax",
                      encashable, max_at_once::float AS "maxAtOnce", active FROM hr_leave_type ORDER BY sort, name"#,
            &[],
        )
        .await?;
    ensure_leave_year(&q, &ctx, &ctx.user.id, year).await?;
    let bal = balances(&q, &ctx.user.id, year).await?;
    let mine = q.rows(&format!("SELECT {REQUEST} WHERE r.user_id = $1 ORDER BY r.from_day DESC LIMIT 60"), &p![&ctx.user.id]).await?;
    let waiting = q.rows(&format!("SELECT {REQUEST} WHERE r.status = 'pending' AND {} ORDER BY r.from_day", decidable("r")), &decide_params(&ctx)).await?;
    let holidays = q
        .rows("SELECT day, name FROM hr_holiday WHERE facility_id = $1 AND extract(year FROM day)::int = $2::int ORDER BY day", &p![&ctx.facility_id, year])
        .await?;
    let blocks = q
        .rows(r#"SELECT id, from_day AS "fromDay", to_day AS "toDay", reason FROM hr_leave_block WHERE facility_id = $1 AND to_day >= current_date - 30 ORDER BY from_day"#, &p![&ctx.facility_id])
        .await?;
    let has_record = q.opt("SELECT 1 AS x FROM hr_employee WHERE user_id = $1", &p![&ctx.user.id]).await?.is_some();
    q.commit().await?;
    Ok(ok(json!({
        "year": year, "types": types, "balances": bal, "mine": mine, "toDecide": waiting, "holidays": holidays, "blocks": blocks,
        "hasRecord": has_record, "canHr": ctx.has(HR),
    })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ApplyIn {
    leave_type: String,
    from_day: String,
    to_day: String,
    #[serde(default)]
    half_day: bool,
    #[serde(default)]
    reason: Option<String>,
    /// The HR office can enter leave for someone else.
    #[serde(default)]
    user_id: Option<String>,
}

/// Ask for leave. Days are counted on the person's working days only (roster, holidays and Sundays are left out).
async fn apply(State(st): St, Extension(ctx): Cx, body: Result<Body_<ApplyIn>, ApiError>) -> ApiResult<Response> {
    let b = take(body, "Invalid leave request")?;
    let who = b.user_id.clone().filter(|u| !u.is_empty() && *u != ctx.user.id);
    if let Some(u) = &who {
        require_permission(&st.db, &ctx, HR, res_id("hr_employee", u)).await?;
    }
    let uid = who.clone().unwrap_or_else(|| ctx.user.id.clone());
    let mut errs = vec![];
    let from = date_req(&mut errs, "fromDay", &b.from_day);
    let to = date_req(&mut errs, "toDay", &b.to_day);
    let reason = opt_text(&mut errs, "reason", &b.reason, 300);
    if to < from {
        errs.push("toDay: cannot be before the first day".into());
    }
    if b.half_day && to != from {
        errs.push("halfDay: a half day is for a single date".into());
    }
    if (to - from).num_days() > 180 {
        errs.push("toDay: at most 180 days in one request".into());
    }
    finish_checks("Invalid leave request", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    // The staff record is locked so two requests cannot both use the same days of balance.
    let e = match is_uuid(&uid) {
        true => q.opt("SELECT joined_on, status FROM hr_employee WHERE user_id = $1 AND facility_id = $2 FOR UPDATE", &p![&uid, &ctx.facility_id]).await?,
        false => None,
    }
    .ok_or_else(|| ApiError::conflict("no_record", "There is no staff record yet — ask the HR office to open one"))?;
    if e.s("status") == "left" || from.to_string() < e.s("joined_on") {
        return Err(ApiError::conflict("not_in_service", "These dates are outside the person's service"));
    }
    let t = q
        .opt("SELECT name, needs_balance, max_at_once::float AS max FROM hr_leave_type WHERE code = $1 AND active", &p![&b.leave_type])
        .await?
        .ok_or_else(|| ApiError::bad_request("leaveType: unknown leave type"))?;
    if q.opt(
        "SELECT 1 AS x FROM hr_leave_request WHERE user_id = $1 AND status IN ('pending','approved') AND from_day <= $3::date AND to_day >= $2::date",
        &p![&uid, from.to_string(), to.to_string()],
    )
    .await?
    .is_some()
    {
        return Err(ApiError::conflict("overlap", "There is already leave on these dates"));
    }
    if who.is_none() && !ctx.has(HR) {
        if let Some(bl) = q
            .opt("SELECT reason FROM hr_leave_block WHERE facility_id = $1 AND from_day <= $3::date AND to_day >= $2::date", &p![&ctx.facility_id, from.to_string(), to.to_string()])
            .await?
        {
            return Err(ApiError::conflict("leave_blocked", format!("Leave on these dates goes through the HR office: {}", bl.s("reason"))));
        }
    }
    let off = days_off(&q, &ctx, &uid, from, to).await?;
    let days = mohan_core::hr::leave_days(from, to, b.half_day, |d| off.contains(&d));
    if days <= 0.0 {
        return Err(ApiError::conflict("no_working_days", "These dates are all days off — no leave is needed"));
    }
    if who.is_none() && t.f("max").is_some_and(|m| days > m) {
        return Err(ApiError::conflict("too_long", format!("{} is at most {} days at a time", t.s("name"), t.f("max").unwrap_or(0.0))));
    }
    if t.b("needs_balance") {
        ensure_leave_year(&q, &ctx, &uid, from.year()).await?;
        let left = left_of(&q, &uid, &b.leave_type, from.year()).await?;
        if left < days {
            return Err(ApiError::conflict("no_balance", format!("Only {left} day(s) of {} left; this needs {days}", t.s("name"))).with(json!({ "left": left, "days": days })));
        }
    }
    let r = q
        .one(
            "INSERT INTO hr_leave_request (facility_id, user_id, leave_type, from_day, to_day, half_day, days, reason)
             VALUES ($1,$2,$3,$4::date,$5::date,$6,$7::numeric,$8) RETURNING id",
            &p![&ctx.facility_id, &uid, &b.leave_type, from.to_string(), to.to_string(), b.half_day, days, reason],
        )
        .await?;
    append_audit(&q, &Audit::new("hr.leave_apply", "success").by(&ctx).resource("hr_leave_request", r.s("id")).details(json!({ "days": days, "type": b.leave_type }))).await?;
    q.commit().await?;
    Ok(created(json!({ "id": r.s("id"), "days": days })))
}

async fn left_of(q: &Tx<'_>, user_id: &str, code: &str, year: i32) -> ApiResult<f64> {
    Ok(balances(q, user_id, year).await?.iter().find(|x| x.s("code") == code).and_then(|x| x.f("left")).unwrap_or(0.0))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Decision {
    pub approve: bool,
    #[serde(default)]
    pub note: Option<String>,
}

/// A pending request at this campus, locked for the decision (404 otherwise), after checking who may decide it.
pub async fn pending(q: &Tx<'_>, ctx: &Ctx, table: &str, what: &str, id: &str) -> ApiResult<Value> {
    let r = match is_uuid(id) {
        true => q.opt(&format!("SELECT * FROM {table} WHERE id = $1 AND facility_id = $2 FOR UPDATE"), &p![id, &ctx.facility_id]).await?,
        false => None,
    }
    .ok_or_else(|| ApiError::not_found(what))?;
    may_decide(q, ctx, &r.s("user_id")).await?;
    if r.s("status") != "pending" {
        return Err(ApiError::conflict("already_decided", "This request has already been decided"));
    }
    Ok(r)
}

async fn decide(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<Decision>, ApiError>) -> ApiResult<Response> {
    let b = take(body, "Invalid decision")?;
    let mut errs = vec![];
    let note = opt_text(&mut errs, "note", &b.note, 300);
    if !b.approve && note.is_none() {
        errs.push("note: say why the leave is refused".into());
    }
    finish_checks("Invalid decision", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let r = pending(&q, &ctx, "hr_leave_request", "Leave request", &id).await?;
    if b.approve {
        let t = q.one("SELECT name, needs_balance FROM hr_leave_type WHERE code = $1", &p![r.s("leave_type")]).await?;
        let year = NaiveDate::parse_from_str(&r.s("from_day"), "%Y-%m-%d").map(|d| d.year()).unwrap_or_else(|_| today().year());
        // "Left" already counts this pending request, so it only has to be zero or more.
        if t.b("needs_balance") && left_of(&q, &r.s("user_id"), &r.s("leave_type"), year).await? < 0.0 {
            return Err(ApiError::conflict("no_balance", format!("Not enough {} left for this request", t.s("name"))));
        }
    }
    q.exec(
        "UPDATE hr_leave_request SET status = $2, decided_by = $3, decided_at = now(), decision_note = $4 WHERE id = $1",
        &p![&id, if b.approve { "approved" } else { "rejected" }, &ctx.user.id, note],
    )
    .await?;
    append_audit(&q, &Audit::new("hr.leave_decide", "success").by(&ctx).resource("hr_leave_request", &id).details(json!({ "approve": b.approve }))).await?;
    q.commit().await?;
    Ok(ok(json!({ "ok": true })))
}

/// Cancel leave: your own while it is still ahead, or anyone's by the HR office or the supervisor.
async fn cancel(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let r = match is_uuid(&id) {
        true => q.opt("SELECT user_id, status, from_day FROM hr_leave_request WHERE id = $1 AND facility_id = $2 FOR UPDATE", &p![&id, &ctx.facility_id]).await?,
        false => None,
    }
    .ok_or_else(|| ApiError::not_found("Leave request"))?;
    let own = r.s("user_id") == ctx.user.id;
    if !own {
        may_decide(&q, &ctx, &r.s("user_id")).await?;
    }
    match r.s("status").as_str() {
        "pending" => {}
        "approved" if !own || r.s("from_day") > today().to_string() || ctx.has(HR) => {}
        "approved" => return Err(ApiError::conflict("already_taken", "This leave has started — ask the HR office to change it")),
        _ => return Err(ApiError::conflict("already_decided", "This request is already closed")),
    }
    q.exec("UPDATE hr_leave_request SET status = 'cancelled', decided_by = $2, decided_at = now() WHERE id = $1", &p![&id, &ctx.user.id]).await?;
    append_audit(&q, &Audit::new("hr.leave_cancel", "success").by(&ctx).resource("hr_leave_request", &id)).await?;
    q.commit().await?;
    Ok(ok(json!({ "ok": true })))
}

/// Everyone's leave for the year, one row per person (HR office and accounts).
async fn all_balances(State(st): St, Extension(ctx): Cx, Query(qs): Query<YearQ>) -> ApiResult<Response> {
    if !ctx.has(PAY) {
        require_permission(&st.db, &ctx, HR, res("hr_leave_allocation")).await?;
    }
    let year = qs.year.filter(|y| (2000..=2100).contains(y)).unwrap_or_else(|| today().year());
    let rows = st
        .db
        .rows(
            r#"SELECT e.user_id AS "userId", u.display_name AS name, t.code,
                      (COALESCE(a.days, 0) + COALESCE((SELECT sum(j.days) FROM hr_leave_adjustment j
                          WHERE j.user_id = e.user_id AND j.leave_type = t.code AND j.year = $2::int), 0))::float AS allowed,
                      COALESCE((SELECT sum(r.days) FROM hr_leave_request r WHERE r.user_id = e.user_id AND r.leave_type = t.code
                          AND r.status = 'approved' AND extract(year FROM r.from_day)::int = $2::int), 0)::float AS used
                 FROM hr_employee e JOIN app_user u ON u.id = e.user_id CROSS JOIN hr_leave_type t
                 LEFT JOIN hr_leave_allocation a ON a.user_id = e.user_id AND a.leave_type = t.code AND a.year = $2::int
                WHERE e.facility_id = $1 AND e.status <> 'left' AND t.active ORDER BY u.display_name, e.user_id, t.sort, t.name"#,
            &p![&ctx.facility_id, year],
        )
        .await?;
    let mut people: Vec<Value> = vec![];
    for r in rows {
        if people.last().map(|p| p.s("userId")) != Some(r.s("userId")) {
            people.push(json!({ "userId": r.s("userId"), "name": r.s("name"), "types": {} }));
        }
        let (allowed, used) = (r.f("allowed").unwrap_or(0.0), r.f("used").unwrap_or(0.0));
        if let Some(p) = people.last_mut() {
            p["types"][r.s("code")] = json!({ "allowed": allowed, "used": used, "left": allowed - used });
        }
    }
    Ok(ok(json!({ "year": year, "people": people })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AllocateIn {
    year: i32,
    #[serde(default)]
    user_id: Option<String>,
}

/// Give the year's leave allowance to everyone in service (or to one person). Running it twice changes nothing.
async fn allocate(State(st): St, Extension(ctx): Cx, body: Result<Body_<AllocateIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, HR, res("hr_leave_allocation")).await?;
    let b = take(body, "Invalid allocation")?;
    if !(2000..=2100).contains(&b.year) || b.year > today().year() + 1 {
        return Err(ApiError::bad_request("year: this year or the next"));
    }
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let staff = q
        .rows(
            "SELECT user_id, joined_on FROM hr_employee WHERE facility_id = $1 AND status <> 'left' AND ($2::uuid IS NULL OR user_id = $2::uuid)",
            &p![&ctx.facility_id, b.user_id.clone().filter(|u| is_uuid(u))],
        )
        .await?;
    let (mut people, mut entries) = (0, 0);
    for e in staff {
        let joined = NaiveDate::parse_from_str(&e.s("joined_on"), "%Y-%m-%d").unwrap_or_else(|_| today());
        let n = allocate_leave(&q, &ctx, &e.s("user_id"), joined, b.year).await?;
        people += usize::from(n > 0);
        entries += n;
    }
    append_audit(&q, &Audit::new("hr.leave_allocate", "success").by(&ctx).resource_type("hr_leave_allocation").details(json!({ "year": b.year, "entries": entries }))).await?;
    q.commit().await?;
    Ok(ok(json!({ "people": people, "entries": entries })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AdjustIn {
    user_id: String,
    leave_type: String,
    year: i32,
    days: f64,
    kind: String,
    #[serde(default)]
    note: Option<String>,
}

/// Add or take away leave outside the yearly allowance: compensatory off earned, leave paid out, a correction.
/// Leave paid out is also put on the month's payroll as an earning.
async fn adjust(State(st): St, Extension(ctx): Cx, body: Result<Body_<AdjustIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, HR, res_id("hr_employee", &b_user(&body))).await?;
    let b = take(body, "Invalid adjustment")?;
    let mut errs = vec![];
    check_enum(&mut errs, "kind", &b.kind, &["comp_off", "encashment", "correction"]);
    let note = opt_text(&mut errs, "note", &b.note, 300);
    let limit = if b.kind == "correction" { -60.0 } else { 0.5 };
    check_num(&mut errs, "days", Some(b.days), limit, 60.0);
    if b.days == 0.0 || (b.days * 2.0).fract() != 0.0 {
        errs.push("days: whole or half days".into());
    }
    if b.kind == "correction" && note.is_none() {
        errs.push("note: say what is being corrected".into());
    }
    if !(2000..=2100).contains(&b.year) {
        errs.push("year: not a year".into());
    }
    finish_checks("Invalid adjustment", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let e = match is_uuid(&b.user_id) {
        true => q.opt("SELECT user_id FROM hr_employee WHERE user_id = $1 AND facility_id = $2 FOR UPDATE", &p![&b.user_id, &ctx.facility_id]).await?,
        false => None,
    };
    if e.is_none() {
        return Err(ApiError::not_found("Staff record"));
    }
    let t = q.opt("SELECT name, encashable FROM hr_leave_type WHERE code = $1 AND active", &p![&b.leave_type]).await?.ok_or_else(|| ApiError::bad_request("leaveType: unknown leave type"))?;
    let mut signed = b.days;
    let mut paid_out = None;
    if b.kind == "encashment" {
        if !t.b("encashable") {
            return Err(ApiError::conflict("not_encashable", format!("{} cannot be paid out", t.s("name"))));
        }
        let left = left_of(&q, &b.user_id, &b.leave_type, b.year).await?;
        if left < b.days {
            return Err(ApiError::conflict("no_balance", format!("Only {left} day(s) left")));
        }
        signed = -b.days;
        if let Some(a) = q.opt("SELECT basic FROM hr_pay_assignment WHERE user_id = $1 AND from_day <= current_date ORDER BY from_day DESC LIMIT 1", &p![&b.user_id]).await? {
            let amount = mohan_core::hr::leave_encashment(a.i("basic"), b.days);
            if amount > 0 {
                q.exec(
                    "INSERT INTO hr_pay_extra (facility_id, user_id, month, label, kind, amount, created_by) VALUES ($1,$2,$3,$4,'earning',$5,$6)",
                    &p![&ctx.facility_id, &b.user_id, mohan_core::hr::month_of(today()), format!("Leave paid out ({} days of {})", b.days, t.s("name")), amount, &ctx.user.id],
                )
                .await?;
                paid_out = Some(amount);
            }
        }
    }
    q.exec(
        "INSERT INTO hr_leave_adjustment (user_id, leave_type, year, days, kind, note, created_by) VALUES ($1,$2,$3::int,$4::numeric,$5,$6,$7)",
        &p![&b.user_id, &b.leave_type, b.year, signed, &b.kind, note, &ctx.user.id],
    )
    .await?;
    append_audit(&q, &Audit::new("hr.leave_adjust", "success").by(&ctx).resource("hr_employee", &b.user_id).details(json!({ "kind": b.kind, "days": signed, "type": b.leave_type }))).await?;
    q.commit().await?;
    Ok(created(json!({ "days": signed, "paidOut": paid_out })))
}

fn b_user(body: &Result<Body_<AdjustIn>, ApiError>) -> String {
    body.as_ref().map(|b| b.0.user_id.clone()).unwrap_or_default()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TypeIn {
    code: String,
    name: String,
    days_per_year: f64,
    paid: bool,
    needs_balance: bool,
    #[serde(default)]
    carry_max: f64,
    #[serde(default)]
    encashable: bool,
    #[serde(default)]
    max_at_once: Option<f64>,
    #[serde(default = "yes")]
    active: bool,
}

fn yes() -> bool {
    true
}

async fn save_type(State(st): St, Extension(ctx): Cx, body: Result<Body_<TypeIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, HR, res("hr_leave_type")).await?;
    let b = take(body, "Invalid leave type")?;
    let mut errs = vec![];
    let code = b.code.trim().to_uppercase();
    if !(2..=6).contains(&code.len()) || !code.chars().all(|c| c.is_ascii_alphanumeric()) {
        errs.push("code: 2–6 letters or digits".into());
    }
    let name = req_text(&mut errs, "name", &b.name, 3, 60);
    check_num(&mut errs, "daysPerYear", Some(b.days_per_year), 0.0, 366.0);
    check_num(&mut errs, "carryMax", Some(b.carry_max), 0.0, 366.0);
    check_num(&mut errs, "maxAtOnce", b.max_at_once, 0.5, 366.0);
    finish_checks("Invalid leave type", errs)?;
    st.db
        .exec(
            "INSERT INTO hr_leave_type (code, name, days_per_year, paid, needs_balance, carry_max, encashable, max_at_once, active, sort)
             VALUES ($1,$2,$3::numeric,$4,$5,$6::numeric,$7,$8::numeric,$9, 50)
             ON CONFLICT (code) DO UPDATE SET name = $2, days_per_year = $3::numeric, paid = $4, needs_balance = $5, carry_max = $6::numeric,
               encashable = $7, max_at_once = $8::numeric, active = $9",
            &p![&code, name, b.days_per_year, b.paid, b.needs_balance, b.carry_max, b.encashable, b.max_at_once, b.active],
        )
        .await?;
    Ok(ok(json!({ "code": code })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HolidayIn {
    day: String,
    #[serde(default)]
    name: Option<String>,
}

async fn save_holiday(State(st): St, Extension(ctx): Cx, body: Result<Body_<HolidayIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, HR, res("hr_holiday")).await?;
    let b = take(body, "Invalid holiday")?;
    let mut errs = vec![];
    let day = date_req(&mut errs, "day", &b.day);
    let name = req_text(&mut errs, "name", b.name.as_deref().unwrap_or(""), 2, 60);
    finish_checks("Invalid holiday", errs)?;
    st.db
        .exec("INSERT INTO hr_holiday (facility_id, day, name) VALUES ($1,$2::date,$3) ON CONFLICT (facility_id, day) DO UPDATE SET name = $3", &p![&ctx.facility_id, day.to_string(), name])
        .await?;
    Ok(ok(json!({ "ok": true })))
}

async fn remove_holiday(State(st): St, Extension(ctx): Cx, body: Result<Body_<HolidayIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, HR, res("hr_holiday")).await?;
    let b = take(body, "Invalid holiday")?;
    let mut errs = vec![];
    let day = date_req(&mut errs, "day", &b.day);
    finish_checks("Invalid holiday", errs)?;
    st.db.exec("DELETE FROM hr_holiday WHERE facility_id = $1 AND day = $2::date", &p![&ctx.facility_id, day.to_string()]).await?;
    Ok(ok(json!({ "ok": true })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BlockIn {
    from_day: String,
    to_day: String,
    reason: String,
}

async fn add_block(State(st): St, Extension(ctx): Cx, body: Result<Body_<BlockIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, HR, res("hr_leave_block")).await?;
    let b = take(body, "Invalid dates")?;
    let mut errs = vec![];
    let from = date_req(&mut errs, "fromDay", &b.from_day);
    let to = date_req(&mut errs, "toDay", &b.to_day);
    let reason = req_text(&mut errs, "reason", &b.reason, 3, 120);
    if to < from {
        errs.push("toDay: cannot be before the first day".into());
    }
    finish_checks("Invalid dates", errs)?;
    let r = st
        .db
        .one(
            "INSERT INTO hr_leave_block (facility_id, from_day, to_day, reason, created_by) VALUES ($1,$2::date,$3::date,$4,$5) RETURNING id",
            &p![&ctx.facility_id, from.to_string(), to.to_string(), reason, &ctx.user.id],
        )
        .await?;
    Ok(created(json!({ "id": r.s("id") })))
}

async fn remove_block(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, HR, res_id("hr_leave_block", &id)).await?;
    if is_uuid(&id) {
        st.db.exec("DELETE FROM hr_leave_block WHERE id = $1 AND facility_id = $2", &p![&id, &ctx.facility_id]).await?;
    }
    Ok(ok(json!({ "ok": true })))
}

// ---------------- attendance ----------------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MonthQ {
    month: Option<String>,
    user_id: Option<String>,
}

const CORRECTION: &str = r#"a.id, a.user_id AS "userId", u.display_name AS name, a.day, a.wanted, a.reason, a.status, a.created_at AS "createdAt"
    FROM hr_attendance_request a JOIN app_user u ON u.id = a.user_id"#;

/// The month's attendance sheet: everyone for the HR office and accounts, your own otherwise.
async fn attendance(State(st): St, Extension(ctx): Cx, Query(qs): Query<MonthQ>) -> ApiResult<Response> {
    let month = qs.month.filter(|m| !m.is_empty()).unwrap_or_else(|| mohan_core::hr::month_of(today()));
    let (first, days) = mohan_core::hr::month_bounds(&month).ok_or_else(|| ApiError::bad_request("month: use YYYY-MM"))?;
    let all = ctx.has(HR) || ctx.has(PAY);
    let only = match (all, qs.user_id.filter(|u| is_uuid(u))) {
        (true, u) => u,
        (false, _) => Some(ctx.user.id.clone()),
    };
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let sh = sheet(&q, &ctx, first, days, only.as_deref()).await?;
    let settings = pay_settings(&q, &ctx).await?;
    let names = q
        .rows(
            r#"SELECT e.user_id, u.display_name, e.employee_no FROM hr_employee e JOIN app_user u ON u.id = e.user_id
                WHERE e.facility_id = $1 AND ($2::uuid IS NULL OR e.user_id = $2::uuid) ORDER BY u.display_name"#,
            &p![&ctx.facility_id, only],
        )
        .await?;
    let people: Vec<Value> = names
        .iter()
        .filter_map(|n| {
            let uid = n.s("user_id");
            let codes = sh.rows.get(&uid)?;
            if codes.iter().all(|c| *c == "-") {
                return None;
            }
            Some(json!({
                "userId": uid, "name": n.s("display_name"), "employeeNo": n.s("employee_no"), "codes": codes,
                "totals": totals(codes, settings.unmarked_absent), "overtimeMin": sh.overtime_min.get(&uid), "lateDays": sh.late.get(&uid),
            }))
        })
        .collect();
    let mine = q.rows(&format!("SELECT {CORRECTION} WHERE a.user_id = $1 ORDER BY a.day DESC LIMIT 30"), &p![&ctx.user.id]).await?;
    let waiting = q.rows(&format!("SELECT {CORRECTION} WHERE a.status = 'pending' AND {} ORDER BY a.day", decidable("a")), &decide_params(&ctx)).await?;
    q.commit().await?;
    Ok(ok(json!({
        "month": month, "days": days, "firstWeekday": first.weekday().num_days_from_monday(), "today": today().to_string(),
        "people": people, "mine": mine, "toDecide": waiting, "canHr": ctx.has(HR), "everyone": all, "unmarkedAbsent": settings.unmarked_absent,
    })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct MarkIn {
    user_id: String,
    day: String,
    /// present | half_day | absent | on_duty | clear
    status: String,
    #[serde(default)]
    note: Option<String>,
}

async fn put_mark(q: &Tx<'_>, ctx: &Ctx, user_id: &str, day: NaiveDate, status: &str, source: &str, note: Option<String>) -> ApiResult<()> {
    q.exec(
        "INSERT INTO hr_attendance (user_id, day, facility_id, status, source, note, marked_by) VALUES ($1,$2::date,$3,$4,$5,$6,$7)
         ON CONFLICT (user_id, day) DO UPDATE SET status = $4, source = $5, note = $6, marked_by = $7, updated_at = now()",
        &p![user_id, day.to_string(), &ctx.facility_id, status, source, note, &ctx.user.id],
    )
    .await?;
    Ok(())
}

/// The day must be one the person was in service at this campus, and not in the future.
async fn check_day(q: &Tx<'_>, ctx: &Ctx, user_id: &str, day: NaiveDate) -> ApiResult<()> {
    let e = match is_uuid(user_id) {
        true => q.opt("SELECT joined_on, last_day FROM hr_employee WHERE user_id = $1 AND facility_id = $2", &p![user_id, &ctx.facility_id]).await?,
        false => None,
    }
    .ok_or_else(|| ApiError::conflict("no_record", "There is no staff record yet — ask the HR office to open one"))?;
    let d = day.to_string();
    if day > today() || d < e.s("joined_on") || e.os("last_day").is_some_and(|l| d > l) {
        return Err(ApiError::bad_request("day: a day in service, not in the future"));
    }
    Ok(())
}

/// The HR office marks (or clears) a day by hand.
async fn mark(State(st): St, Extension(ctx): Cx, body: Result<Body_<MarkIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, HR, res("hr_attendance")).await?;
    let b = take(body, "Invalid mark")?;
    let mut errs = vec![];
    check_enum(&mut errs, "status", &b.status, &["present", "half_day", "absent", "on_duty", "clear"]);
    let day = date_req(&mut errs, "day", &b.day);
    let note = opt_text(&mut errs, "note", &b.note, 200);
    finish_checks("Invalid mark", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    check_day(&q, &ctx, &b.user_id, day).await?;
    if b.status == "clear" {
        q.exec("DELETE FROM hr_attendance WHERE user_id = $1 AND day = $2::date", &p![&b.user_id, day.to_string()]).await?;
    } else {
        put_mark(&q, &ctx, &b.user_id, day, &b.status, "manual", note).await?;
    }
    append_audit(&q, &Audit::new("hr.attendance_mark", "success").by(&ctx).resource("hr_employee", &b.user_id).details(json!({ "day": day.to_string(), "status": b.status }))).await?;
    q.commit().await?;
    Ok(ok(json!({ "ok": true })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CorrectionIn {
    day: String,
    wanted: String,
    reason: String,
}

/// Ask for a day's attendance to be put right (forgot to check in, worked at another site).
async fn ask_correction(State(st): St, Extension(ctx): Cx, body: Result<Body_<CorrectionIn>, ApiError>) -> ApiResult<Response> {
    let b = take(body, "Invalid request")?;
    let mut errs = vec![];
    check_enum(&mut errs, "wanted", &b.wanted, &["present", "half_day", "on_duty"]);
    let day = date_req(&mut errs, "day", &b.day);
    let reason = req_text(&mut errs, "reason", &b.reason, 3, 300);
    if day < today() - chrono::Duration::days(62) {
        errs.push("day: within the last two months".into());
    }
    finish_checks("Invalid request", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    check_day(&q, &ctx, &ctx.user.id, day).await?;
    if q.opt("SELECT 1 AS x FROM hr_attendance_request WHERE user_id = $1 AND day = $2::date AND status = 'pending'", &p![&ctx.user.id, day.to_string()]).await?.is_some() {
        return Err(ApiError::conflict("already_asked", "There is already a request for this day"));
    }
    let r = q
        .one(
            "INSERT INTO hr_attendance_request (facility_id, user_id, day, wanted, reason) VALUES ($1,$2,$3::date,$4,$5) RETURNING id",
            &p![&ctx.facility_id, &ctx.user.id, day.to_string(), &b.wanted, reason],
        )
        .await?;
    q.commit().await?;
    Ok(created(json!({ "id": r.s("id") })))
}

async fn decide_correction(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<Decision>, ApiError>) -> ApiResult<Response> {
    let b = take(body, "Invalid decision")?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let r = pending(&q, &ctx, "hr_attendance_request", "Request", &id).await?;
    if b.approve {
        let day = NaiveDate::parse_from_str(&r.s("day"), "%Y-%m-%d").map_err(|_| ApiError::internal("bad day"))?;
        put_mark(&q, &ctx, &r.s("user_id"), day, &r.s("wanted"), "request", r.os("reason")).await?;
    }
    q.exec(
        "UPDATE hr_attendance_request SET status = $2, decided_by = $3, decided_at = now() WHERE id = $1",
        &p![&id, if b.approve { "approved" } else { "rejected" }, &ctx.user.id],
    )
    .await?;
    append_audit(&q, &Audit::new("hr.attendance_decide", "success").by(&ctx).resource("hr_attendance_request", &id).details(json!({ "approve": b.approve }))).await?;
    q.commit().await?;
    Ok(ok(json!({ "ok": true })))
}

// ---------------- shifts ----------------

const SHIFT_REQ: &str = r#"a.id, a.user_id AS "userId", u.display_name AS name, a.day, a.shift, a.reason, a.status, a.created_at AS "createdAt",
    (SELECT d.shift FROM duty_shift d WHERE d.facility_id = a.facility_id AND d.user_id = a.user_id AND d.day = a.day) AS "rostered"
    FROM hr_shift_request a JOIN app_user u ON u.id = a.user_id"#;

async fn shifts(State(st): St, Extension(ctx): Cx) -> ApiResult<Response> {
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let mut times = vec![];
    for s in ["morning", "evening", "night"] {
        let own = q.opt("SELECT 1 AS x FROM hr_shift_time WHERE facility_id = $1 AND shift = $2", &p![&ctx.facility_id, s]).await?.is_some();
        if let Some(w) = shift_window(&q, &ctx, s).await? {
            let hm = |m: i32| format!("{:02}:{:02}", m / 60, m % 60);
            times.push(json!({ "shift": s, "starts": hm(w.start_min), "ends": hm(w.end_min), "graceMin": w.grace_min, "isDefault": !own }));
        }
    }
    let mine = q.rows(&format!("SELECT {SHIFT_REQ} WHERE a.user_id = $1 ORDER BY a.day DESC LIMIT 30"), &p![&ctx.user.id]).await?;
    let waiting = q.rows(&format!("SELECT {SHIFT_REQ} WHERE a.status = 'pending' AND {} ORDER BY a.day", decidable("a")), &decide_params(&ctx)).await?;
    q.commit().await?;
    Ok(ok(json!({ "times": times, "mine": mine, "toDecide": waiting, "canHr": ctx.has(HR) })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ShiftTimeIn {
    shift: String,
    starts: String,
    ends: String,
    grace_min: i64,
}

async fn save_shift_time(State(st): St, Extension(ctx): Cx, body: Result<Body_<ShiftTimeIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, HR, res("hr_shift_time")).await?;
    let b = take(body, "Invalid shift hours")?;
    let mut errs = vec![];
    check_enum(&mut errs, "shift", &b.shift, &["morning", "evening", "night"]);
    for (k, v) in [("starts", &b.starts), ("ends", &b.ends)] {
        if chrono::NaiveTime::parse_from_str(v, "%H:%M").is_err() {
            errs.push(format!("{k}: use HH:MM"));
        }
    }
    check_num(&mut errs, "graceMin", Some(b.grace_min as f64), 0.0, 120.0);
    if b.starts == b.ends {
        errs.push("ends: cannot be the same as the start".into());
    }
    finish_checks("Invalid shift hours", errs)?;
    st.db
        .exec(
            "INSERT INTO hr_shift_time (facility_id, shift, starts, ends, grace_min) VALUES ($1,$2,$3::time,$4::time,$5)
             ON CONFLICT (facility_id, shift) DO UPDATE SET starts = $3::time, ends = $4::time, grace_min = $5",
            &p![&ctx.facility_id, &b.shift, &b.starts, &b.ends, b.grace_min],
        )
        .await?;
    Ok(ok(json!({ "ok": true })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ShiftAsk {
    day: String,
    shift: String,
    reason: String,
}

/// Ask for a different shift (or a day off) on a coming day. Approval changes the roster itself.
async fn ask_shift(State(st): St, Extension(ctx): Cx, body: Result<Body_<ShiftAsk>, ApiError>) -> ApiResult<Response> {
    let b = take(body, "Invalid request")?;
    let mut errs = vec![];
    check_enum(&mut errs, "shift", &b.shift, &["morning", "evening", "night", "on_call", "off"]);
    let day = date_req(&mut errs, "day", &b.day);
    let reason = req_text(&mut errs, "reason", &b.reason, 3, 300);
    if day < today() || day > today() + chrono::Duration::days(92) {
        errs.push("day: from today up to three months ahead".into());
    }
    finish_checks("Invalid request", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    if q.opt("SELECT 1 AS x FROM hr_shift_request WHERE user_id = $1 AND day = $2::date AND status = 'pending'", &p![&ctx.user.id, day.to_string()]).await?.is_some() {
        return Err(ApiError::conflict("already_asked", "There is already a request for this day"));
    }
    let r = q
        .one(
            "INSERT INTO hr_shift_request (facility_id, user_id, day, shift, reason) VALUES ($1,$2,$3::date,$4,$5) RETURNING id",
            &p![&ctx.facility_id, &ctx.user.id, day.to_string(), &b.shift, reason],
        )
        .await?;
    q.commit().await?;
    Ok(created(json!({ "id": r.s("id") })))
}

async fn decide_shift(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<Decision>, ApiError>) -> ApiResult<Response> {
    let b = take(body, "Invalid decision")?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let r = pending(&q, &ctx, "hr_shift_request", "Request", &id).await?;
    if b.approve {
        q.exec(
            "INSERT INTO duty_shift (facility_id, user_id, day, shift, created_by) VALUES ($1,$2,$3::date,$4,$5)
             ON CONFLICT (facility_id, user_id, day) DO UPDATE SET shift = $4",
            &p![&ctx.facility_id, r.s("user_id"), r.s("day"), r.s("shift"), &ctx.user.id],
        )
        .await?;
    }
    q.exec("UPDATE hr_shift_request SET status = $2, decided_by = $3, decided_at = now() WHERE id = $1", &p![&id, if b.approve { "approved" } else { "rejected" }, &ctx.user.id]).await?;
    append_audit(&q, &Audit::new("hr.shift_decide", "success").by(&ctx).resource("hr_shift_request", &id).details(json!({ "approve": b.approve }))).await?;
    q.commit().await?;
    Ok(ok(json!({ "ok": true })))
}
