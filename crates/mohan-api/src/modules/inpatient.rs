//! The discharge summary and the nursing chart of an admitted patient.
//!
//! Discharge summary: one per visit. Opening it gathers what is already known (dates, ward and bed, problems,
//! allergies, operations, test results, the last prescription), so the doctor writes only the story of the stay.
//! A nurse or doctor may draft; a doctor finalises, which gives it a number and locks it. A doctor can reopen it
//! with a reason.
//!
//! Nursing chart: each dose of a medicine given, held or refused, and every amount of fluid taken in or passed
//! out, with totals by day. Mistakes are struck out with a reason, never erased.
use crate::app::{AppState, Body_, Cx, St, created, ok, take};
use crate::db::RowExt;
use crate::error::{ApiError, ApiResult};
use crate::modules::chart::{chart_read, chart_write, opt_text};
use crate::modules::ed_common::*;
use crate::p;
use crate::platform::audit::{Audit, append_audit};
use crate::platform::authz::{require_permission, res_id};
use crate::platform::context::Ctx;
use axum::extract::{Extension, Path, State};
use axum::response::Response;
use axum::routing::{get, post};
use axum::Router;
use mohan_core::rx::{Med, dose_line, med_label};
use serde::Deserialize;
use serde_json::{Value, json};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/v1/visits/{id}/discharge-summary", get(summary_read).post(summary_save))
        .route("/v1/visits/{id}/discharge-summary/reopen", post(summary_reopen))
        .route("/v1/visits/{id}/nursing", get(nursing))
        .route("/v1/visits/{id}/medicines-given", post(give))
        .route("/v1/visits/{id}/intake-output", post(fluid))
        .route("/v1/nursing/{what}/{id}/strike", post(strike))
}

pub const OUTCOMES: &[(&str, &str)] = &[
    ("discharged", "Discharged"),
    ("against_advice", "Left against advice"),
    ("referred", "Referred elsewhere"),
    ("died", "Died"),
    ("absconded", "Left without telling"),
];
pub const INTAKE: &[&str] = &["Oral", "IV fluid", "Tube feed", "Blood", "Other"];
pub const OUTPUT: &[&str] = &["Urine", "Vomit", "Drain", "Stool", "Blood loss", "Other"];

/// The visit (in this hospital) or 404.
async fn visit(st: &AppState, ctx: &Ctx, id: &str) -> ApiResult<Value> {
    if !is_uuid(id) {
        return Err(ApiError::not_found("Visit"));
    }
    st.db
        .opt(
            r#"SELECT v.id, v.patient_id AS "patientId", v.unit_code AS "unitCode", v.reason, v.arrived_at AS "arrivedAt", v.status, v.closed_at AS "closedAt",
                      v.close_reason AS "closeReason", (SELECT b.label FROM bed_assignment ba JOIN bed b ON b.id = ba.bed_id WHERE ba.visit_id = v.id ORDER BY ba.assigned_at DESC LIMIT 1) AS bed
                 FROM patient_visit v WHERE v.id = $1 AND v.facility_id = $2"#,
            &p![id, &ctx.facility_id],
        )
        .await?
        .ok_or_else(|| ApiError::not_found("Visit"))
}

fn day(iso: &str) -> String {
    parse_time(iso).map(|t| (t + chrono::Duration::minutes(330)).format("%d %b %Y").to_string()).unwrap_or_default()
}

fn meds_of(rx: &Value) -> Vec<Med> {
    serde_json::from_value::<Vec<Med>>(rx["meds"].clone()).unwrap_or_default().into_iter().filter(|m| !m.is_blank()).collect()
}

// ---------------- discharge summary ----------------

const SUMMARY_COLS: &str = r#"s.id, s.summary_no AS "number", s.outcome, s.diagnosis, s.course, s.procedures, s.results, s.condition_end AS "conditionEnd", s.medicines, s.advice,
    s.follow_up AS "followUp", s.status, s.written_at AS "writtenAt", w.display_name AS "writtenBy", s.finalised_at AS "finalisedAt", f.display_name AS "finalisedBy",
    s.amend_reason AS "amendReason", s.version"#;

/// What the hospital already knows about the stay, as text the doctor can keep or change.
async fn gathered(st: &AppState, v: &Value) -> ApiResult<Value> {
    let (vid, pid) = (v.s("id"), v.s("patientId"));
    let problems = st.db.rows("SELECT name, icd_code FROM condition WHERE patient_id = $1 AND status = 'active' ORDER BY recorded_at", &p![&pid]).await?;
    let rx = st
        .db
        .opt(
            "SELECT r.diagnosis, r.meds, r.advice, r.follow_up, u.display_name AS doctor FROM prescription r JOIN app_user u ON u.id = r.doctor_id
              WHERE r.visit_id = $1 AND r.status = 'issued' ORDER BY r.issued_at DESC LIMIT 1",
            &p![&vid],
        )
        .await?;
    let mut diagnosis: Vec<String> = problems.iter().map(|c| match c.os("icd_code") { Some(code) => format!("{} ({code})", c.s("name")), None => c.s("name") }).collect();
    if let Some(d) = rx.as_ref().and_then(|r| r.os("diagnosis")).filter(|d| !d.trim().is_empty()) {
        if !diagnosis.iter().any(|x| x.eq_ignore_ascii_case(d.trim())) {
            diagnosis.push(d.trim().to_string());
        }
    }
    let allergies: Vec<String> = st
        .db
        .rows("SELECT allergen, reaction FROM allergy WHERE patient_id = $1 AND status = 'active' ORDER BY recorded_at", &p![&pid])
        .await?
        .iter()
        .map(|a| match a.os("reaction") { Some(r) if !r.is_empty() => format!("{} ({r})", a.s("allergen")), _ => a.s("allergen") })
        .collect();
    let ops: Vec<String> = st
        .db
        .rows(
            "SELECT procedure_name, surgeon, anaesthesia, COALESCE(started_at, starts_at) AS at FROM surgery
              WHERE patient_id = $1 AND status = 'done' AND COALESCE(started_at, starts_at) >= $2::timestamptz - interval '1 day' ORDER BY 4",
            &p![&pid, v.s("arrivedAt")],
        )
        .await?
        .iter()
        .map(|o| format!("{} on {} by {} ({} anaesthesia)", o.s("procedure_name"), day(&o.s("at")), o.s("surgeon"), o.s("anaesthesia")))
        .collect();
    // Test results of the stay: abnormal values by name; a test with nothing abnormal is one short line.
    let orders = st
        .db
        .rows(
            "SELECT o.id, o.kind, o.name, o.completed_at FROM clinical_order o
              WHERE o.patient_id = $1 AND o.kind IN ('lab','imaging') AND o.status = 'completed' AND (o.visit_id = $2 OR o.ordered_at >= $3::timestamptz) ORDER BY o.completed_at",
            &p![&pid, &vid, v.s("arrivedAt")],
        )
        .await?;
    let mut results = vec![];
    for o in &orders {
        let when = o.os("completed_at").map(|t| day(&t)).unwrap_or_default();
        if o.s("kind") == "imaging" {
            if let Some(r) = st.db.opt("SELECT impression FROM imaging_report WHERE order_id = $1", &p![o.s("id")]).await? {
                results.push(format!("{} ({when}): {}", o.s("name"), r.s("impression")));
            }
            continue;
        }
        let vals = st
            .db
            .rows("SELECT component_name, value_num::float AS n, value_text, unit, flag FROM lab_result WHERE order_id = $1 ORDER BY entered_at", &p![o.s("id")])
            .await?;
        let show = |r: &Value| {
            let value = r.f("n").map(|n| if n.fract() == 0.0 { format!("{n:.0}") } else { format!("{n}") }).or(r.os("value_text")).unwrap_or_default();
            format!("{} {}{}", r.s("component_name"), value, r.os("unit").map(|u| format!(" {u}")).unwrap_or_default())
        };
        let odd: Vec<String> = vals.iter().filter(|r| r.s("flag") != "normal").map(show).collect();
        let text = if vals.is_empty() {
            continue;
        } else if !odd.is_empty() {
            odd.join(", ")
        } else if vals.len() <= 3 {
            vals.iter().map(show).collect::<Vec<_>>().join(", ")
        } else {
            "within normal limits".to_string()
        };
        results.push(format!("{} ({when}): {text}", o.s("name")));
    }
    let medicines: Vec<String> = rx
        .as_ref()
        .map(|r| meds_of(r).iter().enumerate().map(|(i, m)| [format!("{}. {}", i + 1, med_label(m)), dose_line(m), m.note.clone()].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" — ")).collect())
        .unwrap_or_default();
    Ok(json!({
        "allergies": allergies,
        "doctor": rx.as_ref().map(|r| r.s("doctor")),
        "diagnosis": diagnosis.join("\n"),
        "procedures": ops.join("\n"),
        "results": results.join("\n"),
        "medicines": medicines.join("\n"),
        "advice": rx.as_ref().and_then(|r| r.os("advice")).unwrap_or_default(),
        "followUp": rx.as_ref().and_then(|r| r.os("follow_up")).unwrap_or_default(),
    }))
}

async fn summary_of(st: &AppState, visit_id: &str) -> ApiResult<Option<Value>> {
    st.db
        .opt(
            &format!("SELECT {SUMMARY_COLS} FROM discharge_summary s JOIN app_user w ON w.id = s.written_by LEFT JOIN app_user f ON f.id = s.finalised_by WHERE s.visit_id = $1"),
            &p![visit_id],
        )
        .await
}

async fn summary_page(st: &AppState, ctx: &Ctx, v: Value) -> ApiResult<Value> {
    let mut hospital = crate::modules::hospital::letterhead(&st.db, ctx).await?;
    hospital["demo"] = json!(crate::modules::hospital::is_demo(&st.db, ctx).await?);
    let unit = v.s("unitCode");
    Ok(json!({
        "summary": summary_of(st, &v.s("id")).await?,
        "gathered": gathered(st, &v).await?,
        "patient": crate::modules::hospital::patient_print(&st.db, &v.s("patientId")).await?,
        "hospital": hospital,
        "unitName": mohan_core::catalog::subdivision_name(&unit),
        "outcomes": OUTCOMES.iter().map(|(k, l)| json!({ "code": k, "label": l })).collect::<Vec<_>>(),
        "canWrite": ctx.has("Med2a:chart.write"),
        "canFinalise": ctx.has("Med2a:rx.write"),
        "visit": v,
    }))
}

async fn summary_read(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    let v = visit(&st, &ctx, &id).await?;
    chart_read(&st.db, &ctx, &v.s("patientId")).await?;
    Ok(ok(summary_page(&st, &ctx, v).await?))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SummaryIn {
    outcome: String,
    #[serde(default)]
    diagnosis: Option<String>,
    #[serde(default)]
    course: Option<String>,
    #[serde(default)]
    procedures: Option<String>,
    #[serde(default)]
    results: Option<String>,
    #[serde(default)]
    condition_end: Option<String>,
    #[serde(default)]
    medicines: Option<String>,
    #[serde(default)]
    advice: Option<String>,
    #[serde(default)]
    follow_up: Option<String>,
    /// True: give it a number and lock it (a doctor only).
    #[serde(default)]
    finalise: bool,
}

async fn summary_save(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<SummaryIn>, ApiError>) -> ApiResult<Response> {
    let b = take(body, "Invalid summary")?;
    let v = visit(&st, &ctx, &id).await?;
    let pid = v.s("patientId");
    chart_write(&st.db, &ctx, &pid).await?;
    if b.finalise {
        require_permission(&st.db, &ctx, "Med2a:rx.write", res_id("discharge_summary", &id)).await?;
    }
    let mut errs = vec![];
    check_enum(&mut errs, "outcome", &b.outcome, &OUTCOMES.iter().map(|(k, _)| *k).collect::<Vec<_>>());
    let diagnosis = opt_text(&mut errs, "diagnosis", &b.diagnosis, 2000);
    let course = opt_text(&mut errs, "course", &b.course, 8000);
    let procedures = opt_text(&mut errs, "procedures", &b.procedures, 3000);
    let results = opt_text(&mut errs, "results", &b.results, 6000);
    let condition = opt_text(&mut errs, "conditionEnd", &b.condition_end, 2000);
    let medicines = opt_text(&mut errs, "medicines", &b.medicines, 6000);
    let advice = opt_text(&mut errs, "advice", &b.advice, 4000);
    let follow_up = opt_text(&mut errs, "followUp", &b.follow_up, 1000);
    if b.finalise {
        if diagnosis.is_none() {
            errs.push("diagnosis: needed before the summary is finalised".into());
        }
        if course.is_none() {
            errs.push("course: describe the stay before the summary is finalised".into());
        }
        if condition.is_none() && b.outcome != "died" {
            errs.push("conditionEnd: say how the patient was on leaving".into());
        }
    }
    finish_checks("Invalid summary", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let cur = q.opt("SELECT id, status, summary_no FROM discharge_summary WHERE visit_id = $1 FOR UPDATE", &p![&id]).await?;
    if cur.as_ref().is_some_and(|c| c.s("status") == "final") {
        return Err(ApiError::conflict("summary_final", "This summary is final. A doctor can reopen it with a reason."));
    }
    // The number is given once, the first time the summary is finalised, and kept if it is reopened.
    let number = match (b.finalise, cur.as_ref().and_then(|c| c.os("summary_no"))) {
        (true, None) => {
            let now = now_iso();
            Some(format!("DS-{}{}-{:05}", &now[2..4], &now[5..7], next_seq(&q, &ctx.facility_id, "discharge_summary").await?))
        }
        (_, kept) => kept,
    };
    let status = if b.finalise { "final" } else { "draft" };
    let sid = match &cur {
        Some(c) => {
            q.exec(
                "UPDATE discharge_summary SET outcome=$2, diagnosis=$3, course=$4, procedures=$5, results=$6, condition_end=$7, medicines=$8, advice=$9, follow_up=$10,
                        status=$11, summary_no=$12, updated_by=$13, updated_at=now(), finalised_by = CASE WHEN $11 = 'final' THEN $13::uuid END,
                        finalised_at = CASE WHEN $11 = 'final' THEN now() END, version = version + 1 WHERE id = $1",
                &p![c.s("id"), &b.outcome, diagnosis, course, procedures, results, condition, medicines, advice, follow_up, status, number.as_deref(), &ctx.user.id],
            )
            .await?;
            c.s("id")
        }
        None => q
            .one(
                "INSERT INTO discharge_summary (facility_id, visit_id, patient_id, outcome, diagnosis, course, procedures, results, condition_end, medicines, advice, follow_up,
                        status, summary_no, written_by, updated_by, finalised_by, finalised_at)
                 VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$15, CASE WHEN $13 = 'final' THEN $15::uuid END, CASE WHEN $13 = 'final' THEN now() END) RETURNING id",
                &p![&ctx.facility_id, &id, &pid, &b.outcome, diagnosis, course, procedures, results, condition, medicines, advice, follow_up, status, number.as_deref(), &ctx.user.id],
            )
            .await?
            .s("id"),
    };
    append_audit(&q, &Audit::new(if b.finalise { "discharge.finalise" } else { "discharge.draft" }, "success").by(&ctx).resource("discharge_summary", &sid).details(json!({ "visitId": id, "number": number }))).await?;
    q.commit().await?;
    Ok(ok(summary_page(&st, &ctx, v).await?))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReasonIn {
    reason: String,
}

async fn summary_reopen(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<ReasonIn>, ApiError>) -> ApiResult<Response> {
    let b = take(body, "Invalid request")?;
    let v = visit(&st, &ctx, &id).await?;
    require_permission(&st.db, &ctx, "Med2a:rx.write", res_id("discharge_summary", &id)).await?;
    let mut errs = vec![];
    check_len(&mut errs, "reason", &b.reason, 3, 300);
    finish_checks("Invalid request", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let cur = q.opt("SELECT id, status FROM discharge_summary WHERE visit_id = $1 FOR UPDATE", &p![&id]).await?.ok_or_else(|| ApiError::not_found("Summary"))?;
    if cur.s("status") != "final" {
        return Err(ApiError::conflict("not_final", "This summary is still a draft"));
    }
    q.exec(
        "UPDATE discharge_summary SET status = 'draft', finalised_by = NULL, finalised_at = NULL, amend_reason = $2, updated_by = $3, updated_at = now(), version = version + 1 WHERE id = $1",
        &p![cur.s("id"), b.reason.trim(), &ctx.user.id],
    )
    .await?;
    append_audit(&q, &Audit::new("discharge.reopen", "success").by(&ctx).resource("discharge_summary", cur.s("id")).reason(Some(b.reason.trim()))).await?;
    q.commit().await?;
    Ok(ok(summary_page(&st, &ctx, v).await?))
}

// ---------------- nursing chart ----------------

async fn nursing_page(st: &AppState, ctx: &Ctx, v: &Value) -> ApiResult<Value> {
    let vid = v.s("id");
    // Medicines to give: those of the prescriptions issued in this stay (the newest wording of each), then the
    // medicine orders that are still running.
    let rxs = st
        .db
        .rows("SELECT r.id, r.rx_no, r.meds FROM prescription r WHERE r.visit_id = $1 AND r.status = 'issued' ORDER BY r.issued_at DESC", &p![&vid])
        .await?;
    let mut meds: Vec<Value> = vec![];
    for r in &rxs {
        for (i, m) in meds_of(r).iter().enumerate() {
            let label = med_label(m);
            if meds.iter().any(|x| x.s("medicine").eq_ignore_ascii_case(&label)) {
                continue;
            }
            meds.push(json!({ "medicine": label, "dose": dose_line(m), "note": m.note, "prescriptionId": r.s("id"), "line": i + 1, "from": r.s("rx_no") }));
        }
    }
    let orders = st
        .db
        .rows(
            "SELECT o.order_no, o.name, o.dose::float AS dose, o.dose_unit, o.route, o.frequency FROM clinical_order o
              WHERE o.visit_id = $1 AND o.kind = 'drug' AND o.status IN ('ordered','in_progress','completed') ORDER BY o.ordered_at",
            &p![&vid],
        )
        .await?;
    for o in &orders {
        if meds.iter().any(|x| x.s("medicine").eq_ignore_ascii_case(&o.s("name"))) {
            continue;
        }
        let dose = [o.f("dose").map(|d| format!("{d} {}", o.os("dose_unit").unwrap_or_default())), o.os("route"), o.os("frequency")].into_iter().flatten().filter(|x| !x.trim().is_empty()).collect::<Vec<_>>().join(" · ");
        meds.push(json!({ "medicine": o.s("name"), "dose": dose, "note": "", "from": o.s("order_no") }));
    }
    let given = st
        .db
        .rows(
            r#"SELECT a.id, a.medicine, a.dose, a.outcome, a.reason, a.at, u.display_name AS "by", a.void_reason AS "struckReason", a.voided_at AS "struckAt"
                 FROM med_administration a JOIN app_user u ON u.id = a.by_user WHERE a.visit_id = $1 ORDER BY a.at DESC LIMIT 200"#,
            &p![&vid],
        )
        .await?;
    for m in meds.iter_mut() {
        let name = m.s("medicine");
        let mine: Vec<&Value> = given.iter().filter(|g| g["struckAt"].is_null() && g.s("medicine").eq_ignore_ascii_case(&name)).collect();
        m["last"] = mine.first().map(|g| json!({ "at": g["at"], "outcome": g["outcome"], "by": g["by"] })).unwrap_or(Value::Null);
        m["count"] = json!(mine.iter().filter(|g| g.s("outcome") == "given").count());
    }
    let fluids = st
        .db
        .rows(
            r#"SELECT f.id, f.direction, f.kind, f.volume_ml AS "volumeMl", f.note, f.at, u.display_name AS "by", f.void_reason AS "struckReason", f.voided_at AS "struckAt"
                 FROM intake_output f JOIN app_user u ON u.id = f.by_user WHERE f.visit_id = $1 ORDER BY f.at DESC LIMIT 300"#,
            &p![&vid],
        )
        .await?;
    // Totals by day (India time), newest first.
    let days = st
        .db
        .rows(
            r#"SELECT ((f.at + interval '330 minutes')::date)::text AS day,
                      COALESCE(sum(f.volume_ml) FILTER (WHERE f.direction = 'in'), 0)::int AS "in",
                      COALESCE(sum(f.volume_ml) FILTER (WHERE f.direction = 'out'), 0)::int AS "out"
                 FROM intake_output f WHERE f.visit_id = $1 AND f.voided_at IS NULL GROUP BY 1 ORDER BY 1 DESC LIMIT 14"#,
            &p![&vid],
        )
        .await?;
    Ok(json!({
        "visit": v, "medicines": meds, "given": given, "fluids": fluids, "days": days,
        "intakeKinds": INTAKE, "outputKinds": OUTPUT,
        "canWrite": ctx.has("Med2a:chart.write") && v.s("status") == "active",
    }))
}

async fn nursing(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    let v = visit(&st, &ctx, &id).await?;
    chart_read(&st.db, &ctx, &v.s("patientId")).await?;
    Ok(ok(nursing_page(&st, &ctx, &v).await?))
}

/// A visit that can still be charted on, and the time of the entry (now, or a time given within the stay).
async fn charting(st: &AppState, ctx: &Ctx, id: &str, at: Option<&str>) -> ApiResult<(Value, String)> {
    let v = visit(st, ctx, id).await?;
    chart_write(&st.db, ctx, &v.s("patientId")).await?;
    if v.s("status") != "active" {
        return Err(ApiError::conflict("visit_closed", "This stay has ended; its chart can no longer be added to"));
    }
    let at = match at.filter(|a| !a.is_empty()) {
        None => now_iso(),
        Some(a) => {
            let t = parse_time(a).ok_or_else(|| ApiError::bad_request("at: not a time"))?;
            if t > chrono::Utc::now() + chrono::Duration::minutes(5) {
                return Err(ApiError::bad_request("at: cannot be in the future"));
            }
            if parse_time(&v.s("arrivedAt")).is_some_and(|start| t < start) {
                return Err(ApiError::bad_request("at: before the patient arrived"));
            }
            crate::platform::audit::iso_ms(t)
        }
    };
    Ok((v, at))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct GiveIn {
    medicine: String,
    #[serde(default)]
    dose: Option<String>,
    #[serde(default)]
    prescription_id: Option<String>,
    #[serde(default)]
    line: Option<i64>,
    /// given, held or refused.
    outcome: String,
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    at: Option<String>,
}

async fn give(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<GiveIn>, ApiError>) -> ApiResult<Response> {
    let b = take(body, "Invalid entry")?;
    let (v, at) = charting(&st, &ctx, &id, b.at.as_deref()).await?;
    let mut errs = vec![];
    check_len(&mut errs, "medicine", &b.medicine, 2, 300);
    check_enum(&mut errs, "outcome", &b.outcome, &["given", "held", "refused"]);
    let dose = opt_text(&mut errs, "dose", &b.dose, 200);
    let reason = opt_text(&mut errs, "reason", &b.reason, 300);
    if b.outcome != "given" && reason.is_none() {
        errs.push("reason: say why the dose was not given".into());
    }
    finish_checks("Invalid entry", errs)?;
    // A prescription named must be one issued in this stay.
    let rx = match b.prescription_id.as_deref().filter(|x| is_uuid(x)) {
        Some(rid) => st.db.opt("SELECT id FROM prescription WHERE id = $1 AND visit_id = $2", &p![rid, &id]).await?.map(|r| r.s("id")),
        None => None,
    };
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let aid = q
        .one(
            "INSERT INTO med_administration (facility_id, visit_id, patient_id, prescription_id, line, medicine, dose, outcome, reason, at, by_user)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10::timestamptz,$11) RETURNING id",
            &p![&ctx.facility_id, &id, v.s("patientId"), rx.as_deref(), b.line.filter(|_| rx.is_some()), b.medicine.trim(), dose, &b.outcome, reason, &at, &ctx.user.id],
        )
        .await?
        .s("id");
    append_audit(&q, &Audit::new("nursing.medicine", "success").by(&ctx).resource("med_administration", &aid).details(json!({ "visitId": id, "outcome": b.outcome }))).await?;
    q.commit().await?;
    Ok(created(nursing_page(&st, &ctx, &v).await?))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct FluidIn {
    direction: String,
    kind: String,
    volume_ml: i64,
    #[serde(default)]
    note: Option<String>,
    #[serde(default)]
    at: Option<String>,
}

async fn fluid(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<FluidIn>, ApiError>) -> ApiResult<Response> {
    let b = take(body, "Invalid entry")?;
    let (v, at) = charting(&st, &ctx, &id, b.at.as_deref()).await?;
    let mut errs = vec![];
    check_enum(&mut errs, "direction", &b.direction, &["in", "out"]);
    check_enum(&mut errs, "kind", &b.kind, if b.direction == "out" { OUTPUT } else { INTAKE });
    if !(1..=5000).contains(&b.volume_ml) {
        errs.push("volumeMl: 1 to 5000 millilitres".into());
    }
    let note = opt_text(&mut errs, "note", &b.note, 200);
    finish_checks("Invalid entry", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let fid = q
        .one(
            "INSERT INTO intake_output (facility_id, visit_id, patient_id, direction, kind, volume_ml, note, at, by_user) VALUES ($1,$2,$3,$4,$5,$6,$7,$8::timestamptz,$9) RETURNING id",
            &p![&ctx.facility_id, &id, v.s("patientId"), &b.direction, &b.kind, b.volume_ml, note, &at, &ctx.user.id],
        )
        .await?
        .s("id");
    append_audit(&q, &Audit::new("nursing.fluid", "success").by(&ctx).resource("intake_output", &fid).details(json!({ "visitId": id }))).await?;
    q.commit().await?;
    Ok(created(nursing_page(&st, &ctx, &v).await?))
}

/// Strike out an entry made by mistake. It stays on the chart, crossed through, with the reason.
async fn strike(State(st): St, Extension(ctx): Cx, Path((what, id)): Path<(String, String)>, body: Result<Body_<ReasonIn>, ApiError>) -> ApiResult<Response> {
    let b = take(body, "Invalid request")?;
    let table = match what.as_str() {
        "medicine" => "med_administration",
        "fluid" => "intake_output",
        _ => return Err(ApiError::not_found("Entry")),
    };
    if !is_uuid(&id) {
        return Err(ApiError::not_found("Entry"));
    }
    let row = st
        .db
        .opt(&format!("SELECT visit_id, patient_id, voided_at FROM {table} WHERE id = $1 AND facility_id = $2"), &p![&id, &ctx.facility_id])
        .await?
        .ok_or_else(|| ApiError::not_found("Entry"))?;
    chart_write(&st.db, &ctx, &row.s("patient_id")).await?;
    let mut errs = vec![];
    check_len(&mut errs, "reason", &b.reason, 3, 300);
    finish_checks("Invalid request", errs)?;
    if !row["voided_at"].is_null() {
        return Err(ApiError::conflict("already_struck", "This entry was already struck out"));
    }
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    q.exec(&format!("UPDATE {table} SET void_reason = $2, voided_by = $3, voided_at = now() WHERE id = $1 AND voided_at IS NULL"), &p![&id, b.reason.trim(), &ctx.user.id]).await?;
    append_audit(&q, &Audit::new("nursing.strike", "success").by(&ctx).resource(table, &id).reason(Some(b.reason.trim()))).await?;
    q.commit().await?;
    let v = visit(&st, &ctx, &row.s("visit_id")).await?;
    Ok(ok(nursing_page(&st, &ctx, &v).await?))
}
