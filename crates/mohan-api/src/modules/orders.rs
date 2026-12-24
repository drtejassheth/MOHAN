//! Orders and results: lab tests (Med4a), imaging (Med4b) and medicines dispensed by the pharmacy (Adm4d).
//! Features modelled on OpenMRS orders, laboratory, radiology and dispensing apps; MOHAN's own code.
//! Automatic steps: the price of a test or scan is billed when ordered (and withdrawn if cancelled); a sample
//! number is given at collection; results are flagged against reference ranges and a critical value creates
//! an urgent to-do for the ordering section; medicines are checked against recorded allergies, their quantity
//! is worked out from dose × frequency × days, and dispensing takes stock earliest-expiry first and bills it.
use crate::app::{AppState, Body_, Cx, St, created, ok, take};
use crate::db::{RowExt, Tx};
use crate::error::{ApiError, ApiResult};
use crate::modules::billing::{add_charge, withdraw_charge};
use crate::modules::chart::{active_visit, chart_read, opt_text, patient_row};
use crate::modules::ed_common::*;
use crate::p;
use crate::platform::audit::{Audit, append_audit};
use crate::platform::authz::{require_permission, res, res_id};
use crate::platform::context::Ctx;
use axum::extract::{Path, Query};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Extension, Router, extract::State};
use mohan_core::records::lab_flag;
use serde::Deserialize;
use serde_json::{Value, json};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/v1/orderables", get(orderables))
        .route("/v1/patients/{id}/orders", get(patient_orders).post(place))
        .route("/v1/orders/{id}/cancel", post(cancel))
        .route("/v1/orders/{id}/decline", post(decline))
        .route("/v1/lab/worklist", get(lab_worklist))
        .route("/v1/orders/{id}/collect", post(collect))
        .route("/v1/orders/{id}/results", post(results))
        .route("/v1/imaging/worklist", get(imaging_worklist))
        .route("/v1/orders/{id}/schedule", post(schedule))
        .route("/v1/orders/{id}/report", post(report))
        .route("/v1/pharmacy/queue", get(pharmacy_queue))
        .route("/v1/orders/{id}/dispense", post(dispense))
}

/// Doses a day for common frequency codes (None = as needed, quantity must be given).
pub fn doses_per_day(freq: &str) -> Option<f64> {
    Some(match freq.trim().to_uppercase().as_str() {
        "OD" | "HS" | "ONCE DAILY" => 1.0,
        "BD" | "BID" => 2.0,
        "TDS" | "TID" => 3.0,
        "QID" | "QDS" => 4.0,
        "Q6H" => 4.0,
        "Q8H" => 3.0,
        "Q12H" => 2.0,
        "STAT" => return Some(f64::NAN), // a single dose, whatever the duration
        _ => return None,
    })
}

pub(crate) const ORDER_COLS: &str = r#"o.id, o.order_no AS "orderNo", o.kind, o.concept_code AS "conceptCode", o.item_id AS "itemId", o.name, o.priority, o.status,
    o.instructions, o.dose::float AS dose, o.dose_unit AS "doseUnit", o.route, o.frequency, o.duration_days AS "durationDays", o.quantity::float AS quantity,
    o.dispensed_qty::float AS "dispensedQty", o.allergy_override AS "allergyOverride", o.sample_no AS "sampleNo", o.collected_at AS "collectedAt",
    o.scheduled_at AS "scheduledAt", o.ordering_unit AS "orderingUnit", o.ordered_at AS "orderedAt", ou.display_name AS "orderedBy",
    o.completed_at AS "completedAt", cu.display_name AS "completedBy", o.stop_reason AS "stopReason", o.version"#;

pub(crate) const ORDER_JOINS: &str = "JOIN app_user ou ON ou.id = o.ordered_by LEFT JOIN app_user cu ON cu.id = o.completed_by";

pub(crate) async fn with_results(db: &crate::db::Db, mut orders: Vec<Value>) -> ApiResult<Vec<Value>> {
    let ids: Vec<String> = orders.iter().filter(|o| o.s("kind") != "drug").map(|o| o.s("id")).collect();
    if ids.is_empty() {
        return Ok(orders);
    }
    let results = db
        .rows(
            r#"SELECT r.order_id AS "orderId", r.component_code AS code, r.component_name AS name, r.value_num::float AS "valueNum", r.value_text AS "valueText",
                      r.unit, r.ref_range AS "refRange", r.flag, r.entered_at AS "enteredAt"
                 FROM lab_result r WHERE r.order_id = ANY($1::uuid[]) ORDER BY r.entered_at"#,
            &[crate::db::P::arr(&ids)],
        )
        .await?;
    let reports = db
        .rows(
            r#"SELECT i.order_id AS "orderId", i.findings, i.impression, i.image_url AS "imageUrl", i.reported_at AS "reportedAt", u.display_name AS "reportedBy"
                 FROM imaging_report i JOIN app_user u ON u.id = i.reported_by WHERE i.order_id = ANY($1::uuid[])"#,
            &[crate::db::P::arr(&ids)],
        )
        .await?;
    for o in orders.iter_mut() {
        let id = o.s("id");
        o["results"] = json!(results.iter().filter(|r| r.s("orderId") == id).collect::<Vec<_>>());
        o["report"] = reports.iter().find(|r| r.s("orderId") == id).cloned().unwrap_or(Value::Null);
    }
    Ok(orders)
}

/// Tests, scans and medicines (with stock on hand) that can be ordered.
async fn orderables(State(st): St, Extension(ctx): Cx) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med2a:order.place", res("order")).await?;
    let concepts = st
        .db
        .rows(
            r#"SELECT code, kind, name, category, specimen, components, price_paise AS "pricePaise", turnaround_min AS "turnaroundMin"
                 FROM order_concept WHERE active ORDER BY kind, category, name"#,
            &[],
        )
        .await?;
    let drugs = st
        .db
        .rows(
            r#"SELECT i.id, i.code, i.name, i.strength, i.form, i.base_unit AS "baseUnit", i.price_paise AS "pricePaise",
                      COALESCE((SELECT sum(b.qty) FROM stock_batch b WHERE b.item_id = i.id AND (b.expiry_date IS NULL OR b.expiry_date >= current_date)), 0)::float AS "onHand"
                 FROM item i WHERE i.facility_id = $1 AND i.item_type = 'drug' AND i.status = 'active' ORDER BY i.name"#,
            &p![&ctx.facility_id],
        )
        .await?;
    Ok(ok(json!({ "concepts": concepts, "drugs": drugs })))
}

async fn patient_orders(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    patient_row(&st.db, &ctx, &id).await?;
    chart_read(&st.db, &ctx, &id).await?;
    let orders = st
        .db
        .rows(&format!("SELECT {ORDER_COLS} FROM clinical_order o {ORDER_JOINS} WHERE o.patient_id = $1 AND o.facility_id = $2 ORDER BY o.ordered_at DESC LIMIT 200"), &p![&id, &ctx.facility_id])
        .await?;
    Ok(ok(json!({ "orders": with_results(&st.db, orders).await? })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PlaceIn {
    kind: String,
    #[serde(default)]
    concept_code: Option<String>,
    #[serde(default)]
    item_id: Option<String>,
    #[serde(default)]
    priority: Option<String>,
    #[serde(default)]
    instructions: Option<String>,
    #[serde(default)]
    dose: Option<f64>,
    #[serde(default)]
    dose_unit: Option<String>,
    #[serde(default)]
    route: Option<String>,
    #[serde(default)]
    frequency: Option<String>,
    #[serde(default)]
    duration_days: Option<i64>,
    #[serde(default)]
    quantity: Option<f64>,
    /// Reason for prescribing despite a recorded allergy.
    #[serde(default)]
    allergy_override: Option<String>,
}

async fn next_no(q: &Tx<'_>, ctx: &Ctx, prefix: &str, seq: &str) -> ApiResult<String> {
    let now = now_iso();
    Ok(format!("{prefix}-{}{}-{:05}", &now[2..4], &now[5..7], next_seq(q, &ctx.facility_id, seq).await?))
}

async fn place(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<PlaceIn>, ApiError>) -> ApiResult<Response> {
    patient_row(&st.db, &ctx, &id).await?;
    require_permission(&st.db, &ctx, "Med2a:order.place", res_id("patient", &id)).await?;
    let b = take(body, "Invalid order")?;
    let mut errs = vec![];
    check_enum(&mut errs, "kind", &b.kind, &["lab", "imaging", "drug"]);
    let priority = b.priority.clone().unwrap_or_else(|| "routine".into());
    check_enum(&mut errs, "priority", &priority, &["routine", "urgent", "stat"]);
    let instructions = opt_text(&mut errs, "instructions", &b.instructions, 300);
    let override_reason = opt_text(&mut errs, "allergyOverride", &b.allergy_override, 200);
    finish_checks("Invalid order", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let visit = active_visit(&q, &ctx, &id).await?;
    let (vid, unit) = (visit.as_ref().map(|v| v.0.clone()), visit.as_ref().map(|v| v.1.clone()));
    let (order_id, order_no, warnings) = if b.kind == "drug" {
        let item_id = b.item_id.clone().filter(|i| is_uuid(i)).ok_or_else(|| ApiError::bad_request("itemId: choose a medicine"))?;
        let item = q
            .opt("SELECT id, name, strength, form FROM item WHERE id = $1 AND facility_id = $2 AND item_type = 'drug' AND status = 'active'", &p![&item_id, &ctx.facility_id])
            .await?
            .ok_or_else(|| ApiError::not_found("Medicine"))?;
        let mut errs = vec![];
        check_num(&mut errs, "dose", b.dose.or(Some(-1.0)), 0.001, 100_000.0);
        let dose_unit = opt_text(&mut errs, "doseUnit", &b.dose_unit, 20).unwrap_or_default();
        if dose_unit.is_empty() {
            errs.push("doseUnit: required (e.g. tab, mg, ml)".into());
        }
        let route = opt_text(&mut errs, "route", &b.route, 30).unwrap_or_else(|| "oral".into());
        let freq = opt_text(&mut errs, "frequency", &b.frequency, 30).unwrap_or_default();
        if freq.is_empty() {
            errs.push("frequency: required (e.g. OD, BD, TDS, SOS)".into());
        }
        check_num(&mut errs, "durationDays", b.duration_days.map(|d| d as f64), 1.0, 365.0);
        check_num(&mut errs, "quantity", b.quantity, 0.01, 100_000.0);
        finish_checks("Invalid prescription", errs)?;
        // Quantity to supply: given, or dose count × days for tablet-like units.
        let quantity = match b.quantity {
            Some(x) => x,
            None => {
                let per_day = doses_per_day(&freq);
                let countable = ["tab", "tablet", "cap", "capsule", "sachet", "puff", "drop", "vial", "amp", "ampoule", "unit"].contains(&dose_unit.to_lowercase().as_str());
                match (per_day, b.duration_days, countable) {
                    (Some(pd), _, true) if pd.is_nan() => b.dose.unwrap_or(1.0).ceil(),
                    (Some(pd), Some(d), true) => (b.dose.unwrap_or(1.0) * pd * d as f64).ceil(),
                    _ => return Err(ApiError::bad_request("quantity: give the quantity to supply")),
                }
            }
        };
        // Allergy check against the patient's recorded drug allergies.
        let name = item.s("name");
        let allergies = q.rows("SELECT allergen FROM allergy WHERE patient_id = $1 AND status = 'active'", &p![&id]).await?;
        let lname = name.to_lowercase();
        let hits: Vec<String> = allergies
            .iter()
            .map(|a| a.s("allergen"))
            .filter(|a| {
                let la = a.to_lowercase();
                la.len() >= 3 && (lname.contains(&la) || lname.split_whitespace().next().is_some_and(|w| w.len() >= 4 && la.contains(w)))
            })
            .collect();
        if !hits.is_empty() && override_reason.is_none() {
            return Err(ApiError::conflict("allergy_warning", format!("Recorded allergy: {}. Give a reason to prescribe anyway.", hits.join(", "))).with(json!({ "allergies": hits })));
        }
        if q
            .opt("SELECT 1 AS x FROM clinical_order WHERE patient_id = $1 AND item_id = $2 AND status IN ('ordered','in_progress')", &p![&id, &item_id])
            .await?
            .is_some()
        {
            return Err(ApiError::conflict("duplicate_order", "This medicine is already prescribed and not yet fully dispensed"));
        }
        let label = format!("{name}{}", item.os("strength").map(|s| format!(" {s}")).unwrap_or_default());
        let no = next_no(&q, &ctx, "RX", "rx").await?;
        let r = q
            .one(
                "INSERT INTO clinical_order (facility_id, order_no, patient_id, visit_id, kind, item_id, name, priority, instructions, dose, dose_unit, route, frequency,
                   duration_days, quantity, allergy_override, ordering_unit, ordered_by)
                 VALUES ($1,$2,$3,$4,'drug',$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17) RETURNING id",
                &p![&ctx.facility_id, &no, &id, vid.clone(), &item_id, &label, &priority, instructions, b.dose, &dose_unit, &route, freq.to_uppercase(),
                    b.duration_days, quantity, override_reason.clone().filter(|_| !hits.is_empty()), unit.clone(), &ctx.user.id],
            )
            .await?;
        (r.s("id"), no, hits)
    } else {
        let code = b.concept_code.clone().unwrap_or_default().trim().to_uppercase();
        let concept = q
            .opt("SELECT code, name, kind, price_paise FROM order_concept WHERE code = $1 AND kind = $2 AND active", &p![&code, &b.kind])
            .await?
            .ok_or_else(|| ApiError::not_found(if b.kind == "lab" { "Lab test" } else { "Imaging study" }))?;
        if q
            .opt("SELECT 1 AS x FROM clinical_order WHERE patient_id = $1 AND concept_code = $2 AND status IN ('ordered','in_progress')", &p![&id, &code])
            .await?
            .is_some()
        {
            return Err(ApiError::conflict("duplicate_order", format!("{} is already ordered and not yet done", concept.s("name"))));
        }
        let no = next_no(&q, &ctx, if b.kind == "lab" { "LAB" } else { "IMG" }, &b.kind).await?;
        let r = q
            .one(
                "INSERT INTO clinical_order (facility_id, order_no, patient_id, visit_id, kind, concept_code, name, priority, instructions, ordering_unit, ordered_by)
                 VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11) RETURNING id",
                &p![&ctx.facility_id, &no, &id, vid.clone(), &b.kind, &code, concept.s("name"), &priority, instructions, unit.clone(), &ctx.user.id],
            )
            .await?;
        let oid = r.s("id");
        add_charge(&q, &ctx, &id, vid.as_deref(), "order", Some(&oid), &concept.s("name"), 1.0, concept.i("price_paise")).await?;
        (oid, no, vec![])
    };
    append_audit(&q, &Audit::new("order.place", "success").by(&ctx).resource("clinical_order", &order_id).details(json!({ "patientId": id, "kind": b.kind }))).await?;
    q.commit().await?;
    Ok(created(json!({ "id": order_id, "orderNo": order_no, "allergyOverridden": warnings })))
}

async fn lock_order(q: &Tx<'_>, ctx: &Ctx, id: &str) -> ApiResult<Value> {
    if !is_uuid(id) {
        return Err(ApiError::not_found("Order"));
    }
    q.opt("SELECT o.*, o.quantity::float AS qty_f, o.dispensed_qty::float AS disp_f FROM clinical_order o WHERE o.id = $1 AND o.facility_id = $2 FOR UPDATE", &p![id, &ctx.facility_id])
        .await?
        .ok_or_else(|| ApiError::not_found("Order"))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReasonIn {
    reason: String,
}

async fn stop(st: &AppState, ctx: &Ctx, id: &str, reason: &str, to: &str) -> ApiResult<Response> {
    let mut errs = vec![];
    check_len(&mut errs, "reason", reason, 3, 200);
    finish_checks("Invalid request", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let o = lock_order(&q, ctx, id).await?;
    if !["ordered", "in_progress"].contains(&o.s("status").as_str()) {
        return Err(ApiError::conflict("order_closed", format!("This order is already {}", o.s("status"))));
    }
    q.exec("UPDATE clinical_order SET status = $2, stop_reason = $3, completed_at = now(), completed_by = $4, version = version + 1 WHERE id = $1", &p![id, to, reason.trim(), &ctx.user.id]).await?;
    if o.s("kind") != "drug" {
        withdraw_charge(&q, id, &format!("order {to}")).await?;
    }
    append_audit(&q, &Audit::new(&format!("order.{to}"), "success").by(ctx).resource("clinical_order", id)).await?;
    q.commit().await?;
    Ok(ok(json!({ "ok": true })))
}

async fn cancel(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<ReasonIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med2a:order.place", res_id("clinical_order", &id)).await?;
    let b = take(body, "Invalid request")?;
    stop(&st, &ctx, &id, &b.reason, "cancelled").await
}

/// The department doing the work cannot do it (e.g. sample rejected, contraindicated scan, medicine unavailable).
async fn decline(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<ReasonIn>, ApiError>) -> ApiResult<Response> {
    let b = take(body, "Invalid request")?;
    let kind = st.db.opt("SELECT kind FROM clinical_order WHERE id = $1 AND facility_id = $2", &p![if is_uuid(&id) { id.as_str() } else { "00000000-0000-0000-0000-000000000000" }, &ctx.facility_id]).await?;
    let perm = match kind.map(|k| k.s("kind")).as_deref() {
        Some("lab") => "Med4a:lab.work",
        Some("imaging") => "Med4b:imaging.work",
        Some(_) => "Adm4d:dispense",
        None => return Err(ApiError::not_found("Order")),
    };
    require_permission(&st.db, &ctx, perm, res_id("clinical_order", &id)).await?;
    stop(&st, &ctx, &id, &b.reason, "declined").await
}

#[derive(Deserialize)]
struct WorkQ {
    status: Option<String>,
}

async fn worklist(st: &AppState, ctx: &Ctx, kind: &str, status: Option<String>) -> ApiResult<Value> {
    let status = status.unwrap_or_else(|| "ordered".into());
    let filter = match status.as_str() {
        "ordered" | "in_progress" => format!("o.status = '{status}'"),
        "completed" => "o.status IN ('completed','declined','cancelled') AND o.completed_at > now() - interval '2 days'".into(),
        _ => return Err(ApiError::bad_request("status: ordered, in_progress or completed")),
    };
    let rows = st
        .db
        .rows(
            &format!(
                r#"SELECT {ORDER_COLS}, p.id AS "patientId", {PATIENT_LABEL} AS "patientLabel", p.uhid, p.sex_admin AS sex, p.age_estimate_years::float AS "ageYears",
                          c.specimen, c.components, c.category,
                          (SELECT v.unit_code FROM patient_visit v WHERE v.patient_id = p.id AND v.status = 'active') AS "unitCode"
                     FROM clinical_order o {ORDER_JOINS} JOIN patient p ON p.id = o.patient_id LEFT JOIN order_concept c ON c.code = o.concept_code
                    WHERE o.facility_id = $1 AND o.kind = $2 AND {filter}
                    ORDER BY CASE o.priority WHEN 'stat' THEN 0 WHEN 'urgent' THEN 1 ELSE 2 END, o.ordered_at LIMIT 300"#
            ),
            &p![&ctx.facility_id, kind],
        )
        .await?;
    let counts = st
        .db
        .one(
            "SELECT count(*) FILTER (WHERE status = 'ordered')::int AS ordered, count(*) FILTER (WHERE status = 'in_progress')::int AS in_progress,
                    count(*) FILTER (WHERE status = 'completed' AND completed_at > now() - interval '1 day')::int AS done_today
               FROM clinical_order WHERE facility_id = $1 AND kind = $2",
            &p![&ctx.facility_id, kind],
        )
        .await?;
    Ok(json!({ "orders": with_results(&st.db, rows).await?, "counts": counts }))
}

async fn lab_worklist(State(st): St, Extension(ctx): Cx, Query(qs): Query<WorkQ>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med4a:lab.work", res("clinical_order")).await?;
    Ok(ok(worklist(&st, &ctx, "lab", qs.status).await?))
}

async fn imaging_worklist(State(st): St, Extension(ctx): Cx, Query(qs): Query<WorkQ>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med4b:imaging.work", res("clinical_order")).await?;
    Ok(ok(worklist(&st, &ctx, "imaging", qs.status).await?))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CollectIn {
    #[serde(default)]
    sample_no: Option<String>,
}

async fn collect(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<CollectIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med4a:lab.work", res_id("clinical_order", &id)).await?;
    let b = take(body, "Invalid request")?;
    let mut errs = vec![];
    let given = opt_text(&mut errs, "sampleNo", &b.sample_no, 30);
    finish_checks("Invalid request", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let o = lock_order(&q, &ctx, &id).await?;
    if o.s("kind") != "lab" || o.s("status") != "ordered" {
        return Err(ApiError::conflict("not_waiting", "This test is not waiting for a sample"));
    }
    let sample = match given {
        Some(s) => s.to_uppercase(),
        None => {
            let now = now_iso();
            format!("S{}{}{}-{:04}", &now[2..4], &now[5..7], &now[8..10], next_seq(&q, &ctx.facility_id, &format!("sample-{}", &now[..10])).await?)
        }
    };
    q.exec(
        "UPDATE clinical_order SET status = 'in_progress', sample_no = $2, collected_at = now(), collected_by = $3, version = version + 1 WHERE id = $1",
        &p![&id, &sample, &ctx.user.id],
    )
    .await?;
    append_audit(&q, &Audit::new("lab.collect", "success").by(&ctx).resource("clinical_order", &id)).await?;
    q.commit().await?;
    Ok(ok(json!({ "sampleNo": sample })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ResultsIn {
    values: Vec<ValueIn>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ValueIn {
    code: String,
    value: String,
}

fn range_text(c: &Value) -> Option<String> {
    match (c["low"].as_f64(), c["high"].as_f64()) {
        (Some(l), Some(h)) => Some(format!("{l}–{h}")),
        (Some(l), None) => Some(format!("> {l}")),
        (None, Some(h)) => Some(format!("< {h}")),
        _ => None,
    }
}

async fn results(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<ResultsIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med4a:lab.work", res_id("clinical_order", &id)).await?;
    let b = take(body, "Invalid results")?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let o = lock_order(&q, &ctx, &id).await?;
    if o.s("kind") != "lab" {
        return Err(ApiError::not_found("Lab order"));
    }
    if o.s("status") != "in_progress" {
        return Err(ApiError::conflict("not_collected", if o.s("status") == "ordered" { "Collect the sample first" } else { "Results are already entered" }));
    }
    let concept = q.one("SELECT components FROM order_concept WHERE code = $1", &p![o.s("concept_code")]).await?;
    let comps = concept["components"].as_array().cloned().unwrap_or_default();
    let mut errs = vec![];
    let mut rows = vec![];
    for comp in &comps {
        let code = comp["code"].as_str().unwrap_or("");
        let Some(v) = b.values.iter().find(|v| v.code == code) else {
            errs.push(format!("{}: missing", comp["name"].as_str().unwrap_or(code)));
            continue;
        };
        let raw = v.value.trim();
        if raw.is_empty() {
            errs.push(format!("{}: missing", comp["name"].as_str().unwrap_or(code)));
            continue;
        }
        if comp["type"].as_str() == Some("text") {
            if raw.chars().count() > 200 {
                errs.push(format!("{code}: too long"));
            }
            let abnormal = comp["normal"].as_str().is_some_and(|n| !raw.eq_ignore_ascii_case(n));
            rows.push((comp.clone(), None, Some(raw.to_string()), if abnormal { "abnormal" } else { "normal" }));
        } else {
            match raw.parse::<f64>() {
                Ok(x) if x.is_finite() && x >= 0.0 && x < 1e9 => {
                    let f = lab_flag(x, comp["low"].as_f64(), comp["high"].as_f64(), comp["critLow"].as_f64(), comp["critHigh"].as_f64());
                    rows.push((comp.clone(), Some(x), None, f));
                }
                _ => errs.push(format!("{}: must be a number", comp["name"].as_str().unwrap_or(code))),
            }
        }
    }
    for v in &b.values {
        if !comps.iter().any(|c| c["code"].as_str() == Some(v.code.as_str())) {
            errs.push(format!("{}: not part of this test", v.code));
        }
    }
    finish_checks("Invalid results", errs)?;
    let mut critical = vec![];
    let mut out = vec![];
    for (comp, num, text, flag) in rows {
        let name = comp["name"].as_str().unwrap_or("").to_string();
        let unit = comp["unit"].as_str().map(String::from);
        q.exec(
            "INSERT INTO lab_result (order_id, component_code, component_name, value_num, value_text, unit, ref_range, flag, entered_by) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)",
            &p![&id, comp["code"].as_str().unwrap_or(""), &name, num, text.clone(), unit.clone(), range_text(&comp), flag, &ctx.user.id],
        )
        .await?;
        if flag.starts_with("critical") {
            critical.push(format!("{name} {}{}", num.map(|n| n.to_string()).or(text.clone()).unwrap_or_default(), unit.map(|u| format!(" {u}")).unwrap_or_default()));
        }
        out.push(json!({ "code": comp["code"], "name": name, "flag": flag }));
    }
    q.exec("UPDATE clinical_order SET status = 'completed', completed_at = now(), completed_by = $2, version = version + 1 WHERE id = $1", &p![&id, &ctx.user.id]).await?;
    // A critical value is called through: an urgent to-do for the section that ordered it.
    if !critical.is_empty() {
        q.exec(
            "INSERT INTO clinical_task (facility_id, patient_id, title, unit_code, priority, source, created_by) VALUES ($1,$2,$3,$4,'urgent','critical_result',$5)",
            &p![&ctx.facility_id, o.s("patient_id"), format!("Critical result ({}): {} — inform the doctor now", o.s("order_no"), critical.join(", ")),
                o.os("ordering_unit"), &ctx.user.id],
        )
        .await?;
    }
    append_audit(&q, &Audit::new("lab.result", "success").by(&ctx).resource("clinical_order", &id).details(json!({ "critical": !critical.is_empty() }))).await?;
    q.commit().await?;
    Ok(ok(json!({ "results": out, "critical": critical })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ScheduleIn {
    at: String,
}

async fn schedule(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<ScheduleIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med4b:imaging.work", res_id("clinical_order", &id)).await?;
    let b = take(body, "Invalid time")?;
    let t = parse_time(&b.at).ok_or_else(|| ApiError::bad_request("at: not a valid time"))?;
    if t < chrono::Utc::now() - chrono::Duration::hours(1) || t > chrono::Utc::now() + chrono::Duration::days(60) {
        return Err(ApiError::bad_request("at: within the next 60 days"));
    }
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let o = lock_order(&q, &ctx, &id).await?;
    if o.s("kind") != "imaging" || !["ordered", "in_progress"].contains(&o.s("status").as_str()) {
        return Err(ApiError::conflict("not_waiting", "This study is not waiting"));
    }
    q.exec("UPDATE clinical_order SET status = 'in_progress', scheduled_at = $2, version = version + 1 WHERE id = $1", &p![&id, crate::platform::audit::iso_ms(t)]).await?;
    append_audit(&q, &Audit::new("imaging.schedule", "success").by(&ctx).resource("clinical_order", &id)).await?;
    q.commit().await?;
    Ok(ok(json!({ "ok": true })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReportIn {
    findings: String,
    impression: String,
    #[serde(default)]
    image_url: Option<String>,
}

async fn report(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<ReportIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med4b:imaging.work", res_id("clinical_order", &id)).await?;
    let b = take(body, "Invalid report")?;
    let mut errs = vec![];
    check_len(&mut errs, "findings", &b.findings, 5, 4000);
    check_len(&mut errs, "impression", &b.impression, 3, 1000);
    let url = opt_text(&mut errs, "imageUrl", &b.image_url, 500);
    if url.as_deref().is_some_and(|u| !(u.starts_with("https://") || u.starts_with("http://"))) {
        errs.push("imageUrl: must be a web link (PACS / DICOM viewer)".into());
    }
    finish_checks("Invalid report", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let o = lock_order(&q, &ctx, &id).await?;
    if o.s("kind") != "imaging" || !["ordered", "in_progress"].contains(&o.s("status").as_str()) {
        return Err(ApiError::conflict("not_waiting", "This study is not waiting for a report"));
    }
    q.exec("INSERT INTO imaging_report (order_id, findings, impression, image_url, reported_by) VALUES ($1,$2,$3,$4,$5)", &p![&id, b.findings.trim(), b.impression.trim(), url, &ctx.user.id])
        .await?;
    q.exec("UPDATE clinical_order SET status = 'completed', completed_at = now(), completed_by = $2, version = version + 1 WHERE id = $1", &p![&id, &ctx.user.id]).await?;
    append_audit(&q, &Audit::new("imaging.report", "success").by(&ctx).resource("clinical_order", &id)).await?;
    q.commit().await?;
    Ok(ok(json!({ "ok": true })))
}

async fn pharmacy_queue(State(st): St, Extension(ctx): Cx, Query(qs): Query<WorkQ>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm4d:dispense", res("clinical_order")).await?;
    let mut v = worklist(&st, &ctx, "drug", qs.status.map(|s| if s == "waiting" { "ordered".into() } else { s })).await?;
    // Stock on hand and allergies for each prescription, so the pharmacist sees them before dispensing.
    let mut orders = v["orders"].as_array().cloned().unwrap_or_default();
    for o in orders.iter_mut() {
        let on_hand = st
            .db
            .one(
                "SELECT COALESCE(sum(qty), 0)::float AS n FROM stock_batch WHERE item_id = $1 AND (expiry_date IS NULL OR expiry_date >= current_date)",
                &p![o.s("itemId")],
            )
            .await?;
        o["onHand"] = json!(on_hand.f("n").unwrap_or(0.0));
        let allergies = st.db.rows("SELECT allergen FROM allergy WHERE patient_id = $1 AND status = 'active'", &p![o.s("patientId")]).await?;
        o["allergies"] = json!(allergies.iter().map(|a| a.s("allergen")).collect::<Vec<_>>());
    }
    v["orders"] = json!(orders);
    Ok(ok(v))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DispenseIn {
    quantity: f64,
}

async fn dispense(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<DispenseIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm4d:dispense", res_id("clinical_order", &id)).await?;
    let b = take(body, "Invalid quantity")?;
    let mut errs = vec![];
    check_num(&mut errs, "quantity", Some(b.quantity), 0.01, 100_000.0);
    finish_checks("Invalid quantity", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let o = lock_order(&q, &ctx, &id).await?;
    if o.s("kind") != "drug" || !["ordered", "in_progress"].contains(&o.s("status").as_str()) {
        return Err(ApiError::conflict("not_waiting", "This prescription is not waiting to be dispensed"));
    }
    let left = o.f("qty_f").unwrap_or(0.0) - o.f("disp_f").unwrap_or(0.0);
    if b.quantity > left + 1e-9 {
        return Err(ApiError::bad_request(format!("Only {left} left to dispense on this prescription")));
    }
    let item_id = o.s("item_id");
    let batches = crate::modules::stock::take_fefo(&q, &ctx, &item_id, b.quantity, "dispense", None, Some(&id), None).await?;
    let done = b.quantity + 1e-9 >= left;
    q.exec(
        "UPDATE clinical_order SET dispensed_qty = dispensed_qty + $2, status = $3, completed_at = CASE WHEN $3 = 'completed' THEN now() ELSE completed_at END,
           completed_by = CASE WHEN $3 = 'completed' THEN $4::uuid ELSE completed_by END, version = version + 1 WHERE id = $1",
        &p![&id, b.quantity, if done { "completed" } else { "in_progress" }, &ctx.user.id],
    )
    .await?;
    let price = q.one("SELECT COALESCE(price_paise, 0) AS p FROM item WHERE id = $1", &p![&item_id]).await?.i("p");
    add_charge(&q, &ctx, &o.s("patient_id"), o.os("visit_id").as_deref(), "dispense", Some(&id), &o.s("name"), b.quantity, price).await?;
    append_audit(&q, &Audit::new("pharmacy.dispense", "success").by(&ctx).resource("clinical_order", &id).details(json!({ "qty": b.quantity }))).await?;
    q.commit().await?;
    Ok(ok(json!({ "batches": batches, "completed": done, "remaining": (left - b.quantity).max(0.0) })))
}
