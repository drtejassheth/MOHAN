//! Adm2d — expense claims, advances and travel; salaries, the monthly payroll run, payslips and the final
//! settlement when someone leaves. Payroll reads the attendance sheet, unpaid leave, approved claims and
//! advances by itself, so nothing is typed twice. Features modelled on Frappe HRMS (expenses and payroll);
//! MOHAN's own code. Rates and limits are data the accounts office keeps — the seeded ones are examples.
use crate::app::{AppState, Body_, Cx, St, created, ok, take};
use crate::db::{RowExt, Tx};
use crate::error::{ApiError, ApiResult};
use crate::modules::chart::{opt_text, req_text};
use crate::modules::ed_common::*;
use crate::modules::hr_common::*;
use crate::modules::hr_leave::{Decision, pending};
use crate::modules::hr_people::event;
use crate::p;
use crate::platform::audit::{Audit, append_audit};
use crate::platform::authz::{require_permission, res, res_id};
use crate::platform::context::Ctx;
use axum::extract::Path;
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Extension, Router, extract::State};
use chrono::{Datelike, NaiveDate};
use mohan_core::hr::{PayComponent, PayKind, PayLine, TaxSlab, compute_pay};
use serde::Deserialize;
use serde_json::{Value, json};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/v1/hr/claims", get(claims).post(add_claim))
        .route("/v1/hr/claims/{id}/decide", post(decide_claim))
        .route("/v1/hr/claims/{id}/pay", post(pay_claim))
        .route("/v1/hr/advances", post(add_advance))
        .route("/v1/hr/advances/{id}/decide", post(decide_advance))
        .route("/v1/hr/advances/{id}/pay", post(pay_advance))
        .route("/v1/hr/advances/{id}/returned", post(advance_returned))
        .route("/v1/hr/travel", post(add_travel))
        .route("/v1/hr/travel/{id}/decide", post(decide_travel))
        .route("/v1/hr/payroll/setup", get(setup))
        .route("/v1/hr/payroll/components", post(save_component))
        .route("/v1/hr/payroll/structures", post(save_structure))
        .route("/v1/hr/payroll/assign", post(assign))
        .route("/v1/hr/payroll/extras", post(add_extra))
        .route("/v1/hr/payroll/extras/{id}/remove", post(remove_extra))
        .route("/v1/hr/payroll/settings", post(save_settings))
        .route("/v1/hr/payroll/slabs", post(save_slabs))
        .route("/v1/hr/tax/declaration", post(declare))
        .route("/v1/hr/tax/declaration/verify", post(verify_declaration))
        .route("/v1/hr/payroll/runs", get(runs).post(start_run))
        .route("/v1/hr/payroll/runs/{id}", get(run))
        .route("/v1/hr/payroll/runs/{id}/{step}", post(step_run))
        .route("/v1/hr/payslips/{id}", get(payslip))
        .route("/v1/hr/settlements", get(settlements))
        .route("/v1/hr/people/{id}/settlement", post(settle))
        .route("/v1/hr/settlements/{id}/{step}", post(step_settlement))
}

const MAX_MONEY: i64 = 5_000_000_00; // Rs 50 lakh: a guard against slips of the keyboard, not a policy

async fn need_pay(st: &AppState, ctx: &Ctx, ty: &str) -> ApiResult<()> {
    require_permission(&st.db, ctx, PAY, res(ty)).await.map(|_| ())
}

// ---------------- claims, advances, travel ----------------

const CLAIM: &str = r#"c.id, c.claim_no AS "claimNo", c.user_id AS "userId", u.display_name AS name, c.purpose, c.status, c.total,
    c.approved_total AS "approvedTotal", c.advance_used AS "advanceUsed", c.pay_via AS "payVia", c.pay_month AS "payMonth",
    c.decision_note AS "decisionNote", c.created_at AS "createdAt", c.paid_at AS "paidAt",
    (SELECT json_agg(json_build_object('id', l.id, 'day', l.day, 'type', x.name, 'description', l.description, 'amount', l.amount, 'approved', l.approved) ORDER BY l.day, l.id)
       FROM hr_claim_line l JOIN hr_expense_type x ON x.code = l.type_code WHERE l.claim_id = c.id) AS lines
    FROM hr_claim c JOIN app_user u ON u.id = c.user_id"#;
const ADVANCE: &str = r#"a.id, a.user_id AS "userId", u.display_name AS name, a.purpose, a.amount, a.settled, a.from_pay AS "fromPay", a.status,
    a.created_at AS "createdAt", a.paid_at AS "paidAt" FROM hr_advance a JOIN app_user u ON u.id = a.user_id"#;
const TRAVEL: &str = r#"a.id, a.user_id AS "userId", u.display_name AS name, a.purpose, a.place, a.from_day AS "fromDay", a.to_day AS "toDay",
    a.estimate, a.status, a.created_at AS "createdAt" FROM hr_travel_request a JOIN app_user u ON u.id = a.user_id"#;

/// The claims page: my claims, advances and travel; what waits for my decision; what accounts has to pay.
async fn claims(State(st): St, Extension(ctx): Cx) -> ApiResult<Response> {
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let (me, dp) = (p![&ctx.user.id], decide_params(&ctx));
    let types = q.rows("SELECT code, name FROM hr_expense_type WHERE active ORDER BY sort, name", &[]).await?;
    let mine = json!({
        "claims": q.rows(&format!("SELECT {CLAIM} WHERE c.user_id = $1 ORDER BY c.created_at DESC LIMIT 40"), &me).await?,
        "advances": q.rows(&format!("SELECT {ADVANCE} WHERE a.user_id = $1 ORDER BY a.created_at DESC LIMIT 20"), &me).await?,
        "travel": q.rows(&format!("SELECT {TRAVEL} WHERE a.user_id = $1 ORDER BY a.from_day DESC LIMIT 20"), &me).await?,
    });
    let waiting = json!({
        "claims": q.rows(&format!("SELECT {CLAIM} WHERE c.status = 'pending' AND {} ORDER BY c.created_at", decidable("c")), &dp).await?,
        "advances": q.rows(&format!("SELECT {ADVANCE} WHERE a.status = 'pending' AND {} ORDER BY a.created_at", decidable("a")), &dp).await?,
        "travel": q.rows(&format!("SELECT {TRAVEL} WHERE a.status = 'pending' AND {} ORDER BY a.from_day", decidable("a")), &dp).await?,
    });
    let to_pay = if ctx.has(PAY) {
        let f = p![&ctx.facility_id];
        json!({
            "claims": q.rows(&format!("SELECT {CLAIM} WHERE c.facility_id = $1 AND c.status = 'approved' ORDER BY c.created_at"), &f).await?,
            "advances": q.rows(&format!("SELECT {ADVANCE} WHERE a.facility_id = $1 AND (a.status = 'approved' OR (a.status = 'paid' AND a.settled < a.amount)) ORDER BY a.created_at"), &f).await?,
        })
    } else {
        Value::Null
    };
    q.commit().await?;
    Ok(ok(json!({ "types": types, "mine": mine, "toDecide": waiting, "toPay": to_pay, "canPay": ctx.has(PAY) })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ClaimLine {
    day: String,
    type_code: String,
    #[serde(default)]
    description: Option<String>,
    amount: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ClaimIn {
    purpose: String,
    lines: Vec<ClaimLine>,
    /// An advance already paid to me that this claim accounts for.
    #[serde(default)]
    advance_id: Option<String>,
}

async fn add_claim(State(st): St, Extension(ctx): Cx, body: Result<Body_<ClaimIn>, ApiError>) -> ApiResult<Response> {
    let b = take(body, "Invalid claim")?;
    let mut errs = vec![];
    let purpose = req_text(&mut errs, "purpose", &b.purpose, 3, 200);
    if b.lines.is_empty() || b.lines.len() > 40 {
        errs.push("lines: 1 to 40 expenses".into());
    }
    let mut lines = vec![];
    for (i, l) in b.lines.iter().enumerate() {
        let day = date_req(&mut errs, &format!("lines.{i}.day"), &l.day);
        if day > today() || day < today() - chrono::Duration::days(366) {
            errs.push(format!("lines.{i}.day: within the last year, not in the future"));
        }
        let amount = money(&mut errs, &format!("lines.{i}.amount"), l.amount, MAX_MONEY);
        lines.push((day, l.type_code.clone(), opt_text(&mut errs, &format!("lines.{i}.description"), &l.description, 200), amount));
    }
    finish_checks("Invalid claim", errs)?;
    let advance = b.advance_id.clone().filter(|a| !a.is_empty());
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    for (_, code, ..) in &lines {
        if q.opt("SELECT 1 AS x FROM hr_expense_type WHERE code = $1 AND active", &p![code]).await?.is_none() {
            return Err(ApiError::bad_request(format!("Unknown expense type {code}")));
        }
    }
    if let Some(a) = &advance {
        let ok_advance = is_uuid(a)
            && q.opt("SELECT 1 AS x FROM hr_advance WHERE id = $1 AND user_id = $2 AND status = 'paid' AND settled < amount", &p![a, &ctx.user.id]).await?.is_some();
        if !ok_advance {
            return Err(ApiError::bad_request("advanceId: not an advance of yours that is still open"));
        }
    }
    let total: i64 = lines.iter().map(|l| l.3).sum();
    let no = format!("CLM-{:04}", next_seq(&q, &ctx.facility_id, "claim").await?);
    let id = q
        .one(
            "INSERT INTO hr_claim (facility_id, claim_no, user_id, purpose, total, advance_id) VALUES ($1,$2,$3,$4,$5,$6) RETURNING id",
            &p![&ctx.facility_id, &no, &ctx.user.id, purpose, total, advance],
        )
        .await?
        .s("id");
    for (day, code, desc, amount) in lines {
        q.exec("INSERT INTO hr_claim_line (claim_id, day, type_code, description, amount) VALUES ($1,$2::date,$3,$4,$5)", &p![&id, day.to_string(), code, desc, amount]).await?;
    }
    append_audit(&q, &Audit::new("hr.claim_add", "success").by(&ctx).resource("hr_claim", &id).details(json!({ "total": total }))).await?;
    q.commit().await?;
    Ok(created(json!({ "id": id, "claimNo": no, "total": total })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Sanction {
    line_id: String,
    amount: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClaimDecision {
    approve: bool,
    #[serde(default)]
    note: Option<String>,
    /// Lines sanctioned for less than was claimed; the others are sanctioned in full.
    #[serde(default)]
    approved: Vec<Sanction>,
}

/// Sanction a claim (in full or line by line) or refuse it. A linked advance is set off straight away.
async fn decide_claim(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<ClaimDecision>, ApiError>) -> ApiResult<Response> {
    let b = take(body, "Invalid decision")?;
    let mut errs = vec![];
    let note = opt_text(&mut errs, "note", &b.note, 300);
    if (!b.approve || !b.approved.is_empty()) && note.is_none() {
        errs.push("note: say why the claim is refused or reduced".into());
    }
    finish_checks("Invalid decision", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let r = pending(&q, &ctx, "hr_claim", "Claim", &id).await?;
    if !b.approve {
        q.exec("UPDATE hr_claim SET status = 'rejected', decided_by = $2, decided_at = now(), decision_note = $3 WHERE id = $1", &p![&id, &ctx.user.id, note]).await?;
    } else {
        let mut total = 0;
        for l in q.rows("SELECT id, amount FROM hr_claim_line WHERE claim_id = $1", &p![&id]).await? {
            let give = b.approved.iter().find(|s| s.line_id == l.s("id")).map(|s| s.amount).unwrap_or(l.i("amount"));
            if give < 0 || give > l.i("amount") {
                return Err(ApiError::bad_request("approved: between nothing and the amount claimed"));
            }
            q.exec("UPDATE hr_claim_line SET approved = $2 WHERE id = $1", &p![l.s("id"), give]).await?;
            total += give;
        }
        if total == 0 {
            return Err(ApiError::bad_request("approved: nothing is sanctioned — refuse the claim instead"));
        }
        let mut used = 0;
        if let Some(a) = r.os("advance_id") {
            let adv = q.one("SELECT amount - settled AS open FROM hr_advance WHERE id = $1 FOR UPDATE", &p![&a]).await?;
            used = total.min(adv.i("open").max(0));
            q.exec("UPDATE hr_advance SET settled = settled + $2, status = CASE WHEN settled + $2 >= amount THEN 'settled' ELSE status END WHERE id = $1", &p![&a, used]).await?;
        }
        // Nothing left to pay when the advance covers it all.
        let status = if used >= total { "paid" } else { "approved" };
        q.exec(
            "UPDATE hr_claim SET status = $2, approved_total = $3, advance_used = $4, decided_by = $5, decided_at = now(), decision_note = $6,
                    paid_at = CASE WHEN $2 = 'paid' THEN now() END WHERE id = $1",
            &p![&id, status, total, used, &ctx.user.id, note],
        )
        .await?;
    }
    append_audit(&q, &Audit::new("hr.claim_decide", "success").by(&ctx).resource("hr_claim", &id).details(json!({ "approve": b.approve }))).await?;
    q.commit().await?;
    Ok(ok(json!({ "ok": true })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PayVia {
    via: String,
}

/// Accounts pays a sanctioned claim now (cash or bank), or puts it on the next salary.
async fn pay_claim(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<PayVia>, ApiError>) -> ApiResult<Response> {
    need_pay(&st, &ctx, "hr_claim").await?;
    let b = take(body, "Invalid payment")?;
    let mut errs = vec![];
    check_enum(&mut errs, "via", &b.via, &["salary", "cash", "bank"]);
    finish_checks("Invalid payment", errs)?;
    if !is_uuid(&id) {
        return Err(ApiError::not_found("Claim"));
    }
    let n = st
        .db
        .exec(
            "UPDATE hr_claim SET pay_via = $3, pay_month = NULL, status = CASE WHEN $3 = 'salary' THEN 'approved' ELSE 'paid' END,
                    paid_at = CASE WHEN $3 = 'salary' THEN NULL ELSE now() END
              WHERE id = $1::uuid AND facility_id = $2 AND status = 'approved'
                AND NOT EXISTS (SELECT 1 FROM hr_payslip s JOIN hr_payroll_run r ON r.id = s.run_id
                                 WHERE r.status <> 'draft' AND s.lines::text LIKE '%CLAIM:' || $1::text || '%')",
            &p![&id, &ctx.facility_id, &b.via],
        )
        .await?;
    if n == 0 {
        return Err(ApiError::conflict("not_payable", "This claim is not waiting for payment"));
    }
    crate::platform::audit::audit_standalone(&st.db, &Audit::new("hr.claim_pay", "success").by(&ctx).resource("hr_claim", &id).details(json!({ "via": b.via }))).await?;
    Ok(ok(json!({ "ok": true })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AdvanceIn {
    purpose: String,
    amount: i64,
}

async fn add_advance(State(st): St, Extension(ctx): Cx, body: Result<Body_<AdvanceIn>, ApiError>) -> ApiResult<Response> {
    let b = take(body, "Invalid advance")?;
    let mut errs = vec![];
    let purpose = req_text(&mut errs, "purpose", &b.purpose, 3, 200);
    let amount = money(&mut errs, "amount", b.amount, MAX_MONEY);
    finish_checks("Invalid advance", errs)?;
    let r = st
        .db
        .one("INSERT INTO hr_advance (facility_id, user_id, purpose, amount) VALUES ($1,$2,$3,$4) RETURNING id", &p![&ctx.facility_id, &ctx.user.id, purpose, amount])
        .await?;
    Ok(created(json!({ "id": r.s("id") })))
}

async fn simple_decision(st: &AppState, ctx: &Ctx, table: &str, what: &str, id: &str, body: Result<Body_<Decision>, ApiError>) -> ApiResult<Response> {
    let b = take(body, "Invalid decision")?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    pending(&q, ctx, table, what, id).await?;
    q.exec(
        &format!("UPDATE {table} SET status = $2, decided_by = $3, decided_at = now() WHERE id = $1"),
        &p![id, if b.approve { "approved" } else { "rejected" }, &ctx.user.id],
    )
    .await?;
    append_audit(&q, &Audit::new("hr.request_decide", "success").by(ctx).resource(table, id).details(json!({ "approve": b.approve }))).await?;
    q.commit().await?;
    Ok(ok(json!({ "ok": true })))
}

async fn decide_advance(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<Decision>, ApiError>) -> ApiResult<Response> {
    simple_decision(&st, &ctx, "hr_advance", "Advance", &id, body).await
}

async fn decide_travel(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<Decision>, ApiError>) -> ApiResult<Response> {
    simple_decision(&st, &ctx, "hr_travel_request", "Travel request", &id, body).await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AdvancePay {
    /// Take back whatever is not accounted for by a claim from the next salary.
    #[serde(default)]
    from_pay: bool,
}

async fn pay_advance(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<AdvancePay>, ApiError>) -> ApiResult<Response> {
    need_pay(&st, &ctx, "hr_advance").await?;
    let b = take(body, "Invalid payment")?;
    let n = match is_uuid(&id) {
        true => {
            st.db
                .exec(
                    "UPDATE hr_advance SET from_pay = $3, status = 'paid', paid_at = COALESCE(paid_at, now()) WHERE id = $1 AND facility_id = $2 AND status IN ('approved','paid')",
                    &p![&id, &ctx.facility_id, b.from_pay],
                )
                .await?
        }
        false => 0,
    };
    if n == 0 {
        return Err(ApiError::conflict("not_payable", "This advance is not approved"));
    }
    crate::platform::audit::audit_standalone(&st.db, &Audit::new("hr.advance_pay", "success").by(&ctx).resource("hr_advance", &id)).await?;
    Ok(ok(json!({ "ok": true })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Amount {
    amount: i64,
}

/// Unused advance money handed back.
async fn advance_returned(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<Amount>, ApiError>) -> ApiResult<Response> {
    need_pay(&st, &ctx, "hr_advance").await?;
    let b = take(body, "Invalid amount")?;
    let n = match is_uuid(&id) && b.amount > 0 {
        true => {
            st.db
                .exec(
                    "UPDATE hr_advance SET settled = settled + $3, status = CASE WHEN settled + $3 >= amount THEN 'settled' ELSE status END
                      WHERE id = $1 AND facility_id = $2 AND status = 'paid' AND settled + $3 <= amount",
                    &p![&id, &ctx.facility_id, b.amount],
                )
                .await?
        }
        false => 0,
    };
    if n == 0 {
        return Err(ApiError::conflict("not_open", "Not an open advance, or more than is outstanding"));
    }
    crate::platform::audit::audit_standalone(&st.db, &Audit::new("hr.advance_return", "success").by(&ctx).resource("hr_advance", &id).details(json!({ "amount": b.amount }))).await?;
    Ok(ok(json!({ "ok": true })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TravelIn {
    purpose: String,
    place: String,
    from_day: String,
    to_day: String,
    #[serde(default)]
    estimate: i64,
}

/// Ask to travel for work. Once approved, those days show as "on duty" on the attendance sheet.
async fn add_travel(State(st): St, Extension(ctx): Cx, body: Result<Body_<TravelIn>, ApiError>) -> ApiResult<Response> {
    let b = take(body, "Invalid travel request")?;
    let mut errs = vec![];
    let purpose = req_text(&mut errs, "purpose", &b.purpose, 3, 200);
    let place = req_text(&mut errs, "place", &b.place, 2, 120);
    let from = date_req(&mut errs, "fromDay", &b.from_day);
    let to = date_req(&mut errs, "toDay", &b.to_day);
    if to < from || (to - from).num_days() > 90 {
        errs.push("toDay: after the first day, at most 90 days".into());
    }
    if b.estimate < 0 || b.estimate > MAX_MONEY {
        errs.push("estimate: not a sensible amount".into());
    }
    finish_checks("Invalid travel request", errs)?;
    let r = st
        .db
        .one(
            "INSERT INTO hr_travel_request (facility_id, user_id, purpose, place, from_day, to_day, estimate) VALUES ($1,$2,$3,$4,$5::date,$6::date,$7) RETURNING id",
            &p![&ctx.facility_id, &ctx.user.id, purpose, place, from.to_string(), to.to_string(), b.estimate],
        )
        .await?;
    Ok(created(json!({ "id": r.s("id") })))
}

// ---------------- salary set-up ----------------

async fn setup(State(st): St, Extension(ctx): Cx) -> ApiResult<Response> {
    need_pay(&st, &ctx, "hr_pay_component").await?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let fy = mohan_core::hr::financial_year(today());
    let components = q
        .rows(r#"SELECT code, name, kind, calc, value::float AS value, cap, gross_limit AS "grossLimit", taxable, active, note FROM hr_pay_component ORDER BY sort, code"#, &[])
        .await?;
    let structures = q
        .rows(
            r#"SELECT s.id, s.name, s.active,
                      COALESCE((SELECT json_agg(json_build_object('code', l.component_code, 'value', l.value::float) ORDER BY c.sort, c.code)
                                  FROM hr_pay_structure_line l JOIN hr_pay_component c ON c.code = l.component_code WHERE l.structure_id = s.id), '[]'::json) AS lines
                 FROM hr_pay_structure s ORDER BY s.name"#,
            &[],
        )
        .await?;
    let slabs = q.rows(r#"SELECT from_amount AS "from", to_amount AS "to", rate::float AS rate FROM hr_tax_slab WHERE fy = $1 ORDER BY from_amount"#, &p![&fy]).await?;
    let staff = q
        .rows(
            r#"SELECT e.user_id AS "userId", u.display_name AS name, e.employee_no AS "employeeNo", e.status, a.basic, a.from_day AS "fromDay",
                      s.name AS structure, a.structure_id AS "structureId", d.amount AS declared, (d.verified_at IS NOT NULL) AS verified
                 FROM hr_employee e JOIN app_user u ON u.id = e.user_id
                 LEFT JOIN LATERAL (SELECT * FROM hr_pay_assignment x WHERE x.user_id = e.user_id ORDER BY x.from_day DESC LIMIT 1) a ON true
                 LEFT JOIN hr_pay_structure s ON s.id = a.structure_id
                 LEFT JOIN hr_tax_declaration d ON d.user_id = e.user_id AND d.fy = $2
                WHERE e.facility_id = $1 AND e.status <> 'left' ORDER BY u.display_name"#,
            &p![&ctx.facility_id, &fy],
        )
        .await?;
    let extras = q
        .rows(
            r#"SELECT x.id, x.user_id AS "userId", u.display_name AS name, x.month, x.label, x.kind, x.amount FROM hr_pay_extra x JOIN app_user u ON u.id = x.user_id
                WHERE x.facility_id = $1 AND x.month >= $2 ORDER BY x.month, u.display_name"#,
            &p![&ctx.facility_id, mohan_core::hr::month_of(today() - chrono::Duration::days(31))],
        )
        .await?;
    let settings = pay_settings(&q, &ctx).await?;
    q.commit().await?;
    Ok(ok(json!({ "components": components, "structures": structures, "fy": fy, "slabs": slabs, "staff": staff, "extras": extras, "settings": settings })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ComponentIn {
    code: String,
    name: String,
    kind: String,
    calc: String,
    value: f64,
    #[serde(default)]
    cap: Option<i64>,
    #[serde(default)]
    gross_limit: Option<i64>,
    #[serde(default = "yes")]
    taxable: bool,
    #[serde(default = "yes")]
    active: bool,
}

fn yes() -> bool {
    true
}

async fn save_component(State(st): St, Extension(ctx): Cx, body: Result<Body_<ComponentIn>, ApiError>) -> ApiResult<Response> {
    need_pay(&st, &ctx, "hr_pay_component").await?;
    let b = take(body, "Invalid pay component")?;
    let mut errs = vec![];
    let code = b.code.trim().to_uppercase();
    if !(2..=10).contains(&code.len()) || !code.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') || ["BASIC", "EXTRA", "OT", "TDS"].contains(&code.as_str()) {
        errs.push("code: 2–10 letters, digits or _ (BASIC, EXTRA, OT and TDS are taken)".into());
    }
    let name = req_text(&mut errs, "name", &b.name, 2, 60);
    check_enum(&mut errs, "kind", &b.kind, &["earning", "deduction", "employer"]);
    check_enum(&mut errs, "calc", &b.calc, &["fixed", "pct_basic", "pct_gross"]);
    check_num(&mut errs, "value", Some(b.value), 0.0, if b.calc == "fixed" { MAX_MONEY as f64 } else { 100.0 });
    if b.kind == "earning" && b.calc == "pct_gross" {
        errs.push("calc: an earning cannot be a share of gross pay".into());
    }
    for (k, v) in [("cap", b.cap), ("grossLimit", b.gross_limit)] {
        if v.is_some_and(|x| x < 1 || x > MAX_MONEY) {
            errs.push(format!("{k}: not a sensible amount"));
        }
    }
    finish_checks("Invalid pay component", errs)?;
    st.db
        .exec(
            "INSERT INTO hr_pay_component (code, name, kind, calc, value, cap, gross_limit, taxable, active, sort) VALUES ($1,$2,$3,$4,$5::numeric,$6,$7,$8,$9,50)
             ON CONFLICT (code) DO UPDATE SET name = $2, kind = $3, calc = $4, value = $5::numeric, cap = $6, gross_limit = $7, taxable = $8, active = $9, note = NULL",
            &p![&code, name, &b.kind, &b.calc, b.value, b.cap, b.gross_limit, b.taxable, b.active],
        )
        .await?;
    crate::platform::audit::audit_standalone(&st.db, &Audit::new("hr.pay_component", "success").by(&ctx).resource("hr_pay_component", &code)).await?;
    Ok(ok(json!({ "code": code })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StructureLine {
    code: String,
    #[serde(default)]
    value: Option<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StructureIn {
    #[serde(default)]
    id: Option<String>,
    name: String,
    lines: Vec<StructureLine>,
    #[serde(default = "yes")]
    active: bool,
}

async fn save_structure(State(st): St, Extension(ctx): Cx, body: Result<Body_<StructureIn>, ApiError>) -> ApiResult<Response> {
    need_pay(&st, &ctx, "hr_pay_structure").await?;
    let b = take(body, "Invalid salary structure")?;
    let mut errs = vec![];
    let name = req_text(&mut errs, "name", &b.name, 2, 60);
    if b.lines.iter().any(|l| l.value.is_some_and(|v| !(0.0..=MAX_MONEY as f64).contains(&v))) {
        errs.push("lines: a value is out of range".into());
    }
    finish_checks("Invalid salary structure", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let dup = |e: ApiError| if e.is_unique_violation() { ApiError::conflict("duplicate_name", "A structure with this name exists") } else { e };
    let id = match b.id.clone().filter(|i| is_uuid(i)) {
        Some(id) => {
            if q.exec("UPDATE hr_pay_structure SET name = $2, active = $3 WHERE id = $1", &p![&id, &name, b.active]).await.map_err(dup)? == 0 {
                return Err(ApiError::not_found("Salary structure"));
            }
            id
        }
        None => q.one("INSERT INTO hr_pay_structure (name, active) VALUES ($1,$2) RETURNING id", &p![&name, b.active]).await.map_err(dup)?.s("id"),
    };
    q.exec("DELETE FROM hr_pay_structure_line WHERE structure_id = $1", &p![&id]).await?;
    for l in &b.lines {
        if q.opt("SELECT 1 AS x FROM hr_pay_component WHERE code = $1", &p![&l.code]).await?.is_none() {
            return Err(ApiError::bad_request(format!("Unknown pay component {}", l.code)));
        }
        q.exec(
            "INSERT INTO hr_pay_structure_line (structure_id, component_code, value) VALUES ($1,$2,$3::numeric) ON CONFLICT DO NOTHING",
            &p![&id, &l.code, l.value],
        )
        .await?;
    }
    append_audit(&q, &Audit::new("hr.pay_structure", "success").by(&ctx).resource("hr_pay_structure", &id)).await?;
    q.commit().await?;
    Ok(ok(json!({ "id": id })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AssignIn {
    user_id: String,
    structure_id: String,
    basic: i64,
    from_day: String,
}

/// Set (or revise) someone's salary from a date. The staff history notes that pay changed, not the amount.
async fn assign(State(st): St, Extension(ctx): Cx, body: Result<Body_<AssignIn>, ApiError>) -> ApiResult<Response> {
    need_pay(&st, &ctx, "hr_pay_assignment").await?;
    let b = take(body, "Invalid salary")?;
    let mut errs = vec![];
    let from = date_req(&mut errs, "fromDay", &b.from_day);
    money(&mut errs, "basic", b.basic, MAX_MONEY);
    finish_checks("Invalid salary", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    set_salary(&q, &ctx, &b.user_id, &b.structure_id, b.basic, from).await?;
    append_audit(&q, &Audit::new("hr.pay_assign", "success").by(&ctx).resource("hr_employee", &b.user_id)).await?;
    q.commit().await?;
    Ok(ok(json!({ "ok": true })))
}

pub async fn set_salary(q: &Tx<'_>, ctx: &Ctx, user_id: &str, structure_id: &str, basic: i64, from: NaiveDate) -> ApiResult<()> {
    let known = is_uuid(user_id) && q.opt("SELECT 1 AS x FROM hr_employee WHERE user_id = $1 AND facility_id = $2", &p![user_id, &ctx.facility_id]).await?.is_some();
    if !known {
        return Err(ApiError::not_found("Staff record"));
    }
    if !is_uuid(structure_id) || q.opt("SELECT 1 AS x FROM hr_pay_structure WHERE id = $1 AND active", &p![structure_id]).await?.is_none() {
        return Err(ApiError::bad_request("structureId: choose a salary structure"));
    }
    let first = q.opt("SELECT 1 AS x FROM hr_pay_assignment WHERE user_id = $1", &p![user_id]).await?.is_none();
    q.exec(
        "INSERT INTO hr_pay_assignment (user_id, structure_id, basic, from_day, created_by) VALUES ($1,$2,$3,$4::date,$5)
         ON CONFLICT (user_id, from_day) DO UPDATE SET structure_id = $2, basic = $3, created_by = $5, created_at = now()",
        &p![user_id, structure_id, basic, from.to_string(), &ctx.user.id],
    )
    .await?;
    event(q, ctx, user_id, "pay_change", from, if first { "Salary set" } else { "Salary revised" }).await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ExtraIn {
    user_id: String,
    month: String,
    label: String,
    kind: String,
    amount: i64,
}

/// A one-off line on someone's pay for a month: bonus, incentive, arrears, a deduction.
async fn add_extra(State(st): St, Extension(ctx): Cx, body: Result<Body_<ExtraIn>, ApiError>) -> ApiResult<Response> {
    need_pay(&st, &ctx, "hr_pay_extra").await?;
    let b = take(body, "Invalid pay line")?;
    let mut errs = vec![];
    month_req(&mut errs, "month", &b.month);
    let label = req_text(&mut errs, "label", &b.label, 2, 80);
    check_enum(&mut errs, "kind", &b.kind, &["earning", "deduction"]);
    money(&mut errs, "amount", b.amount, MAX_MONEY);
    finish_checks("Invalid pay line", errs)?;
    let known = is_uuid(&b.user_id) && st.db.opt("SELECT 1 AS x FROM hr_employee WHERE user_id = $1 AND facility_id = $2", &p![&b.user_id, &ctx.facility_id]).await?.is_some();
    if !known {
        return Err(ApiError::not_found("Staff record"));
    }
    let r = st
        .db
        .one(
            "INSERT INTO hr_pay_extra (facility_id, user_id, month, label, kind, amount, created_by) VALUES ($1,$2,$3,$4,$5,$6,$7) RETURNING id",
            &p![&ctx.facility_id, &b.user_id, b.month.trim(), label, &b.kind, b.amount, &ctx.user.id],
        )
        .await?;
    crate::platform::audit::audit_standalone(&st.db, &Audit::new("hr.pay_extra", "success").by(&ctx).resource("hr_employee", &b.user_id).details(json!({ "amount": b.amount, "kind": b.kind }))).await?;
    Ok(created(json!({ "id": r.s("id") })))
}

async fn remove_extra(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    need_pay(&st, &ctx, "hr_pay_extra").await?;
    if is_uuid(&id) {
        st.db.exec("DELETE FROM hr_pay_extra WHERE id = $1 AND facility_id = $2", &p![&id, &ctx.facility_id]).await?;
    }
    Ok(ok(json!({ "ok": true })))
}

async fn save_settings(State(st): St, Extension(ctx): Cx, body: Result<Body_<PaySettings>, ApiError>) -> ApiResult<Response> {
    need_pay(&st, &ctx, "hr_setting").await?;
    let b = take(body, "Invalid settings")?;
    let mut errs = vec![];
    check_num(&mut errs, "cessPct", Some(b.cess_pct), 0.0, 25.0);
    check_num(&mut errs, "overtimeTimes", Some(b.overtime_times), 0.0, 4.0);
    check_num(&mut errs, "gratuityDaysPerYear", Some(b.gratuity_days_per_year), 0.0, 31.0);
    check_num(&mut errs, "gratuityMinYears", Some(b.gratuity_min_years as f64), 0.0, 40.0);
    check_num(&mut errs, "standardDeduction", Some(b.standard_deduction as f64), 0.0, MAX_MONEY as f64);
    finish_checks("Invalid settings", errs)?;
    st.db
        .exec(
            "INSERT INTO hr_setting (facility_id, key, value) VALUES ($1,'payroll',$2::jsonb) ON CONFLICT (facility_id, key) DO UPDATE SET value = $2::jsonb",
            &p![&ctx.facility_id, crate::db::P::json(&b)],
        )
        .await?;
    crate::platform::audit::audit_standalone(&st.db, &Audit::new("hr.pay_settings", "success").by(&ctx).resource_type("hr_setting")).await?;
    Ok(ok(json!({ "ok": true })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SlabsIn {
    fy: String,
    slabs: Vec<TaxSlab>,
}

/// Replace a financial year's income-tax bands. They must start at zero and follow on from each other.
async fn save_slabs(State(st): St, Extension(ctx): Cx, body: Result<Body_<SlabsIn>, ApiError>) -> ApiResult<Response> {
    need_pay(&st, &ctx, "hr_tax_slab").await?;
    let b = take(body, "Invalid tax bands")?;
    let mut errs = vec![];
    if !regex::Regex::new(r"^\d{4}-\d{2}$").unwrap().is_match(&b.fy) {
        errs.push("fy: write it like 2026-27".into());
    }
    if b.slabs.len() > 12 {
        errs.push("slabs: at most 12 bands".into());
    }
    let mut next = 0;
    for (i, s) in b.slabs.iter().enumerate() {
        let last = i + 1 == b.slabs.len();
        if s.from != next || !(0.0..=100.0).contains(&s.rate) || s.to.is_some_and(|t| t <= s.from) || (s.to.is_none() != last) {
            errs.push(format!("slabs.{i}: bands start at 0, follow on from each other, and only the last has no upper end"));
            break;
        }
        next = s.to.unwrap_or(0);
    }
    finish_checks("Invalid tax bands", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    q.exec("DELETE FROM hr_tax_slab WHERE fy = $1", &p![&b.fy]).await?;
    for s in &b.slabs {
        q.exec("INSERT INTO hr_tax_slab (fy, from_amount, to_amount, rate) VALUES ($1,$2,$3,$4::numeric)", &p![&b.fy, s.from, s.to, s.rate]).await?;
    }
    append_audit(&q, &Audit::new("hr.tax_slabs", "success").by(&ctx).resource("hr_tax_slab", &b.fy)).await?;
    q.commit().await?;
    Ok(ok(json!({ "ok": true })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DeclareIn {
    fy: String,
    amount: i64,
    #[serde(default)]
    note: Option<String>,
}

/// What I declare as exempt from income tax this year. It counts once accounts has checked the proofs.
async fn declare(State(st): St, Extension(ctx): Cx, body: Result<Body_<DeclareIn>, ApiError>) -> ApiResult<Response> {
    let b = take(body, "Invalid declaration")?;
    let mut errs = vec![];
    if !regex::Regex::new(r"^\d{4}-\d{2}$").unwrap().is_match(&b.fy) {
        errs.push("fy: write it like 2026-27".into());
    }
    if b.amount < 0 || b.amount > MAX_MONEY {
        errs.push("amount: not a sensible amount".into());
    }
    let note = opt_text(&mut errs, "note", &b.note, 300);
    finish_checks("Invalid declaration", errs)?;
    st.db
        .exec(
            "INSERT INTO hr_tax_declaration (user_id, fy, amount, note) VALUES ($1,$2,$3,$4)
             ON CONFLICT (user_id, fy) DO UPDATE SET amount = $3, note = $4, verified_by = NULL, verified_at = NULL, updated_at = now()",
            &p![&ctx.user.id, &b.fy, b.amount, note],
        )
        .await?;
    Ok(ok(json!({ "ok": true })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct VerifyIn {
    user_id: String,
    fy: String,
}

async fn verify_declaration(State(st): St, Extension(ctx): Cx, body: Result<Body_<VerifyIn>, ApiError>) -> ApiResult<Response> {
    need_pay(&st, &ctx, "hr_tax_declaration").await?;
    let b = take(body, "Invalid request")?;
    if b.user_id == ctx.user.id && !is_master(&ctx) {
        return Err(ApiError::forbidden("Someone else must check your own declaration"));
    }
    let n = match is_uuid(&b.user_id) {
        true => st.db.exec("UPDATE hr_tax_declaration SET verified_by = $3, verified_at = now() WHERE user_id = $1 AND fy = $2", &p![&b.user_id, &b.fy, &ctx.user.id]).await?,
        false => 0,
    };
    if n == 0 {
        return Err(ApiError::not_found("Declaration"));
    }
    Ok(ok(json!({ "ok": true })))
}

// ---------------- the payroll run ----------------

async fn runs(State(st): St, Extension(ctx): Cx) -> ApiResult<Response> {
    need_pay(&st, &ctx, "hr_payroll_run").await?;
    let rows = st
        .db
        .rows(
            r#"SELECT r.id, r.month, r.status, r.created_at AS "createdAt", r.approved_at AS "approvedAt", r.paid_at AS "paidAt", u.display_name AS "createdBy",
                      count(s.id)::int AS people, COALESCE(sum(s.gross), 0)::bigint AS gross, COALESCE(sum(s.deductions), 0)::bigint AS deductions,
                      COALESCE(sum(s.net), 0)::bigint AS net, COALESCE(sum(s.employer), 0)::bigint AS employer, jsonb_array_length(r.notes) AS "notPaid"
                 FROM hr_payroll_run r JOIN app_user u ON u.id = r.created_by LEFT JOIN hr_payslip s ON s.run_id = r.id
                WHERE r.facility_id = $1 GROUP BY r.id, u.display_name ORDER BY r.month DESC LIMIT 36"#,
            &p![&ctx.facility_id],
        )
        .await?;
    Ok(ok(json!({ "runs": rows, "thisMonth": mohan_core::hr::month_of(today()) })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MonthIn {
    month: String,
}

/// Work out (or work out again) the month's pay for everyone in service. A run stays a draft until approved.
async fn start_run(State(st): St, Extension(ctx): Cx, body: Result<Body_<MonthIn>, ApiError>) -> ApiResult<Response> {
    need_pay(&st, &ctx, "hr_payroll_run").await?;
    let b = take(body, "Invalid month")?;
    let mut errs = vec![];
    let (first, days) = month_req(&mut errs, "month", &b.month);
    if first > today() {
        errs.push("month: this month or an earlier one".into());
    }
    finish_checks("Invalid month", errs)?;
    let month = b.month.trim().to_string();
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let id = match q.opt("SELECT id, status FROM hr_payroll_run WHERE facility_id = $1 AND month = $2 FOR UPDATE", &p![&ctx.facility_id, &month]).await? {
        Some(r) if r.s("status") != "draft" => return Err(ApiError::conflict("run_closed", format!("Payroll for {month} is already {}", r.s("status")))),
        Some(r) => r.s("id"),
        None => q.one("INSERT INTO hr_payroll_run (facility_id, month, created_by) VALUES ($1,$2,$3) RETURNING id", &p![&ctx.facility_id, &month, &ctx.user.id]).await?.s("id"),
    };
    let (people, notes) = compute_run(&q, &ctx, &id, &month, first, days).await?;
    q.exec("UPDATE hr_payroll_run SET notes = $2::jsonb WHERE id = $1", &p![&id, crate::db::P::json(&notes)]).await?;
    append_audit(&q, &Audit::new("hr.payroll_compute", "success").by(&ctx).resource("hr_payroll_run", &id).details(json!({ "month": month, "people": people }))).await?;
    q.commit().await?;
    Ok(ok(json!({ "id": id, "people": people, "notPaid": notes })))
}

/// The pay components of a salary structure, with the structure's own values where it sets them.
async fn structure_components(q: &Tx<'_>, structure_id: &str) -> ApiResult<Vec<PayComponent>> {
    Ok(q.rows(
        r#"SELECT c.code, c.name, c.kind, c.calc, COALESCE(l.value, c.value)::float AS value, c.cap, c.gross_limit AS "grossLimit", c.taxable
             FROM hr_pay_structure_line l JOIN hr_pay_component c ON c.code = l.component_code
            WHERE l.structure_id = $1 AND c.active ORDER BY c.sort, c.code"#,
        &p![structure_id],
    )
    .await?
    .into_iter()
    .filter_map(|r| serde_json::from_value(r).ok())
    .collect())
}

fn line(code: impl Into<String>, name: impl Into<String>, kind: PayKind, amount: i64) -> PayLine {
    PayLine { code: code.into(), name: name.into(), kind, amount }
}

async fn compute_run(q: &Tx<'_>, ctx: &Ctx, run_id: &str, month: &str, first: NaiveDate, days: u32) -> ApiResult<(usize, Vec<Value>)> {
    let settings = pay_settings(q, ctx).await?;
    let sh = sheet(q, ctx, first, days, None).await?;
    let last = first + chrono::Duration::days(days as i64 - 1);
    let fy = mohan_core::hr::financial_year(first);
    let slabs: Vec<TaxSlab> = q
        .rows(r#"SELECT from_amount AS "from", to_amount AS "to", rate::float AS rate FROM hr_tax_slab WHERE fy = $1 ORDER BY from_amount"#, &p![&fy])
        .await?
        .into_iter()
        .filter_map(|r| serde_json::from_value(r).ok())
        .collect();
    let mut notes = vec![];
    if settings.deduct_tax && slabs.is_empty() {
        notes.push(json!({ "name": "Income tax", "reason": format!("Not deducted: no tax bands are set for {fy}") }));
    }
    q.exec("DELETE FROM hr_payslip WHERE run_id = $1", &p![run_id]).await?;
    // Claims put on an earlier draft of this month are free to be picked up again.
    q.exec("UPDATE hr_claim SET pay_month = NULL WHERE facility_id = $1 AND pay_month = $2 AND status = 'approved'", &p![&ctx.facility_id, month]).await?;
    let staff = q
        .rows(
            "SELECT e.user_id, u.display_name, e.joined_on, e.last_day FROM hr_employee e JOIN app_user u ON u.id = e.user_id
              WHERE e.facility_id = $1 AND e.joined_on <= $3::date AND (e.last_day IS NULL OR e.last_day >= $2::date) ORDER BY u.display_name",
            &p![&ctx.facility_id, first.to_string(), last.to_string()],
        )
        .await?;
    let mut people = 0;
    for e in staff {
        let (uid, name) = (e.s("user_id"), e.s("display_name"));
        let Some(a) = q
            .opt("SELECT structure_id, basic FROM hr_pay_assignment WHERE user_id = $1 AND from_day <= $2::date ORDER BY from_day DESC LIMIT 1", &p![&uid, last.to_string()])
            .await?
        else {
            notes.push(json!({ "name": name, "reason": "No salary is set" }));
            continue;
        };
        let basic = a.i("basic");
        let comps = structure_components(q, &a.s("structure_id")).await?;
        let none = vec![];
        let t = totals(sh.rows.get(&uid).unwrap_or(&none), settings.unmarked_absent);
        let paid_days = (t.employed - t.unpaid).max(0.0);
        let mut slip_notes = vec![];
        if t.unpaid > 0.0 {
            slip_notes.push(format!("{} day(s) without pay", t.unpaid));
        }
        if t.employed < days as f64 {
            slip_notes.push(format!("In service {} of {days} days", t.employed));
        }
        let mut extras = vec![];
        for x in q.rows("SELECT label, kind, amount FROM hr_pay_extra WHERE user_id = $1 AND month = $2 AND facility_id = $3 ORDER BY created_at", &p![&uid, month, &ctx.facility_id]).await? {
            extras.push(line("EXTRA", x.s("label"), if x.s("kind") == "deduction" { PayKind::Deduction } else { PayKind::Earning }, x.i("amount")));
        }
        for cl in q
            .rows(
                "SELECT id, claim_no, approved_total - advance_used AS due FROM hr_claim
                  WHERE user_id = $1 AND facility_id = $2 AND status = 'approved' AND pay_via = 'salary' AND pay_month IS NULL ORDER BY created_at",
                &p![&uid, &ctx.facility_id],
            )
            .await?
        {
            extras.push(line(format!("CLAIM:{}", cl.s("id")), format!("Expense claim {}", cl.s("claim_no")), PayKind::Earning, cl.i("due")));
            q.exec("UPDATE hr_claim SET pay_month = $2 WHERE id = $1", &p![cl.s("id"), month]).await?;
        }
        let over = sh.overtime_min.get(&uid).copied().unwrap_or(0);
        if settings.overtime_times > 0.0 && over >= 60 {
            let hours = over as f64 / 60.0;
            let amount = (basic as f64 / (26.0 * 8.0) * hours * settings.overtime_times).round() as i64;
            extras.push(line("OT", format!("Overtime ({hours:.1} h)"), PayKind::Earning, amount));
        }
        let mut pay = compute_pay(basic, &comps, paid_days, days as f64, &extras);
        if settings.deduct_tax && !slabs.is_empty() && pay.gross > 0 {
            let declared = q
                .opt("SELECT amount FROM hr_tax_declaration WHERE user_id = $1 AND fy = $2 AND verified_at IS NOT NULL", &p![&uid, &fy])
                .await?
                .map(|d| d.i("amount"))
                .unwrap_or(0);
            let tax = mohan_core::hr::monthly_tax(pay.taxable_month, settings.standard_deduction, declared, &slabs, settings.cess_pct).min(pay.net.max(0));
            if tax > 0 {
                extras.push(line("TDS", "Income tax", PayKind::Deduction, tax));
                pay = compute_pay(basic, &comps, paid_days, days as f64, &extras);
            }
        }
        // An advance is taken back only as far as the month's pay allows; the rest waits for the next month.
        let mut room = pay.net.max(0);
        let mut recovered = false;
        for ad in q
            .rows("SELECT id, amount - settled AS open FROM hr_advance WHERE user_id = $1 AND facility_id = $2 AND status = 'paid' AND from_pay AND settled < amount ORDER BY created_at", &p![&uid, &ctx.facility_id])
            .await?
        {
            let take_back = ad.i("open").min(room);
            if take_back > 0 {
                extras.push(line(format!("ADV:{}", ad.s("id")), "Advance recovery", PayKind::Deduction, take_back));
                room -= take_back;
                recovered = true;
            }
        }
        if recovered {
            pay = compute_pay(basic, &comps, paid_days, days as f64, &extras);
        }
        q.exec(
            "INSERT INTO hr_payslip (run_id, user_id, month, month_days, paid_days, unpaid_days, basic, gross, deductions, employer, net, lines, notes)
             VALUES ($1,$2,$3,$4::numeric,$5::numeric,$6::numeric,$7,$8,$9,$10,$11,$12::jsonb,$13::jsonb)",
            &p![run_id, &uid, month, days as i64, paid_days, t.unpaid, pay.basic, pay.gross, pay.deductions, pay.employer, pay.net,
                crate::db::P::json(&pay.lines), crate::db::P::json(&slip_notes)],
        )
        .await?;
        people += 1;
    }
    Ok((people, notes))
}

const SLIP: &str = r#"s.id, s.user_id AS "userId", u.display_name AS name, e.employee_no AS "employeeNo", e.designation, s.month,
    s.month_days::float AS "monthDays", s.paid_days::float AS "paidDays", s.unpaid_days::float AS "unpaidDays", s.basic, s.gross, s.deductions,
    s.employer, s.net, s.lines, s.notes, e.pay_mode AS "payMode", e.bank_name AS "bankName", e.bank_account AS "bankAccount"
    FROM hr_payslip s JOIN app_user u ON u.id = s.user_id LEFT JOIN hr_employee e ON e.user_id = s.user_id"#;

async fn run(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    need_pay(&st, &ctx, "hr_payroll_run").await?;
    let r = match is_uuid(&id) {
        true => {
            st.db
                .opt(
                    r#"SELECT id, month, status, notes, created_at AS "createdAt", approved_at AS "approvedAt", paid_at AS "paidAt" FROM hr_payroll_run WHERE id = $1 AND facility_id = $2"#,
                    &p![&id, &ctx.facility_id],
                )
                .await?
        }
        false => None,
    }
    .ok_or_else(|| ApiError::not_found("Payroll run"))?;
    let slips = st.db.rows(&format!("SELECT {SLIP} WHERE s.run_id = $1 ORDER BY u.display_name"), &p![&id]).await?;
    Ok(ok(json!({ "run": r, "payslips": slips })))
}

/// approve · reopen · pay. Paying settles the claims and advance recoveries that were on the payslips.
async fn step_run(State(st): St, Extension(ctx): Cx, Path((id, step)): Path<(String, String)>) -> ApiResult<Response> {
    need_pay(&st, &ctx, "hr_payroll_run").await?;
    let (from, to) = match step.as_str() {
        "approve" => ("draft", "approved"),
        "reopen" => ("approved", "draft"),
        "pay" => ("approved", "paid"),
        _ => return Err(ApiError::not_found("Step")),
    };
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let r = match is_uuid(&id) {
        true => q.opt("SELECT status FROM hr_payroll_run WHERE id = $1 AND facility_id = $2 FOR UPDATE", &p![&id, &ctx.facility_id]).await?,
        false => None,
    }
    .ok_or_else(|| ApiError::not_found("Payroll run"))?;
    if r.s("status") != from {
        return Err(ApiError::conflict("wrong_state", format!("This payroll is {}; it has to be {from} first", r.s("status"))));
    }
    if to == "approved" && q.opt("SELECT 1 AS x FROM hr_payslip WHERE run_id = $1 LIMIT 1", &p![&id]).await?.is_none() {
        return Err(ApiError::conflict("empty_run", "Nobody is on this payroll yet"));
    }
    q.exec(
        "UPDATE hr_payroll_run SET status = $2, approved_by = CASE WHEN $2 = 'draft' THEN NULL ELSE COALESCE(approved_by, $3::uuid) END,
                approved_at = CASE WHEN $2 = 'draft' THEN NULL ELSE COALESCE(approved_at, now()) END, paid_at = CASE WHEN $2 = 'paid' THEN now() END WHERE id = $1",
        &p![&id, to, &ctx.user.id],
    )
    .await?;
    if to == "paid" {
        for s in q.rows("SELECT lines FROM hr_payslip WHERE run_id = $1", &p![&id]).await? {
            settle_lines(&q, &s["lines"]).await?;
        }
    }
    append_audit(&q, &Audit::new("hr.payroll_step", "success").by(&ctx).resource("hr_payroll_run", &id).details(json!({ "to": to }))).await?;
    q.commit().await?;
    Ok(ok(json!({ "status": to })))
}

/// Mark the claims as paid and the advances as recovered that these pay lines carried.
async fn settle_lines(q: &Tx<'_>, lines: &Value) -> ApiResult<()> {
    for l in lines.as_array().into_iter().flatten() {
        let (code, amount) = (l.s("code"), l.i("amount"));
        if let Some(claim) = code.strip_prefix("CLAIM:") {
            q.exec("UPDATE hr_claim SET status = 'paid', paid_at = now() WHERE id = $1 AND status = 'approved'", &p![claim]).await?;
        } else if let Some(adv) = code.strip_prefix("ADV:") {
            q.exec(
                "UPDATE hr_advance SET settled = LEAST(amount, settled + $2), status = CASE WHEN settled + $2 >= amount THEN 'settled' ELSE status END WHERE id = $1",
                &p![adv, amount],
            )
            .await?;
        }
    }
    Ok(())
}

/// One payslip: the person's own once the payroll is approved, any for accounts.
async fn payslip(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    let s = match is_uuid(&id) {
        true => {
            st.db
                .opt(
                    &format!(r#"SELECT {SLIP} JOIN hr_payroll_run r ON r.id = s.run_id WHERE s.id = $1 AND r.facility_id = $2 AND (($3::boolean) OR (s.user_id = $4 AND r.status IN ('approved','paid')))"#),
                    &p![&id, &ctx.facility_id, ctx.has(PAY), &ctx.user.id],
                )
                .await?
        }
        false => None,
    }
    .ok_or_else(|| ApiError::not_found("Payslip"))?;
    Ok(ok(json!({ "payslip": s, "hospital": ctx.facility_code })))
}

// ---------------- final settlement ----------------

const SETTLEMENT: &str = r#"s.id, s.user_id AS "userId", u.display_name AS name, e.employee_no AS "employeeNo", s.last_day AS "lastDay", s.lines, s.net,
    s.status, s.created_at AS "createdAt", s.paid_at AS "paidAt" FROM hr_settlement s JOIN app_user u ON u.id = s.user_id JOIN hr_employee e ON e.user_id = s.user_id"#;

async fn settlements(State(st): St, Extension(ctx): Cx) -> ApiResult<Response> {
    need_pay(&st, &ctx, "hr_settlement").await?;
    let rows = st.db.rows(&format!("SELECT {SETTLEMENT} WHERE s.facility_id = $1 ORDER BY (s.status = 'paid'), s.last_day DESC LIMIT 100"), &p![&ctx.facility_id]).await?;
    let leaving = st
        .db
        .rows(
            r#"SELECT e.user_id AS "userId", u.display_name AS name, e.last_day AS "lastDay", e.status FROM hr_employee e JOIN app_user u ON u.id = e.user_id
                WHERE e.facility_id = $1 AND e.last_day IS NOT NULL AND NOT EXISTS (SELECT 1 FROM hr_settlement s WHERE s.user_id = e.user_id) ORDER BY e.last_day"#,
            &p![&ctx.facility_id],
        )
        .await?;
    Ok(ok(json!({ "settlements": rows, "leaving": leaving })))
}

/// Work out what is owed to (or by) someone who is leaving: pay for the last month if payroll has not covered
/// it, unused leave that can be paid out, gratuity, open claims, advances not accounted for.
async fn settle(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, PAY, res_id("hr_employee", &id)).await?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let e = match is_uuid(&id) {
        true => q.opt("SELECT joined_on, last_day FROM hr_employee WHERE user_id = $1 AND facility_id = $2 FOR UPDATE", &p![&id, &ctx.facility_id]).await?,
        false => None,
    }
    .ok_or_else(|| ApiError::not_found("Staff record"))?;
    let date = |s: String| NaiveDate::parse_from_str(&s, "%Y-%m-%d").ok();
    let (Some(joined), Some(last)) = (date(e.s("joined_on")), e.os("last_day").and_then(date)) else {
        return Err(ApiError::conflict("not_leaving", "The HR office has to record the leaving date first"));
    };
    if q.opt("SELECT 1 AS x FROM hr_settlement WHERE user_id = $1 AND status <> 'draft'", &p![&id]).await?.is_some() {
        return Err(ApiError::conflict("settled", "This settlement is already approved"));
    }
    let settings = pay_settings(&q, &ctx).await?;
    let salary = q.opt("SELECT structure_id, basic FROM hr_pay_assignment WHERE user_id = $1 AND from_day <= $2::date ORDER BY from_day DESC LIMIT 1", &p![&id, last.to_string()]).await?;
    let basic = salary.as_ref().map(|a| a.i("basic")).unwrap_or(0);
    let mut lines = vec![];
    let month = mohan_core::hr::month_of(last);
    let on_payroll = q.opt("SELECT 1 AS x FROM hr_payslip s JOIN hr_payroll_run r ON r.id = s.run_id WHERE s.user_id = $1 AND s.month = $2 AND r.status <> 'draft'", &p![&id, &month]).await?.is_some();
    if let (Some(a), false, Some((first, days))) = (&salary, on_payroll, mohan_core::hr::month_bounds(&month)) {
        let sh = sheet(&q, &ctx, first, days, Some(&id)).await?;
        let none = vec![];
        let t = totals(sh.rows.get(&id).unwrap_or(&none), settings.unmarked_absent);
        let paid_days = (t.employed - t.unpaid).max(0.0);
        let pay = compute_pay(basic, &structure_components(&q, &a.s("structure_id")).await?, paid_days, days as f64, &[]);
        if pay.gross > 0 {
            lines.push(line("PAY", format!("Pay for {month} ({paid_days} days)"), PayKind::Earning, pay.gross));
        }
        if pay.deductions > 0 {
            lines.push(line("PAYDED", format!("Deductions for {month}"), PayKind::Deduction, pay.deductions));
        }
    }
    // Unused leave as it stands today: next year's balance is only known once the year has turned.
    let leave_year = last.year().min(today().year());
    ensure_leave_year(&q, &ctx, &id, leave_year).await?;
    for b in balances(&q, &id, leave_year).await? {
        let left = b.f("left").unwrap_or(0.0);
        if b.b("encashable") && left > 0.0 && basic > 0 {
            lines.push(line("LEAVE", format!("Unused {} ({left} days)", b.s("name").to_lowercase()), PayKind::Earning, mohan_core::hr::leave_encashment(basic, left)));
        }
    }
    let years = mohan_core::hr::service_years(joined, last);
    let gratuity = mohan_core::hr::gratuity(basic, years, settings.gratuity_min_years, settings.gratuity_days_per_year);
    if gratuity > 0 {
        lines.push(line("GRATUITY", format!("Gratuity ({years} years of service)"), PayKind::Earning, gratuity));
    }
    for cl in q.rows("SELECT id, claim_no, approved_total - advance_used AS due FROM hr_claim WHERE user_id = $1 AND status = 'approved'", &p![&id]).await? {
        lines.push(line(format!("CLAIM:{}", cl.s("id")), format!("Expense claim {}", cl.s("claim_no")), PayKind::Earning, cl.i("due")));
    }
    for ad in q.rows("SELECT id, amount - settled AS open FROM hr_advance WHERE user_id = $1 AND status = 'paid' AND settled < amount", &p![&id]).await? {
        lines.push(line(format!("ADV:{}", ad.s("id")), "Advance not accounted for", PayKind::Deduction, ad.i("open")));
    }
    let net: i64 = lines.iter().map(|l| if l.kind == PayKind::Deduction { -l.amount } else { l.amount }).sum();
    let s = q
        .one(
            "INSERT INTO hr_settlement (user_id, facility_id, last_day, lines, net, created_by) VALUES ($1,$2,$3::date,$4::jsonb,$5,$6)
             ON CONFLICT (user_id) DO UPDATE SET last_day = $3::date, lines = $4::jsonb, net = $5, created_by = $6, created_at = now() RETURNING id",
            &p![&id, &ctx.facility_id, last.to_string(), crate::db::P::json(&lines), net, &ctx.user.id],
        )
        .await?;
    append_audit(&q, &Audit::new("hr.settlement_compute", "success").by(&ctx).resource("hr_employee", &id)).await?;
    q.commit().await?;
    Ok(ok(json!({ "id": s.s("id"), "lines": lines, "net": net })))
}

async fn step_settlement(State(st): St, Extension(ctx): Cx, Path((id, step)): Path<(String, String)>) -> ApiResult<Response> {
    need_pay(&st, &ctx, "hr_settlement").await?;
    let (from, to) = match step.as_str() {
        "approve" => ("draft", "approved"),
        "pay" => ("approved", "paid"),
        _ => return Err(ApiError::not_found("Step")),
    };
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let s = match is_uuid(&id) {
        true => q.opt("SELECT status, lines, user_id FROM hr_settlement WHERE id = $1 AND facility_id = $2 FOR UPDATE", &p![&id, &ctx.facility_id]).await?,
        false => None,
    }
    .ok_or_else(|| ApiError::not_found("Settlement"))?;
    if s.s("status") != from {
        return Err(ApiError::conflict("wrong_state", format!("This settlement is {}; it has to be {from} first", s.s("status"))));
    }
    q.exec(
        "UPDATE hr_settlement SET status = $2, approved_by = COALESCE(approved_by, $3::uuid), paid_at = CASE WHEN $2 = 'paid' THEN now() END WHERE id = $1",
        &p![&id, to, &ctx.user.id],
    )
    .await?;
    if to == "paid" {
        settle_lines(&q, &s["lines"]).await?;
    }
    append_audit(&q, &Audit::new("hr.settlement_step", "success").by(&ctx).resource("hr_settlement", &id).details(json!({ "to": to }))).await?;
    q.commit().await?;
    Ok(ok(json!({ "status": to })))
}
