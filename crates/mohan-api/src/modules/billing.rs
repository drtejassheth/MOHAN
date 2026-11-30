//! Adm2a / Adm2b — billing and payments (features modelled on the OpenMRS billing module). Charges are added
//! automatically: the section's visit fee when a patient arrives or is sent there, the price of every lab test
//! or scan when it is ordered, and each medicine when it is dispensed. Staff add other charges, discounts,
//! choose the payer, take payments and print receipts. Amounts are whole paise.
use crate::app::{AppState, Body_, Cx, St, created, ok, take};
use crate::db::{RowExt, Tx};
use crate::error::{ApiError, ApiResult};
use crate::modules::ed_common::*;
use crate::p;
use crate::platform::audit::{Audit, append_audit, audit_standalone};
use crate::platform::authz::{require_permission, res, res_id};
use crate::platform::context::Ctx;
use axum::extract::{Path, Query};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Extension, Router, extract::State};
use serde::Deserialize;
use serde_json::{Value, json};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/v1/services", get(services).post(add_service))
        .route("/v1/services/{id}", post(update_service))
        .route("/v1/bills", get(bills))
        .route("/v1/bills/{id}", get(bill))
        .route("/v1/patients/{id}/bills", get(patient_bills))
        .route("/v1/patients/{id}/charges", post(add_line))
        .route("/v1/bill-lines/{id}/discount", post(discount))
        .route("/v1/bill-lines/{id}/remove", post(remove_line))
        .route("/v1/bills/{id}/payer", post(set_payer))
        .route("/v1/bills/{id}/finalize", post(finalize))
        .route("/v1/bills/{id}/void", post(void))
        .route("/v1/bills/{id}/payments", post(pay))
        .route("/v1/payments/summary", get(collection))
}

/// Totals for bill `b` as SQL expressions: gross, discount, paid (all paise).
pub const TOTALS: &str = r#"
    (SELECT COALESCE(sum(round(l.qty * l.unit_paise)), 0)::bigint FROM bill_line l WHERE l.bill_id = b.id AND l.removed_at IS NULL) AS gross,
    (SELECT COALESCE(sum(l.discount_paise), 0)::bigint FROM bill_line l WHERE l.bill_id = b.id AND l.removed_at IS NULL) AS discount,
    (SELECT COALESCE(sum(y.amount_paise), 0)::bigint FROM payment y WHERE y.bill_id = b.id) AS paid"#;

fn with_balance(mut b: Value) -> Value {
    let net = b.i("gross") - b.i("discount");
    b["net"] = json!(net);
    b["balance"] = json!(net - b.i("paid"));
    b
}

fn paise(rupees: f64) -> i64 {
    (rupees * 100.0).round() as i64
}

/// The patient's open bill here, created if needed.
async fn open_bill(q: &Tx<'_>, ctx: &Ctx, patient_id: &str, visit_id: Option<&str>) -> ApiResult<String> {
    if let Some(b) = q.opt("SELECT id FROM bill WHERE facility_id = $1 AND patient_id = $2 AND status = 'open' FOR UPDATE", &p![&ctx.facility_id, patient_id]).await? {
        return Ok(b.s("id"));
    }
    let now = now_iso();
    let no = format!("B-{}{}-{:05}", &now[2..4], &now[5..7], next_seq(q, &ctx.facility_id, "bill").await?);
    Ok(q.one("INSERT INTO bill (facility_id, bill_no, patient_id, visit_id) VALUES ($1,$2,$3,$4) RETURNING id", &p![&ctx.facility_id, &no, patient_id, visit_id])
        .await?
        .s("id"))
}

/// Add a charge to the patient's open bill (nothing for a zero price).
#[allow(clippy::too_many_arguments)]
pub async fn add_charge(q: &Tx<'_>, ctx: &Ctx, patient_id: &str, visit_id: Option<&str>, source: &str, ref_id: Option<&str>, desc: &str, qty: f64, unit_paise: i64) -> ApiResult<()> {
    if unit_paise <= 0 || qty <= 0.0 {
        return Ok(());
    }
    let bill = open_bill(q, ctx, patient_id, visit_id).await?;
    q.exec(
        "INSERT INTO bill_line (bill_id, source, ref_id, description, qty, unit_paise, added_by) VALUES ($1,$2,$3,$4,$5,$6,$7)",
        &p![&bill, source, ref_id, desc, qty, unit_paise, &ctx.user.id],
    )
    .await?;
    Ok(())
}

/// Take back an automatic charge whose reason went away (e.g. a cancelled order), if its bill is still open.
pub async fn withdraw_charge(q: &Tx<'_>, ref_id: &str, reason: &str) -> ApiResult<()> {
    q.exec(
        "UPDATE bill_line l SET removed_at = now(), removed_reason = $2 FROM bill b
          WHERE l.ref_id = $1 AND l.removed_at IS NULL AND b.id = l.bill_id AND b.status = 'open'",
        &p![ref_id, reason],
    )
    .await?;
    Ok(())
}

/// The visit fee(s) of a section, charged when a patient arrives there or is sent there.
pub async fn charge_section_fee(q: &Tx<'_>, ctx: &Ctx, patient_id: &str, visit_id: &str, unit_code: &str) -> ApiResult<()> {
    let fees = q
        .rows("SELECT id, name, price_paise FROM billable_service WHERE facility_id = $1 AND auto_unit_code = $2 AND active", &p![&ctx.facility_id, unit_code])
        .await?;
    for f in fees {
        let ref_id = format!("{}:{visit_id}", f.s("id"));
        // Once per visit: coming back to the section does not charge the fee again.
        if q.opt("SELECT 1 AS x FROM bill_line WHERE ref_id = $1 AND removed_at IS NULL", &p![&ref_id]).await?.is_some() {
            continue;
        }
        add_charge(q, ctx, patient_id, Some(visit_id), "service", Some(&ref_id), &f.s("name"), 1.0, f.i("price_paise")).await?;
    }
    Ok(())
}

async fn can_view(st: &AppState, ctx: &Ctx) -> ApiResult<()> {
    if ctx.has("Adm2a:bill.manage") || ctx.has("Adm2b:payment.take") {
        return Ok(());
    }
    require_permission(&st.db, ctx, "Adm2a:bill.manage", res("bill")).await.map(|_| ())
}

// ---------------- price list ----------------

async fn services(State(st): St, Extension(ctx): Cx) -> ApiResult<Response> {
    if !ctx.has("Med2a:order.place") {
        can_view(&st, &ctx).await?;
    }
    let rows = st
        .db
        .rows(
            r#"SELECT id, code, name, category, price_paise AS "pricePaise", auto_unit_code AS "autoUnitCode", active
                 FROM billable_service WHERE facility_id = $1 ORDER BY category, name"#,
            &p![&ctx.facility_id],
        )
        .await?;
    let tests = st
        .db
        .rows(r#"SELECT code, name, kind, category, price_paise AS "pricePaise" FROM order_concept WHERE active ORDER BY kind, category, name"#, &[])
        .await?;
    Ok(ok(json!({ "services": rows, "orderables": tests })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ServiceIn {
    code: String,
    name: String,
    category: String,
    price: f64,
    #[serde(default)]
    auto_unit_code: Option<String>,
}

fn check_auto_unit(errs: &mut Vec<String>, u: &Option<String>) -> Option<String> {
    let u = u.as_ref().map(|x| x.trim().to_string()).filter(|x| !x.is_empty())?;
    if !mohan_core::clinical::is_patient_unit(&u) {
        errs.push("autoUnitCode: must be a Medical section".into());
    }
    Some(u)
}

async fn add_service(State(st): St, Extension(ctx): Cx, body: Result<Body_<ServiceIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm2a:bill.manage", res("billable_service")).await?;
    let b = take(body, "Invalid service")?;
    let mut errs = vec![];
    let code = b.code.trim().to_uppercase();
    if !regex::Regex::new(r"^[A-Z0-9][A-Z0-9-]{1,31}$").unwrap().is_match(&code) {
        errs.push("code: 2–32 letters, digits or dashes".into());
    }
    check_len(&mut errs, "name", &b.name, 2, 120);
    check_len(&mut errs, "category", &b.category, 2, 60);
    check_num(&mut errs, "price", Some(b.price), 0.0, 10_000_000.0);
    let auto = check_auto_unit(&mut errs, &b.auto_unit_code);
    finish_checks("Invalid service", errs)?;
    let r = st
        .db
        .one(
            "INSERT INTO billable_service (facility_id, code, name, category, price_paise, auto_unit_code) VALUES ($1,$2,$3,$4,$5,$6) RETURNING id",
            &p![&ctx.facility_id, &code, b.name.trim(), b.category.trim(), paise(b.price), auto],
        )
        .await
        .map_err(|e| if e.is_unique_violation() { ApiError::conflict("duplicate_service", "A service with this code already exists") } else { e })?;
    audit_standalone(&st.db, &Audit::new("billing.service_add", "success").by(&ctx).resource("billable_service", r.s("id"))).await?;
    Ok(created(json!({ "id": r.s("id") })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ServiceUpdate {
    price: f64,
    active: bool,
    #[serde(default)]
    auto_unit_code: Option<String>,
}

async fn update_service(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<ServiceUpdate>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm2a:bill.manage", res_id("billable_service", &id)).await?;
    let b = take(body, "Invalid service")?;
    let mut errs = vec![];
    check_num(&mut errs, "price", Some(b.price), 0.0, 10_000_000.0);
    let auto = check_auto_unit(&mut errs, &b.auto_unit_code);
    finish_checks("Invalid service", errs)?;
    if !is_uuid(&id) {
        return Err(ApiError::not_found("Service"));
    }
    let n = st
        .db
        .exec(
            "UPDATE billable_service SET price_paise = $3, active = $4, auto_unit_code = $5 WHERE id = $1 AND facility_id = $2",
            &p![&id, &ctx.facility_id, paise(b.price), b.active, auto],
        )
        .await?;
    if n == 0 {
        return Err(ApiError::not_found("Service"));
    }
    audit_standalone(&st.db, &Audit::new("billing.service_update", "success").by(&ctx).resource("billable_service", &id)).await?;
    Ok(ok(json!({ "ok": true })))
}

// ---------------- bills ----------------

#[derive(Deserialize)]
struct BillsQ {
    status: Option<String>,
    q: Option<String>,
}

async fn bills(State(st): St, Extension(ctx): Cx, Query(qs): Query<BillsQ>) -> ApiResult<Response> {
    can_view(&st, &ctx).await?;
    let status = qs.status.unwrap_or_else(|| "open".into());
    let filter = match status.as_str() {
        "open" => "b.status = 'open'",
        "due" => "b.status <> 'void'",
        "final" => "b.status = 'final'",
        "all" => "true",
        _ => return Err(ApiError::bad_request("status: open, due, final or all")),
    };
    let q = qs.q.unwrap_or_default().trim().chars().take(60).collect::<String>();
    let like = format!("%{}%", q.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
    let rows = st
        .db
        .rows(
            &format!(
                r#"SELECT b.id, b.bill_no AS "billNo", b.status, b.payer, b.created_at AS "createdAt", p.id AS "patientId", {PATIENT_LABEL} AS "patientLabel",
                          p.uhid, {TOTALS}
                     FROM bill b JOIN patient p ON p.id = b.patient_id
                    WHERE b.facility_id = $1 AND {filter} AND ($2 = '%%' OR b.bill_no ILIKE $2 OR p.uhid ILIKE $2 OR {PATIENT_LABEL} ILIKE $2)
                    ORDER BY b.created_at DESC LIMIT 200"#
            ),
            &p![&ctx.facility_id, &like],
        )
        .await?;
    let mut rows: Vec<Value> = rows.into_iter().map(with_balance).collect();
    if status == "due" {
        rows.retain(|b| b.i("balance") > 0);
    }
    Ok(ok(json!({ "bills": rows })))
}

async fn load_bill(st: &AppState, ctx: &Ctx, id: &str) -> ApiResult<Value> {
    if !is_uuid(id) {
        return Err(ApiError::not_found("Bill"));
    }
    let b = st
        .db
        .opt(
            &format!(
                r#"SELECT b.id, b.bill_no AS "billNo", b.status, b.payer, b.payer_ref AS "payerRef", b.created_at AS "createdAt", b.finalized_at AS "finalizedAt",
                          b.void_reason AS "voidReason", b.version, p.id AS "patientId", {PATIENT_LABEL} AS "patientLabel", p.uhid, p.phone, {TOTALS}
                     FROM bill b JOIN patient p ON p.id = b.patient_id WHERE b.id = $1 AND b.facility_id = $2"#
            ),
            &p![id, &ctx.facility_id],
        )
        .await?
        .ok_or_else(|| ApiError::not_found("Bill"))?;
    let lines = st
        .db
        .rows(
            r#"SELECT l.id, l.source, l.description, l.qty::float AS qty, l.unit_paise AS "unitPaise", round(l.qty * l.unit_paise)::bigint AS amount,
                      l.discount_paise AS "discountPaise", l.discount_reason AS "discountReason", l.added_at AS "addedAt", u.display_name AS "addedBy",
                      l.removed_at AS "removedAt", l.removed_reason AS "removedReason"
                 FROM bill_line l JOIN app_user u ON u.id = l.added_by WHERE l.bill_id = $1 ORDER BY l.added_at"#,
            &p![id],
        )
        .await?;
    let payments = st
        .db
        .rows(
            r#"SELECT y.id, y.receipt_no AS "receiptNo", y.amount_paise AS "amountPaise", y.mode, y.reference, y.taken_at AS "takenAt", u.display_name AS "takenBy"
                 FROM payment y JOIN app_user u ON u.id = y.taken_by WHERE y.bill_id = $1 ORDER BY y.taken_at"#,
            &p![id],
        )
        .await?;
    Ok(json!({ "bill": with_balance(b), "lines": lines, "payments": payments }))
}

async fn bill(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    can_view(&st, &ctx).await?;
    Ok(ok(load_bill(&st, &ctx, &id).await?))
}

async fn patient_bills(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    if !(ctx.has("Adm2a:bill.manage") || ctx.has("Adm2b:payment.take")) {
        require_permission(&st.db, &ctx, "Adm1a:patient.read", res_id("patient", &id)).await?;
    }
    crate::modules::chart::patient_row(&st.db, &ctx, &id).await?;
    let rows = st
        .db
        .rows(
            &format!(
                r#"SELECT b.id, b.bill_no AS "billNo", b.status, b.payer, b.created_at AS "createdAt", {TOTALS}
                     FROM bill b WHERE b.patient_id = $1 AND b.facility_id = $2 ORDER BY b.created_at DESC"#
            ),
            &p![&id, &ctx.facility_id],
        )
        .await?;
    Ok(ok(json!({ "bills": rows.into_iter().map(with_balance).collect::<Vec<_>>() })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LineIn {
    #[serde(default)]
    service_id: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default = "one")]
    qty: f64,
    #[serde(default)]
    price: Option<f64>,
}

fn one() -> f64 {
    1.0
}

async fn add_line(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<LineIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm2a:bill.manage", res_id("patient", &id)).await?;
    let b = take(body, "Invalid charge")?;
    crate::modules::chart::patient_row(&st.db, &ctx, &id).await?;
    let mut errs = vec![];
    check_num(&mut errs, "qty", Some(b.qty), 0.01, 1000.0);
    let (desc, price, source, ref_id) = match &b.service_id {
        Some(sid) => {
            let s = if is_uuid(sid) {
                st.db.opt("SELECT id, name, price_paise FROM billable_service WHERE id = $1 AND facility_id = $2 AND active", &p![sid, &ctx.facility_id]).await?
            } else {
                None
            };
            let s = s.ok_or_else(|| ApiError::not_found("Service"))?;
            (s.s("name"), s.i("price_paise"), "service", Some(s.s("id")))
        }
        None => {
            let d = b.description.clone().unwrap_or_default();
            check_len(&mut errs, "description", &d, 2, 120);
            check_num(&mut errs, "price", b.price.or(Some(-1.0)), 0.01, 10_000_000.0);
            (d.trim().to_string(), paise(b.price.unwrap_or(0.0)), "manual", None)
        }
    };
    finish_checks("Invalid charge", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let visit = crate::modules::chart::active_visit(&q, &ctx, &id).await?;
    add_charge(&q, &ctx, &id, visit.as_ref().map(|v| v.0.as_str()), source, ref_id.as_deref(), &desc, b.qty, price).await?;
    append_audit(&q, &Audit::new("billing.charge_add", "success").by(&ctx).resource("patient", &id)).await?;
    q.commit().await?;
    Ok(created(json!({ "ok": true })))
}

/// A line on an open bill of this facility, locked.
async fn open_line(q: &Tx<'_>, ctx: &Ctx, id: &str) -> ApiResult<Value> {
    if !is_uuid(id) {
        return Err(ApiError::not_found("Charge"));
    }
    let l = q
        .opt(
            "SELECT l.*, b.status AS bill_status FROM bill_line l JOIN bill b ON b.id = l.bill_id WHERE l.id = $1 AND b.facility_id = $2 FOR UPDATE OF l",
            &p![id, &ctx.facility_id],
        )
        .await?
        .ok_or_else(|| ApiError::not_found("Charge"))?;
    if l.s("bill_status") != "open" {
        return Err(ApiError::conflict("bill_closed", "This bill is final; changes need a new bill"));
    }
    if l.os("removed_at").is_some() {
        return Err(ApiError::conflict("line_removed", "This charge was removed"));
    }
    Ok(l)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DiscountIn {
    amount: f64,
    reason: String,
}

async fn discount(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<DiscountIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm2a:bill.manage", res_id("bill_line", &id)).await?;
    let b = take(body, "Invalid discount")?;
    let mut errs = vec![];
    check_len(&mut errs, "reason", &b.reason, 3, 200);
    check_num(&mut errs, "amount", Some(b.amount), 0.0, 10_000_000.0);
    finish_checks("Invalid discount", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let l = open_line(&q, &ctx, &id).await?;
    let amount = (l.f("qty").unwrap_or(1.0) * l.i("unit_paise") as f64).round() as i64;
    let d = paise(b.amount);
    if d > amount {
        return Err(ApiError::bad_request("The discount is more than the charge"));
    }
    q.exec("UPDATE bill_line SET discount_paise = $2, discount_reason = $3 WHERE id = $1", &p![&id, d, b.reason.trim()]).await?;
    append_audit(&q, &Audit::new("billing.discount", "success").by(&ctx).resource("bill_line", &id).details(json!({ "discountPaise": d }))).await?;
    q.commit().await?;
    Ok(ok(json!({ "ok": true })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReasonIn {
    reason: String,
}

async fn remove_line(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<ReasonIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm2a:bill.manage", res_id("bill_line", &id)).await?;
    let b = take(body, "Invalid request")?;
    let mut errs = vec![];
    check_len(&mut errs, "reason", &b.reason, 3, 200);
    finish_checks("Invalid request", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    open_line(&q, &ctx, &id).await?;
    q.exec("UPDATE bill_line SET removed_at = now(), removed_reason = $2 WHERE id = $1", &p![&id, b.reason.trim()]).await?;
    append_audit(&q, &Audit::new("billing.charge_remove", "success").by(&ctx).resource("bill_line", &id)).await?;
    q.commit().await?;
    Ok(ok(json!({ "ok": true })))
}

async fn lock_bill(q: &Tx<'_>, ctx: &Ctx, id: &str) -> ApiResult<Value> {
    if !is_uuid(id) {
        return Err(ApiError::not_found("Bill"));
    }
    q.opt("SELECT * FROM bill WHERE id = $1 AND facility_id = $2 FOR UPDATE", &p![id, &ctx.facility_id]).await?.ok_or_else(|| ApiError::not_found("Bill"))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PayerIn {
    payer: String,
    #[serde(default)]
    payer_ref: Option<String>,
}

async fn set_payer(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<PayerIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm2a:bill.manage", res_id("bill", &id)).await?;
    let b = take(body, "Invalid payer")?;
    let mut errs = vec![];
    check_enum(&mut errs, "payer", &b.payer, &["self", "insurance", "scheme", "free"]);
    let pref = crate::modules::chart::opt_text(&mut errs, "payerRef", &b.payer_ref, 80);
    if (b.payer == "insurance" || b.payer == "scheme") && pref.is_none() {
        errs.push("payerRef: give the policy or scheme card number".into());
    }
    finish_checks("Invalid payer", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let bill = lock_bill(&q, &ctx, &id).await?;
    if bill.s("status") == "void" {
        return Err(ApiError::conflict("bill_void", "This bill was cancelled"));
    }
    q.exec("UPDATE bill SET payer = $2, payer_ref = $3, version = version + 1 WHERE id = $1", &p![&id, &b.payer, pref]).await?;
    append_audit(&q, &Audit::new("billing.payer", "success").by(&ctx).resource("bill", &id).details(json!({ "payer": b.payer }))).await?;
    q.commit().await?;
    Ok(ok(json!({ "ok": true })))
}

async fn finalize(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm2a:bill.manage", res_id("bill", &id)).await?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let bill = lock_bill(&q, &ctx, &id).await?;
    if bill.s("status") != "open" {
        return Err(ApiError::conflict("bill_closed", "Only an open bill can be made final"));
    }
    q.exec("UPDATE bill SET status = 'final', finalized_at = now(), version = version + 1 WHERE id = $1", &p![&id]).await?;
    append_audit(&q, &Audit::new("billing.finalize", "success").by(&ctx).resource("bill", &id)).await?;
    q.commit().await?;
    Ok(ok(json!({ "ok": true })))
}

async fn void(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<ReasonIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm2a:bill.manage", res_id("bill", &id)).await?;
    let b = take(body, "Invalid request")?;
    let mut errs = vec![];
    check_len(&mut errs, "reason", &b.reason, 5, 200);
    finish_checks("Invalid request", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let bill = lock_bill(&q, &ctx, &id).await?;
    if bill.s("status") == "void" {
        return Err(ApiError::conflict("bill_void", "Already cancelled"));
    }
    if q.opt("SELECT 1 AS x FROM payment WHERE bill_id = $1", &p![&id]).await?.is_some() {
        return Err(ApiError::conflict("bill_has_payments", "A bill with payments cannot be cancelled; refund first"));
    }
    q.exec("UPDATE bill SET status = 'void', void_reason = $2, version = version + 1 WHERE id = $1", &p![&id, b.reason.trim()]).await?;
    append_audit(&q, &Audit::new("billing.void", "success").by(&ctx).resource("bill", &id)).await?;
    q.commit().await?;
    Ok(ok(json!({ "ok": true })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PayIn {
    amount: f64,
    mode: String,
    #[serde(default)]
    reference: Option<String>,
}

async fn pay(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<PayIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm2b:payment.take", res_id("bill", &id)).await?;
    let b = take(body, "Invalid payment")?;
    let mut errs = vec![];
    check_enum(&mut errs, "mode", &b.mode, &["cash", "upi", "card", "insurance", "refund"]);
    check_num(&mut errs, "amount", Some(b.amount), 0.01, 10_000_000.0);
    let reference = crate::modules::chart::opt_text(&mut errs, "reference", &b.reference, 80);
    if ["upi", "card", "insurance"].contains(&b.mode.as_str()) && reference.is_none() {
        errs.push("reference: give the transaction or claim number".into());
    }
    finish_checks("Invalid payment", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let bill = lock_bill(&q, &ctx, &id).await?;
    if bill.s("status") == "void" {
        return Err(ApiError::conflict("bill_void", "This bill was cancelled"));
    }
    let t = with_balance(q.one(&format!("SELECT {TOTALS} FROM bill b WHERE b.id = $1"), &p![&id]).await?);
    let amount = paise(b.amount);
    let signed = if b.mode == "refund" { -amount } else { amount };
    if b.mode == "refund" && amount > t.i("paid") {
        return Err(ApiError::bad_request("A refund cannot be more than what was paid"));
    }
    if b.mode != "refund" && amount > t.i("balance") {
        return Err(ApiError::bad_request(format!("Only {} is due", mohan_core::records::rupees(t.i("balance").max(0)))));
    }
    let now = now_iso();
    let receipt = format!("R-{}{}-{:05}", &now[2..4], &now[5..7], next_seq(&q, &ctx.facility_id, "receipt").await?);
    let r = q
        .one(
            "INSERT INTO payment (bill_id, receipt_no, amount_paise, mode, reference, taken_by) VALUES ($1,$2,$3,$4,$5,$6) RETURNING id",
            &p![&id, &receipt, signed, &b.mode, reference, &ctx.user.id],
        )
        .await?;
    append_audit(&q, &Audit::new("billing.payment", "success").by(&ctx).resource("bill", &id).details(json!({ "amountPaise": signed, "mode": b.mode }))).await?;
    q.commit().await?;
    Ok(created(json!({ "id": r.s("id"), "receiptNo": receipt, "balance": t.i("balance") - signed })))
}

#[derive(Deserialize)]
struct DayQ {
    date: Option<String>,
}

/// Collection for one day (India time) by payment mode.
async fn collection(State(st): St, Extension(ctx): Cx, Query(qs): Query<DayQ>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm2b:payment.take", res("payment")).await?;
    let day = match qs.date.filter(|d| !d.is_empty()) {
        Some(d) => chrono::NaiveDate::parse_from_str(&d, "%Y-%m-%d").map_err(|_| ApiError::bad_request("date: use YYYY-MM-DD"))?.to_string(),
        None => (chrono::Utc::now() + chrono::Duration::minutes(330)).date_naive().to_string(),
    };
    let rows = st
        .db
        .rows(
            r#"SELECT y.mode, count(*)::int AS count, sum(y.amount_paise)::bigint AS total
                 FROM payment y JOIN bill b ON b.id = y.bill_id
                WHERE b.facility_id = $1 AND (y.taken_at + interval '330 minutes')::date = $2::date GROUP BY y.mode ORDER BY y.mode"#,
            &p![&ctx.facility_id, &day],
        )
        .await?;
    let total: i64 = rows.iter().map(|r| r.i("total")).sum();
    Ok(ok(json!({ "date": day, "byMode": rows, "total": total })))
}
