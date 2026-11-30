//! Reports (features modelled on OpenMRS reporting, report builder and cohort builder): hospital figures for
//! a date range, "find patients who…" (savable as a patient list), and the monthly figures in DHIS2 form
//! (dataValueSet JSON, as India's HMIS uses DHIS2).
use crate::app::{AppState, Body_, Cx, St, ok, take};
use crate::db::RowExt;
use crate::error::{ApiError, ApiResult};
use crate::modules::ed_common::*;
use crate::p;
use crate::platform::audit::{Audit, audit_standalone};
use crate::platform::authz::{require_permission, res};
use axum::extract::Query;
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Extension, Router, extract::State};
use serde::Deserialize;
use serde_json::{Value, json};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/v1/reports/summary", get(summary))
        .route("/v1/reports/cohort", post(cohort))
        .route("/v1/reports/monthly", get(monthly))
}

#[derive(Deserialize)]
struct RangeQ {
    from: Option<String>,
    to: Option<String>,
}

/// [from, to) as UTC instants for India-time dates (inclusive `to` date). Default: the last 30 days.
fn range(from: Option<String>, to: Option<String>) -> ApiResult<(String, String, String, String)> {
    let today = (chrono::Utc::now() + chrono::Duration::minutes(330)).date_naive();
    let parse = |s: Option<String>, d: chrono::NaiveDate| -> ApiResult<chrono::NaiveDate> {
        match s.filter(|x| !x.is_empty()) {
            Some(x) => chrono::NaiveDate::parse_from_str(&x, "%Y-%m-%d").map_err(|_| ApiError::bad_request("Dates: use YYYY-MM-DD")),
            None => Ok(d),
        }
    };
    let t = parse(to, today)?;
    let f = parse(from, t - chrono::Duration::days(29))?;
    if f > t || (t - f).num_days() > 366 {
        return Err(ApiError::bad_request("The range must be 1–366 days, from before to"));
    }
    let start = f.and_hms_opt(0, 0, 0).unwrap().and_utc() - chrono::Duration::minutes(330);
    let end = (t + chrono::Duration::days(1)).and_hms_opt(0, 0, 0).unwrap().and_utc() - chrono::Duration::minutes(330);
    Ok((crate::platform::audit::iso_ms(start), crate::platform::audit::iso_ms(end), f.to_string(), t.to_string()))
}

async fn summary(State(st): St, Extension(ctx): Cx, Query(qs): Query<RangeQ>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm3d:report.view", res("report")).await?;
    let (a, b, f, t) = range(qs.from, qs.to)?;
    let db = &st.db;
    let fac = &ctx.facility_id;
    let params = p![fac, &a, &b];
    let q = |sql: &'static str| {
        let params = params.clone();
        async move { db.rows(sql, &params).await }
    };
    let arrivals = q(r#"SELECT m.to_unit AS label, count(*)::int AS value FROM patient_visit_move m JOIN patient_visit v ON v.id = m.visit_id
                         WHERE v.facility_id = $1 AND m.at >= $2 AND m.at < $3 GROUP BY m.to_unit ORDER BY value DESC"#).await?;
    let totals = db
        .one(
            r#"SELECT
                 (SELECT count(*) FROM patient p WHERE p.registered_facility_id = $1 AND p.created_at >= $2 AND p.created_at < $3)::int AS "newPatients",
                 (SELECT count(*) FROM patient_visit v WHERE v.facility_id = $1 AND v.arrived_at >= $2 AND v.arrived_at < $3)::int AS visits,
                 (SELECT count(*) FROM patient_visit v WHERE v.facility_id = $1 AND v.closed_at >= $2 AND v.closed_at < $3)::int AS discharges,
                 (SELECT count(*) FROM ed_episode e WHERE e.facility_id = $1 AND e.arrival_at >= $2 AND e.arrival_at < $3)::int AS "edEpisodes",
                 (SELECT count(*) FROM ed_episode e WHERE e.facility_id = $1 AND e.mlc AND e.arrival_at >= $2 AND e.arrival_at < $3)::int AS mlc,
                 (SELECT count(*) FROM clinical_order o WHERE o.facility_id = $1 AND o.kind = 'lab' AND o.completed_at >= $2 AND o.completed_at < $3 AND o.status = 'completed')::int AS "labDone",
                 (SELECT count(DISTINCT r.order_id) FROM lab_result r JOIN clinical_order o ON o.id = r.order_id WHERE o.facility_id = $1 AND r.flag LIKE 'critical%' AND r.entered_at >= $2 AND r.entered_at < $3)::int AS "criticalResults",
                 (SELECT count(*) FROM clinical_order o WHERE o.facility_id = $1 AND o.kind = 'imaging' AND o.completed_at >= $2 AND o.completed_at < $3 AND o.status = 'completed')::int AS "imagingDone",
                 (SELECT count(*) FROM clinical_order o WHERE o.facility_id = $1 AND o.kind = 'drug' AND o.ordered_at >= $2 AND o.ordered_at < $3)::int AS prescriptions,
                 (SELECT count(*) FROM surgery s WHERE s.facility_id = $1 AND s.status = 'done' AND s.ended_at >= $2 AND s.ended_at < $3)::int AS operations,
                 (SELECT COALESCE(sum(round(l.qty * l.unit_paise)) - sum(l.discount_paise), 0)::bigint FROM bill_line l JOIN bill b ON b.id = l.bill_id
                   WHERE b.facility_id = $1 AND l.removed_at IS NULL AND b.status <> 'void' AND l.added_at >= $2 AND l.added_at < $3) AS "billedPaise",
                 (SELECT COALESCE(sum(y.amount_paise), 0)::bigint FROM payment y JOIN bill b ON b.id = y.bill_id WHERE b.facility_id = $1 AND y.taken_at >= $2 AND y.taken_at < $3) AS "collectedPaise",
                 (SELECT count(*) FROM adverse_reaction r WHERE r.facility_id = $1 AND r.reported_at >= $2 AND r.reported_at < $3)::int AS "drugReactions""#,
            &p![fac, &a, &b],
        )
        .await?;
    let triage = q(r#"SELECT COALESCE(e.triage_category, 'not triaged') AS label, count(*)::int AS value FROM ed_episode e
                       WHERE e.facility_id = $1 AND e.arrival_at >= $2 AND e.arrival_at < $3 GROUP BY 1 ORDER BY 1"#).await?;
    let lab = q(r#"SELECT o.name AS label, count(*)::int AS value FROM clinical_order o WHERE o.facility_id = $1 AND o.kind = 'lab' AND o.status = 'completed'
                    AND o.completed_at >= $2 AND o.completed_at < $3 GROUP BY o.name ORDER BY value DESC LIMIT 15"#).await?;
    let drugs = q(r#"SELECT o.name AS label, (-sum(x.qty))::float AS value FROM stock_txn x JOIN clinical_order o ON o.id = x.order_id
                      WHERE x.facility_id = $1 AND x.kind = 'dispense' AND x.at >= $2 AND x.at < $3 GROUP BY o.name ORDER BY value DESC LIMIT 15"#).await?;
    let payments = q(r#"SELECT y.mode AS label, sum(y.amount_paise)::bigint AS value FROM payment y JOIN bill b ON b.id = y.bill_id
                         WHERE b.facility_id = $1 AND y.taken_at >= $2 AND y.taken_at < $3 GROUP BY y.mode ORDER BY 1"#).await?;
    let appts = db
        .rows(
            &format!(
                r#"SELECT {} AS label, count(*)::int AS value FROM appointment a WHERE a.facility_id = $1 AND a.starts_at >= $2 AND a.starts_at < $3 GROUP BY 1 ORDER BY 1"#,
                crate::modules::appointments::SHOWN_STATUS
            ),
            &p![fac, &a, &b],
        )
        .await?;
    let beds = db
        .rows(
            r#"SELECT b.unit_code AS label, count(*)::int AS total,
                      count(*) FILTER (WHERE EXISTS (SELECT 1 FROM bed_assignment x WHERE x.bed_id = b.id AND x.released_at IS NULL))::int AS occupied
                 FROM bed b WHERE b.facility_id = $1 AND b.active GROUP BY b.unit_code ORDER BY 1"#,
            &p![fac],
        )
        .await?;
    audit_standalone(db, &Audit::new("report.summary", "success").by(&ctx).resource_type("report")).await?;
    Ok(ok(json!({
        "from": f, "to": t, "totals": totals, "arrivalsBySection": arrivals, "triage": triage, "labTests": lab, "dispensed": drugs,
        "paymentsByMode": payments, "appointments": appts, "beds": beds,
    })))
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CohortIn {
    #[serde(default)]
    sex: Option<String>,
    #[serde(default)]
    age_min: Option<f64>,
    #[serde(default)]
    age_max: Option<f64>,
    /// Active problem whose name contains this text.
    #[serde(default)]
    condition: Option<String>,
    /// Lab test (code) with a result outside its normal range.
    #[serde(default)]
    abnormal_test: Option<String>,
    /// Seen in this section (in the date range).
    #[serde(default)]
    unit: Option<String>,
    #[serde(default)]
    from: Option<String>,
    #[serde(default)]
    to: Option<String>,
    #[serde(default)]
    has_allergy: bool,
    #[serde(default)]
    in_hospital: bool,
    /// Save the result as a patient list with this name.
    #[serde(default)]
    save_as: Option<String>,
}

/// Find patients who match every criterion given.
async fn cohort(State(st): St, Extension(ctx): Cx, body: Result<Body_<CohortIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm3d:report.view", res("report")).await?;
    let b = take(body, "Invalid search")?;
    let mut errs = vec![];
    if let Some(s) = &b.sex {
        if !s.is_empty() {
            check_enum(&mut errs, "sex", s, &["male", "female", "other", "unknown"]);
        }
    }
    check_num(&mut errs, "ageMin", b.age_min, 0.0, 130.0);
    check_num(&mut errs, "ageMax", b.age_max, 0.0, 130.0);
    finish_checks("Invalid search", errs)?;
    let (a, z, _, _) = range(b.from.clone(), b.to.clone())?;
    let cond = b.condition.as_ref().map(|c| c.trim()).filter(|c| c.len() >= 2).map(|c| format!("%{}%", c.replace('%', "\\%").replace('_', "\\_")));
    let rows = st
        .db
        .rows(
            &format!(
                r#"SELECT p.id, p.uhid, {PATIENT_LABEL} AS label, p.sex_admin AS sex, p.age_estimate_years::float AS "ageYears", p.age_is_estimate AS "ageIsEstimate",
                          p.phone, (SELECT v.unit_code FROM patient_visit v WHERE v.patient_id = p.id AND v.status = 'active') AS "unitCode"
                     FROM patient p
                    WHERE p.org_id = $1
                      AND ($2::text IS NULL OR $2 = '' OR p.sex_admin = $2)
                      AND ($3::float IS NULL OR p.age_estimate_years >= $3::float)
                      AND ($4::float IS NULL OR p.age_estimate_years <= $4::float)
                      AND ($5::text IS NULL OR EXISTS (SELECT 1 FROM condition c WHERE c.patient_id = p.id AND c.status = 'active' AND c.name ILIKE $5))
                      AND ($6::text IS NULL OR $6 = '' OR EXISTS (SELECT 1 FROM lab_result r JOIN clinical_order o ON o.id = r.order_id
                             WHERE o.patient_id = p.id AND o.concept_code = $6 AND r.flag <> 'normal' AND r.entered_at >= $8 AND r.entered_at < $9))
                      AND ($7::text IS NULL OR $7 = '' OR EXISTS (SELECT 1 FROM patient_visit_move m JOIN patient_visit v ON v.id = m.visit_id
                             WHERE v.patient_id = p.id AND v.facility_id = $10 AND m.to_unit = $7 AND m.at >= $8 AND m.at < $9))
                      AND (NOT $11::boolean OR EXISTS (SELECT 1 FROM allergy al WHERE al.patient_id = p.id AND al.status = 'active'))
                      AND (NOT $12::boolean OR EXISTS (SELECT 1 FROM patient_visit v WHERE v.patient_id = p.id AND v.facility_id = $10 AND v.status = 'active'))
                    ORDER BY label LIMIT 500"#
            ),
            &p![&ctx.org_id, b.sex.clone(), b.age_min, b.age_max, cond, b.abnormal_test.clone().map(|t| t.to_uppercase()), b.unit.clone(), &a, &z,
                &ctx.facility_id, b.has_allergy, b.in_hospital],
        )
        .await?;
    let mut saved = Value::Null;
    if let Some(name) = b.save_as.as_ref().map(|n| n.trim().to_string()).filter(|n| !n.is_empty()) {
        let mut errs = vec![];
        check_len(&mut errs, "saveAs", &name, 2, 80);
        finish_checks("Invalid list name", errs)?;
        let mut c = st.db.conn().await?;
        let q = c.begin().await?;
        let l = q
            .one(
                "INSERT INTO patient_list (facility_id, name, description, owner_id) VALUES ($1,$2,'Saved from Reports → Find patients',$3) RETURNING id",
                &p![&ctx.facility_id, &name, &ctx.user.id],
            )
            .await
            .map_err(|e| if e.is_unique_violation() { ApiError::conflict("duplicate_list", "A list with that name already exists") } else { e })?;
        for r in &rows {
            q.exec("INSERT INTO patient_list_member (list_id, patient_id, added_by) VALUES ($1,$2,$3)", &p![l.s("id"), r.s("id"), &ctx.user.id]).await?;
        }
        q.commit().await?;
        saved = json!({ "id": l.s("id"), "name": name });
    }
    audit_standalone(&st.db, &Audit::new("report.cohort", "success").by(&ctx).resource_type("report").details(json!({ "results": rows.len() }))).await?;
    Ok(ok(json!({ "patients": rows, "savedList": saved })))
}

#[derive(Deserialize)]
struct MonthQ {
    month: Option<String>,
}

/// Monthly figures as a DHIS2 dataValueSet (period YYYYMM, orgUnit = facility code).
async fn monthly(State(st): St, Extension(ctx): Cx, Query(qs): Query<MonthQ>) -> ApiResult<Response> {
    if !ctx.has("Adm3b:fhir.export") {
        require_permission(&st.db, &ctx, "Adm3d:report.view", res("report")).await?;
    }
    let today = (chrono::Utc::now() + chrono::Duration::minutes(330)).date_naive();
    let first = match qs.month.filter(|m| !m.is_empty()) {
        Some(m) => chrono::NaiveDate::parse_from_str(&format!("{m}-01"), "%Y-%m-%d").map_err(|_| ApiError::bad_request("month: use YYYY-MM"))?,
        None => chrono::NaiveDate::parse_from_str(&today.format("%Y-%m-01").to_string(), "%Y-%m-%d").unwrap(),
    };
    let next = first.checked_add_months(chrono::Months::new(1)).unwrap();
    let last = next - chrono::Duration::days(1);
    let (a, b, _, _) = range(Some(first.to_string()), Some(last.to_string()))?;
    let fac = &ctx.facility_id;
    let n = |sql: String| {
        let (a, b) = (a.clone(), b.clone());
        let db = st.db.clone();
        let fac = fac.clone();
        async move { db.one(&sql, &p![&fac, &a, &b]).await.map(|r| r.i("n")) }
    };
    let opd = n("SELECT count(*)::int AS n FROM patient_visit_move m JOIN patient_visit v ON v.id = m.visit_id WHERE v.facility_id = $1 AND m.to_unit LIKE 'Med2%' AND m.at >= $2 AND m.at < $3".into()).await?;
    let ipd = n("SELECT count(*)::int AS n FROM bed_assignment x JOIN bed bd ON bd.id = x.bed_id WHERE bd.facility_id = $1 AND x.assigned_at >= $2 AND x.assigned_at < $3".into()).await?;
    let ed = n("SELECT count(*)::int AS n FROM ed_episode e WHERE e.facility_id = $1 AND e.arrival_at >= $2 AND e.arrival_at < $3".into()).await?;
    let mlc = n("SELECT count(*)::int AS n FROM ed_episode e WHERE e.facility_id = $1 AND e.mlc AND e.arrival_at >= $2 AND e.arrival_at < $3".into()).await?;
    let lab = n("SELECT count(*)::int AS n FROM clinical_order o WHERE o.facility_id = $1 AND o.kind = 'lab' AND o.status = 'completed' AND o.completed_at >= $2 AND o.completed_at < $3".into()).await?;
    let img = n("SELECT count(*)::int AS n FROM clinical_order o WHERE o.facility_id = $1 AND o.kind = 'imaging' AND o.status = 'completed' AND o.completed_at >= $2 AND o.completed_at < $3".into()).await?;
    let ops = n("SELECT count(*)::int AS n FROM surgery s WHERE s.facility_id = $1 AND s.status = 'done' AND s.ended_at >= $2 AND s.ended_at < $3".into()).await?;
    let deaths = n("SELECT count(*)::int AS n FROM ed_episode e WHERE e.facility_id = $1 AND e.disposition = 'death' AND e.arrival_at >= $2 AND e.arrival_at < $3".into()).await.unwrap_or(0);
    let vacc = n("SELECT count(*)::int AS n FROM immunization i JOIN patient p ON p.id = i.patient_id WHERE p.registered_facility_id = $1 AND i.recorded_at >= $2 AND i.recorded_at < $3".into()).await?;
    let fcode: String = ctx.facility_code.clone();
    let rows: Vec<(&str, &str, i64)> = vec![
        ("MOHAN_OPD_ATTENDANCE", "Outpatient attendances", opd),
        ("MOHAN_IPD_ADMISSIONS", "Inpatient admissions (bed assigned)", ipd),
        ("MOHAN_ED_ATTENDANCE", "Emergency attendances", ed),
        ("MOHAN_MLC_CASES", "Medico-legal cases", mlc),
        ("MOHAN_ED_DEATHS", "Deaths in emergency", deaths),
        ("MOHAN_LAB_TESTS", "Lab tests done", lab),
        ("MOHAN_IMAGING", "Imaging studies done", img),
        ("MOHAN_SURGERIES", "Operations done", ops),
        ("MOHAN_VACCINATIONS", "Vaccine doses recorded", vacc),
    ];
    let period = first.format("%Y%m").to_string();
    audit_standalone(&st.db, &Audit::new("report.monthly", "success").by(&ctx).resource_type("report").details(json!({ "period": period }))).await?;
    Ok(ok(json!({
        "dataSet": "MOHAN_MONTHLY", "period": period, "orgUnit": fcode, "completeDate": today.to_string(),
        "dataValues": rows.iter().map(|(code, _, v)| json!({ "dataElement": code, "period": period, "orgUnit": fcode, "value": v.to_string() })).collect::<Vec<_>>(),
        "labels": rows.iter().map(|(code, label, v)| json!({ "dataElement": code, "label": label, "value": v })).collect::<Vec<_>>(),
    })))
}
