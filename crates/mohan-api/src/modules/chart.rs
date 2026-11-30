//! Med2a — the patient chart: vital signs, allergies, problem list, visit notes, immunizations, banner
//! flags, clinical to-dos, body-map marks, adverse drug reactions, attached files and "find in chart".
//! Features modelled on OpenMRS patient chart, patient flags, attachments, tasks, draw app and medication
//! side effects; MOHAN's own code and data model.
use crate::app::{AppState, Body_, Cx, St, created, ok, take};
use crate::db::{Db, RowExt, Tx};
use crate::error::{ApiError, ApiResult};
use crate::modules::ed_common::*;
use crate::p;
use crate::platform::audit::{Audit, append_audit, audit_standalone};
use crate::platform::authz::{Res, require_permission, res};
use crate::platform::context::Ctx;
use axum::extract::{DefaultBodyLimit, Path, Query};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Extension, Router, extract::State};
use base64::Engine;
use mohan_core::records::{bmi, vital_flag};
use serde::Deserialize;
use serde_json::{Value, json};

pub const ATTACH_LIMIT: usize = 6 * 1_048_576;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/v1/patients/{id}/chart", get(chart))
        .route("/v1/patients/{id}/chart/search", get(search))
        .route("/v1/patients/{id}/vitals", post(add_vitals))
        .route("/v1/vitals/{id}/error", post(vitals_error))
        .route("/v1/patients/{id}/allergies", post(add_allergy))
        .route("/v1/allergies/{id}/inactivate", post(inactivate_allergy))
        .route("/v1/patients/{id}/conditions", post(add_condition))
        .route("/v1/conditions/{id}/resolve", post(resolve_condition))
        .route("/v1/patients/{id}/notes", post(add_note))
        .route("/v1/patients/{id}/immunizations", post(add_immunization))
        .route("/v1/patients/{id}/flags", post(add_flag))
        .route("/v1/flags/{id}/clear", post(clear_flag))
        .route("/v1/patients/{id}/tasks", post(add_task))
        .route("/v1/clinical-tasks", get(open_tasks))
        .route("/v1/clinical-tasks/{id}/done", post(task_done))
        .route("/v1/patients/{id}/marks", post(add_mark))
        .route("/v1/marks/{id}/remove", post(remove_mark))
        .route("/v1/patients/{id}/reactions", post(add_reaction))
        .route("/v1/reactions", get(reactions))
        .route("/v1/patients/{id}/attachments", post(add_attachment).layer(DefaultBodyLimit::max(ATTACH_LIMIT)))
        .route("/v1/attachments/{id}", get(attachment))
        .route("/v1/attachments/{id}/delete", post(delete_attachment))
}

// ---------------- shared helpers (also used by orders, forms, billing) ----------------

/// Chart reading: anyone who records in charts, or holders of chart read (incl. break-glass for this patient).
pub async fn chart_read(db: &Db, ctx: &Ctx, patient_id: &str) -> ApiResult<()> {
    if ctx.has("Med2a:chart.write") {
        return Ok(());
    }
    require_permission(db, ctx, "Med2a:chart.read", Res { ty: "patient", id: Some(patient_id), patient_ref: Some(patient_id) }).await.map(|_| ())
}

pub async fn chart_write(db: &Db, ctx: &Ctx, patient_id: &str) -> ApiResult<()> {
    require_permission(db, ctx, "Med2a:chart.write", Res { ty: "patient", id: Some(patient_id), patient_ref: None }).await.map(|_| ())
}

/// The patient (in this organization) or 404.
pub async fn patient_row(db: &Db, ctx: &Ctx, id: &str) -> ApiResult<Value> {
    if !is_uuid(id) {
        return Err(ApiError::not_found("Patient"));
    }
    db.opt(
        &format!("SELECT p.id, p.uhid, {PATIENT_LABEL} AS label, p.phone, p.sex_admin AS sex, p.age_estimate_years::float AS age FROM patient p WHERE p.id = $1 AND p.org_id = $2"),
        &p![id, &ctx.org_id],
    )
    .await?
    .ok_or_else(|| ApiError::not_found("Patient"))
}

/// The patient's active visit here: (visit id, section).
pub async fn active_visit(q: &Tx<'_>, ctx: &Ctx, patient_id: &str) -> ApiResult<Option<(String, String)>> {
    Ok(q.opt("SELECT id, unit_code FROM patient_visit WHERE patient_id = $1 AND facility_id = $2 AND status = 'active'", &p![patient_id, &ctx.facility_id])
        .await?
        .map(|r| (r.s("id"), r.s("unit_code"))))
}

pub fn opt_text(errs: &mut Vec<String>, path: &str, s: &Option<String>, max: usize) -> Option<String> {
    let t = s.as_ref().map(|x| x.trim().to_string()).filter(|x| !x.is_empty());
    if let Some(x) = &t {
        check_len(errs, path, x, 1, max);
    }
    t
}

pub fn req_text(errs: &mut Vec<String>, path: &str, s: &str, min: usize, max: usize) -> String {
    check_len(errs, path, s, min, max);
    s.trim().to_string()
}

pub fn parse_date(errs: &mut Vec<String>, path: &str, s: &Option<String>) -> Option<String> {
    let t = s.as_ref().map(|x| x.trim()).filter(|x| !x.is_empty())?;
    match chrono::NaiveDate::parse_from_str(t, "%Y-%m-%d") {
        Ok(d) => Some(d.to_string()),
        Err(_) => {
            errs.push(format!("{path}: use YYYY-MM-DD"));
            None
        }
    }
}

/// Banner alerts: staff-raised flags plus those derived from the record (allergies, open medico-legal case).
pub async fn banner_flags(db: &Db, ctx: &Ctx, patient_id: &str) -> ApiResult<Vec<Value>> {
    let mut out: Vec<Value> = db
        .rows(
            r#"SELECT f.id, f.kind, f.note, f.raised_at AS "raisedAt", u.display_name AS "raisedBy", true AS manual
                 FROM patient_flag f JOIN app_user u ON u.id = f.raised_by WHERE f.patient_id = $1 AND f.cleared_at IS NULL ORDER BY f.raised_at"#,
            &p![patient_id],
        )
        .await?;
    let allergies = db
        .rows("SELECT allergen, severity FROM allergy WHERE patient_id = $1 AND status = 'active' ORDER BY severity DESC, allergen", &p![patient_id])
        .await?;
    if !allergies.is_empty() {
        let names: Vec<String> = allergies.iter().map(|a| a.s("allergen")).collect();
        out.insert(0, json!({ "kind": "allergy", "note": names.join(", "), "manual": false }));
    }
    if db
        .opt("SELECT 1 AS x FROM ed_episode WHERE patient_id = $1 AND facility_id = $2 AND mlc AND status <> 'departed'", &p![patient_id, &ctx.facility_id])
        .await?
        .is_some()
    {
        out.push(json!({ "kind": "mlc", "note": "Medico-legal case", "manual": false }));
    }
    Ok(out)
}

// ---------------- the chart ----------------

async fn chart(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    let pt = patient_row(&st.db, &ctx, &id).await?;
    chart_read(&st.db, &ctx, &id).await?;
    let db = &st.db;
    let vitals = db
        .rows(
            r#"SELECT v.id, v.taken_at AS "takenAt", v.bp_systolic AS "bpSystolic", v.bp_diastolic AS "bpDiastolic", v.pulse, v.resp_rate AS "respRate",
                      v.temp_c::float AS "tempC", v.spo2, v.weight_kg::float AS "weightKg", v.height_cm::float AS "heightCm", v.pain,
                      v.glucose_mgdl AS "glucoseMgdl", v.note, u.display_name AS "recordedBy"
                 FROM vital_sign v JOIN app_user u ON u.id = v.recorded_by
                WHERE v.patient_id = $1 AND v.entered_in_error_at IS NULL ORDER BY v.taken_at DESC LIMIT 30"#,
            &p![&id],
        )
        .await?;
    let vitals: Vec<Value> = vitals.into_iter().map(with_vital_flags).collect();
    let allergies = db
        .rows(
            r#"SELECT a.id, a.allergen, a.kind, a.reaction, a.severity, a.status, a.recorded_at AS "recordedAt", u.display_name AS "recordedBy"
                 FROM allergy a JOIN app_user u ON u.id = a.recorded_by WHERE a.patient_id = $1 ORDER BY a.status, a.recorded_at DESC"#,
            &p![&id],
        )
        .await?;
    let conditions = db
        .rows(
            r#"SELECT c.id, c.name, c.icd_code AS "icdCode", c.onset_date AS "onsetDate", c.status, c.recorded_at AS "recordedAt", c.resolved_at AS "resolvedAt",
                      u.display_name AS "recordedBy"
                 FROM condition c JOIN app_user u ON u.id = c.recorded_by WHERE c.patient_id = $1 ORDER BY c.status, c.recorded_at DESC"#,
            &p![&id],
        )
        .await?;
    let notes = db
        .rows(
            r#"SELECT n.id, n.kind, n.unit_code AS "unitCode", n.subjective, n.objective, n.assessment, n.plan, n.recorded_at AS "recordedAt",
                      u.display_name AS "recordedBy"
                 FROM clinical_note n JOIN app_user u ON u.id = n.recorded_by WHERE n.patient_id = $1 ORDER BY n.recorded_at DESC LIMIT 50"#,
            &p![&id],
        )
        .await?;
    let immunizations = db
        .rows(
            r#"SELECT i.id, i.vaccine, i.dose_no AS "doseNo", i.given_on AS "givenOn", i.batch_no AS "batchNo", i.next_due AS "nextDue", u.display_name AS "recordedBy"
                 FROM immunization i JOIN app_user u ON u.id = i.recorded_by WHERE i.patient_id = $1 ORDER BY i.given_on DESC"#,
            &p![&id],
        )
        .await?;
    let tasks = db
        .rows(
            r#"SELECT t.id, t.title, t.due_at AS "dueAt", t.priority, t.source, t.unit_code AS "unitCode", t.created_at AS "createdAt",
                      cu.display_name AS "createdBy", t.done_at AS "doneAt", du.display_name AS "doneBy"
                 FROM clinical_task t JOIN app_user cu ON cu.id = t.created_by LEFT JOIN app_user du ON du.id = t.done_by
                WHERE t.patient_id = $1 AND t.facility_id = $2 AND (t.done_at IS NULL OR t.done_at > now() - interval '7 days')
                ORDER BY (t.done_at IS NOT NULL), t.priority DESC, t.due_at NULLS LAST, t.created_at"#,
            &p![&id, &ctx.facility_id],
        )
        .await?;
    let marks = db
        .rows(
            r#"SELECT m.id, m.view, m.x_pct::float AS x, m.y_pct::float AS y, m.label, m.recorded_at AS "recordedAt", u.display_name AS "recordedBy"
                 FROM body_mark m JOIN app_user u ON u.id = m.recorded_by WHERE m.patient_id = $1 AND m.removed_at IS NULL ORDER BY m.recorded_at"#,
            &p![&id],
        )
        .await?;
    let reactions = db
        .rows(
            r#"SELECT r.id, r.drug, r.reaction, r.severity, r.onset_date AS "onsetDate", r.action, r.outcome, r.reported_at AS "reportedAt", u.display_name AS "reportedBy"
                 FROM adverse_reaction r JOIN app_user u ON u.id = r.reported_by WHERE r.patient_id = $1 ORDER BY r.reported_at DESC"#,
            &p![&id],
        )
        .await?;
    let attachments = db
        .rows(
            r#"SELECT a.id, a.file_name AS "fileName", a.mime_type AS "mimeType", a.size_bytes AS "sizeBytes", a.caption, a.uploaded_at AS "uploadedAt",
                      u.display_name AS "uploadedBy"
                 FROM patient_attachment a JOIN app_user u ON u.id = a.uploaded_by WHERE a.patient_id = $1 AND a.deleted_at IS NULL ORDER BY a.uploaded_at DESC"#,
            &p![&id],
        )
        .await?;
    let flags = banner_flags(db, &ctx, &id).await?;
    audit_standalone(db, &Audit::new("chart.read", "success").by(&ctx).resource("patient", &id)).await?;
    Ok(ok(json!({
        "patient": pt, "flags": flags, "vitals": vitals, "allergies": allergies, "conditions": conditions, "notes": notes,
        "immunizations": immunizations, "tasks": tasks, "marks": marks, "reactions": reactions, "attachments": attachments,
        "canWrite": ctx.has("Med2a:chart.write"), "canOrder": ctx.has("Med2a:order.place"),
    })))
}

fn with_vital_flags(mut v: Value) -> Value {
    let mut flags = serde_json::Map::new();
    for k in ["bpSystolic", "bpDiastolic", "pulse", "respRate", "tempC", "spo2"] {
        if let Some(x) = v[k].as_f64() {
            let f = vital_flag(k, x);
            if f != "normal" {
                flags.insert(k.into(), json!(f));
            }
        }
    }
    if let (Some(w), Some(h)) = (v["weightKg"].as_f64(), v["heightCm"].as_f64()) {
        v["bmi"] = json!(bmi(w, h));
    }
    v["flags"] = Value::Object(flags);
    v
}

// ---------------- vitals ----------------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct VitalsIn {
    #[serde(default)]
    bp_systolic: Option<f64>,
    #[serde(default)]
    bp_diastolic: Option<f64>,
    #[serde(default)]
    pulse: Option<f64>,
    #[serde(default)]
    resp_rate: Option<f64>,
    #[serde(default)]
    temp_c: Option<f64>,
    #[serde(default)]
    spo2: Option<f64>,
    #[serde(default)]
    weight_kg: Option<f64>,
    #[serde(default)]
    height_cm: Option<f64>,
    #[serde(default)]
    pain: Option<f64>,
    #[serde(default)]
    glucose_mgdl: Option<f64>,
    #[serde(default)]
    note: Option<String>,
}

async fn add_vitals(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<VitalsIn>, ApiError>) -> ApiResult<Response> {
    patient_row(&st.db, &ctx, &id).await?;
    chart_write(&st.db, &ctx, &id).await?;
    let b = take(body, "Invalid vital signs")?;
    let mut errs = vec![];
    for (k, v, lo, hi) in [
        ("bpSystolic", b.bp_systolic, 30.0, 300.0), ("bpDiastolic", b.bp_diastolic, 10.0, 200.0), ("pulse", b.pulse, 10.0, 300.0),
        ("respRate", b.resp_rate, 2.0, 80.0), ("tempC", b.temp_c, 25.0, 45.0), ("spo2", b.spo2, 30.0, 100.0), ("weightKg", b.weight_kg, 0.3, 400.0),
        ("heightCm", b.height_cm, 20.0, 260.0), ("pain", b.pain, 0.0, 10.0), ("glucoseMgdl", b.glucose_mgdl, 10.0, 1500.0),
    ] {
        check_num(&mut errs, k, v, lo, hi);
    }
    let note = opt_text(&mut errs, "note", &b.note, 300);
    if b.bp_systolic.is_some() != b.bp_diastolic.is_some() {
        errs.push("bp: give both systolic and diastolic".into());
    }
    if let (Some(s), Some(d)) = (b.bp_systolic, b.bp_diastolic) {
        if d >= s {
            errs.push("bp: diastolic must be below systolic".into());
        }
    }
    let all = [b.bp_systolic, b.pulse, b.resp_rate, b.temp_c, b.spo2, b.weight_kg, b.height_cm, b.pain, b.glucose_mgdl];
    if all.iter().all(|x| x.is_none()) {
        errs.push("Enter at least one measurement".into());
    }
    finish_checks("Invalid vital signs", errs)?;
    let r = |x: Option<f64>| x.map(|v| v.round() as i64);
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let visit = active_visit(&q, &ctx, &id).await?;
    let row = q
        .one(
            r#"INSERT INTO vital_sign (facility_id, patient_id, visit_id, bp_systolic, bp_diastolic, pulse, resp_rate, temp_c, spo2, weight_kg, height_cm,
                 pain, glucose_mgdl, note, recorded_by)
               VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15)
               RETURNING id, taken_at AS "takenAt", bp_systolic AS "bpSystolic", bp_diastolic AS "bpDiastolic", pulse, resp_rate AS "respRate",
                 temp_c::float AS "tempC", spo2, weight_kg::float AS "weightKg", height_cm::float AS "heightCm""#,
            &p![&ctx.facility_id, &id, visit.as_ref().map(|v| v.0.clone()), r(b.bp_systolic), r(b.bp_diastolic), r(b.pulse), r(b.resp_rate),
                b.temp_c.map(|t| (t * 10.0).round() / 10.0), r(b.spo2), b.weight_kg, b.height_cm, r(b.pain), r(b.glucose_mgdl), note, &ctx.user.id],
        )
        .await?;
    if let (Some(w), Some((vid, _))) = (b.weight_kg, &visit) {
        q.exec("UPDATE patient_visit SET weight_kg = $2 WHERE id = $1", &p![vid, w]).await?;
    }
    let row = with_vital_flags(row);
    // A critical value makes a to-do for the section the patient is in, so it is acted on.
    let critical: Vec<String> = row["flags"].as_object().map(|m| m.iter().filter(|(_, f)| *f == "critical").map(|(k, _)| k.clone()).collect()).unwrap_or_default();
    if !critical.is_empty() {
        q.exec(
            "INSERT INTO clinical_task (facility_id, patient_id, title, unit_code, priority, source, created_by) VALUES ($1,$2,$3,$4,'urgent','critical_result',$5)",
            &p![&ctx.facility_id, &id, format!("Critical vital signs: {} — review now", critical.join(", ")), visit.as_ref().map(|v| v.1.clone()), &ctx.user.id],
        )
        .await?;
    }
    append_audit(&q, &Audit::new("chart.vitals", "success").by(&ctx).resource("patient", &id)).await?;
    q.commit().await?;
    Ok(created(row))
}

async fn vitals_error(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med2a:chart.write", res("vital_sign")).await?;
    if !is_uuid(&id) {
        return Err(ApiError::not_found("Vital signs"));
    }
    let n = st
        .db
        .exec(
            "UPDATE vital_sign SET entered_in_error_at = now() WHERE id = $1 AND facility_id = $2 AND entered_in_error_at IS NULL AND recorded_by = $3",
            &p![&id, &ctx.facility_id, &ctx.user.id],
        )
        .await?;
    if n == 0 {
        return Err(ApiError::conflict("not_yours", "Only the person who recorded these vital signs can mark them as entered in error"));
    }
    audit_standalone(&st.db, &Audit::new("chart.vitals_error", "success").by(&ctx).resource("vital_sign", &id)).await?;
    Ok(ok(json!({ "ok": true })))
}

// ---------------- allergies, problems ----------------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AllergyIn {
    allergen: String,
    kind: String,
    #[serde(default)]
    reaction: Option<String>,
    severity: String,
}

async fn add_allergy(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<AllergyIn>, ApiError>) -> ApiResult<Response> {
    patient_row(&st.db, &ctx, &id).await?;
    chart_write(&st.db, &ctx, &id).await?;
    let b = take(body, "Invalid allergy")?;
    let mut errs = vec![];
    let allergen = req_text(&mut errs, "allergen", &b.allergen, 2, 80);
    check_enum(&mut errs, "kind", &b.kind, &["drug", "food", "environment", "other"]);
    check_enum(&mut errs, "severity", &b.severity, &["mild", "moderate", "severe"]);
    let reaction = opt_text(&mut errs, "reaction", &b.reaction, 200);
    finish_checks("Invalid allergy", errs)?;
    if st
        .db
        .opt("SELECT 1 AS x FROM allergy WHERE patient_id = $1 AND status = 'active' AND lower(allergen) = lower($2)", &p![&id, &allergen])
        .await?
        .is_some()
    {
        return Err(ApiError::conflict("duplicate_allergy", "This allergy is already recorded"));
    }
    let r = st
        .db
        .one(
            "INSERT INTO allergy (patient_id, allergen, kind, reaction, severity, recorded_by) VALUES ($1,$2,$3,$4,$5,$6) RETURNING id",
            &p![&id, &allergen, &b.kind, reaction, &b.severity, &ctx.user.id],
        )
        .await?;
    audit_standalone(&st.db, &Audit::new("chart.allergy", "success").by(&ctx).resource("patient", &id)).await?;
    Ok(created(json!({ "id": r.s("id") })))
}

async fn inactivate_allergy(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med2a:chart.write", res("allergy")).await?;
    simple_update(&st.db, &ctx, &id, "UPDATE allergy a SET status = 'inactive' FROM patient p WHERE a.id = $1 AND p.id = a.patient_id AND p.org_id = $2 AND a.status = 'active'", "Allergy", "chart.allergy_inactive").await
}

async fn simple_update(db: &Db, ctx: &Ctx, id: &str, sql: &str, what: &str, action: &str) -> ApiResult<Response> {
    if !is_uuid(id) {
        return Err(ApiError::not_found(what));
    }
    if db.exec(sql, &p![id, &ctx.org_id]).await? == 0 {
        return Err(ApiError::not_found(what));
    }
    audit_standalone(db, &Audit::new(action, "success").by(ctx).resource(&what.to_lowercase(), id)).await?;
    Ok(ok(json!({ "ok": true })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ConditionIn {
    name: String,
    #[serde(default)]
    icd_code: Option<String>,
    #[serde(default)]
    onset_date: Option<String>,
}

/// Add to the problem list unless the same active problem is already there; returns its id and whether it was new.
pub async fn ensure_condition(q: &Tx<'_>, ctx: &Ctx, patient_id: &str, name: &str, icd: Option<String>, onset: Option<String>) -> ApiResult<(String, bool)> {
    if let Some(r) = q.opt("SELECT id FROM condition WHERE patient_id = $1 AND status = 'active' AND lower(name) = lower($2)", &p![patient_id, name]).await? {
        return Ok((r.s("id"), false));
    }
    let r = q
        .one(
            "INSERT INTO condition (patient_id, name, icd_code, onset_date, recorded_by) VALUES ($1,$2,$3,$4,$5) RETURNING id",
            &p![patient_id, name, icd, onset, &ctx.user.id],
        )
        .await?;
    Ok((r.s("id"), true))
}

async fn add_condition(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<ConditionIn>, ApiError>) -> ApiResult<Response> {
    patient_row(&st.db, &ctx, &id).await?;
    chart_write(&st.db, &ctx, &id).await?;
    let b = take(body, "Invalid problem")?;
    let mut errs = vec![];
    let name = req_text(&mut errs, "name", &b.name, 2, 120);
    let icd = opt_text(&mut errs, "icdCode", &b.icd_code, 12).map(|c| c.to_uppercase());
    let onset = parse_date(&mut errs, "onsetDate", &b.onset_date);
    finish_checks("Invalid problem", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let (cid, new) = ensure_condition(&q, &ctx, &id, &name, icd, onset).await?;
    if !new {
        return Err(ApiError::conflict("duplicate_condition", "This problem is already on the list"));
    }
    append_audit(&q, &Audit::new("chart.condition", "success").by(&ctx).resource("patient", &id)).await?;
    q.commit().await?;
    Ok(created(json!({ "id": cid })))
}

async fn resolve_condition(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med2a:chart.write", res("condition")).await?;
    simple_update(&st.db, &ctx, &id,
        "UPDATE condition c SET status = 'resolved', resolved_at = now() FROM patient p WHERE c.id = $1 AND p.id = c.patient_id AND p.org_id = $2 AND c.status = 'active'",
        "Problem", "chart.condition_resolved").await
}

// ---------------- notes, immunizations ----------------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NoteIn {
    #[serde(default = "visit_kind")]
    kind: String,
    #[serde(default)]
    subjective: Option<String>,
    #[serde(default)]
    objective: Option<String>,
    #[serde(default)]
    assessment: Option<String>,
    #[serde(default)]
    plan: Option<String>,
    /// Diagnoses made at this visit — added to the problem list automatically.
    #[serde(default)]
    diagnoses: Vec<String>,
}

fn visit_kind() -> String {
    "visit".into()
}

async fn add_note(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<NoteIn>, ApiError>) -> ApiResult<Response> {
    patient_row(&st.db, &ctx, &id).await?;
    chart_write(&st.db, &ctx, &id).await?;
    let b = take(body, "Invalid note")?;
    let mut errs = vec![];
    check_enum(&mut errs, "kind", &b.kind, &["visit", "progress", "procedure", "discharge"]);
    let s = opt_text(&mut errs, "subjective", &b.subjective, 4000);
    let o = opt_text(&mut errs, "objective", &b.objective, 4000);
    let a = opt_text(&mut errs, "assessment", &b.assessment, 4000);
    let pl = opt_text(&mut errs, "plan", &b.plan, 4000);
    let dx: Vec<String> = b.diagnoses.iter().map(|d| d.trim().to_string()).filter(|d| !d.is_empty()).collect();
    for d in &dx {
        check_len(&mut errs, "diagnoses", d, 2, 120);
    }
    if s.is_none() && o.is_none() && a.is_none() && pl.is_none() && dx.is_empty() {
        errs.push("The note is empty".into());
    }
    if dx.len() > 10 {
        errs.push("diagnoses: at most 10".into());
    }
    finish_checks("Invalid note", errs)?;
    let assessment = match (a, dx.is_empty()) {
        (Some(a), true) => Some(a),
        (Some(a), false) => Some(format!("{a}\nDiagnoses: {}", dx.join("; "))),
        (None, false) => Some(format!("Diagnoses: {}", dx.join("; "))),
        (None, true) => None,
    };
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let visit = active_visit(&q, &ctx, &id).await?;
    let r = q
        .one(
            "INSERT INTO clinical_note (facility_id, patient_id, visit_id, unit_code, kind, subjective, objective, assessment, plan, recorded_by)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10) RETURNING id",
            &p![&ctx.facility_id, &id, visit.as_ref().map(|v| v.0.clone()), visit.as_ref().map(|v| v.1.clone()), &b.kind, s, o, assessment, pl, &ctx.user.id],
        )
        .await?;
    let mut added = vec![];
    for d in &dx {
        if ensure_condition(&q, &ctx, &id, d, None, None).await?.1 {
            added.push(d.clone());
        }
    }
    append_audit(&q, &Audit::new("chart.note", "success").by(&ctx).resource("patient", &id)).await?;
    q.commit().await?;
    Ok(created(json!({ "id": r.s("id"), "problemsAdded": added })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ImmunizationIn {
    vaccine: String,
    #[serde(default)]
    dose_no: Option<i64>,
    given_on: String,
    #[serde(default)]
    batch_no: Option<String>,
    #[serde(default)]
    next_due: Option<String>,
}

async fn add_immunization(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<ImmunizationIn>, ApiError>) -> ApiResult<Response> {
    let pt = patient_row(&st.db, &ctx, &id).await?;
    chart_write(&st.db, &ctx, &id).await?;
    let b = take(body, "Invalid vaccination")?;
    let mut errs = vec![];
    let vaccine = req_text(&mut errs, "vaccine", &b.vaccine, 2, 80);
    check_num(&mut errs, "doseNo", b.dose_no.map(|d| d as f64), 1.0, 10.0);
    let given = parse_date(&mut errs, "givenOn", &Some(b.given_on.clone()));
    if given.is_none() && errs.is_empty() {
        errs.push("givenOn: required".into());
    }
    let batch = opt_text(&mut errs, "batchNo", &b.batch_no, 40);
    let next = parse_date(&mut errs, "nextDue", &b.next_due);
    let today = chrono::Utc::now().date_naive().to_string();
    if given.as_deref().is_some_and(|g| g > today.as_str()) {
        errs.push("givenOn: cannot be in the future".into());
    }
    if let (Some(g), Some(n)) = (&given, &next) {
        if n <= g {
            errs.push("nextDue: must be after the date given".into());
        }
    }
    finish_checks("Invalid vaccination", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let r = q
        .one(
            "INSERT INTO immunization (patient_id, vaccine, dose_no, given_on, batch_no, next_due, recorded_by) VALUES ($1,$2,$3,$4,$5,$6,$7) RETURNING id",
            &p![&id, &vaccine, b.dose_no, given, batch, next.clone(), &ctx.user.id],
        )
        .await?;
    // The next dose becomes a reminder to the patient the day before (if a phone number is known).
    let mut reminder = false;
    if let (Some(n), Some(phone)) = (&next, pt.os("phone")) {
        crate::modules::messages::queue_message(
            &q, &ctx, &id, &phone, "follow_up", Some(&r.s("id")),
            &format!("Reminder: {} is due for the next dose of {vaccine} on {n}. Please visit the hospital.", pt.s("label")),
            crate::modules::messages::day_before_9am(n),
        )
        .await?;
        reminder = true;
    }
    append_audit(&q, &Audit::new("chart.immunization", "success").by(&ctx).resource("patient", &id)).await?;
    q.commit().await?;
    Ok(created(json!({ "id": r.s("id"), "reminderQueued": reminder })))
}

// ---------------- flags, tasks ----------------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct FlagIn {
    kind: String,
    #[serde(default)]
    note: Option<String>,
}

const FLAG_KINDS: &[&str] = &["dnr", "isolation", "fall_risk", "violence_risk", "vip", "pregnant", "other"];

async fn add_flag(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<FlagIn>, ApiError>) -> ApiResult<Response> {
    patient_row(&st.db, &ctx, &id).await?;
    chart_write(&st.db, &ctx, &id).await?;
    let b = take(body, "Invalid flag")?;
    let mut errs = vec![];
    check_enum(&mut errs, "kind", &b.kind, FLAG_KINDS);
    let note = opt_text(&mut errs, "note", &b.note, 200);
    if b.kind == "other" && note.is_none() {
        errs.push("note: say what the alert is".into());
    }
    finish_checks("Invalid flag", errs)?;
    if b.kind != "other" && st.db.opt("SELECT 1 AS x FROM patient_flag WHERE patient_id = $1 AND kind = $2 AND cleared_at IS NULL", &p![&id, &b.kind]).await?.is_some() {
        return Err(ApiError::conflict("duplicate_flag", "This alert is already on the patient"));
    }
    let r = st.db.one("INSERT INTO patient_flag (patient_id, kind, note, raised_by) VALUES ($1,$2,$3,$4) RETURNING id", &p![&id, &b.kind, note, &ctx.user.id]).await?;
    audit_standalone(&st.db, &Audit::new("chart.flag", "success").by(&ctx).resource("patient", &id).details(json!({ "kind": b.kind }))).await?;
    Ok(created(json!({ "id": r.s("id") })))
}

async fn clear_flag(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med2a:chart.write", res("patient_flag")).await?;
    if !is_uuid(&id) {
        return Err(ApiError::not_found("Alert"));
    }
    let n = st
        .db
        .exec(
            "UPDATE patient_flag f SET cleared_at = now(), cleared_by = $3 FROM patient p WHERE f.id = $1 AND p.id = f.patient_id AND p.org_id = $2 AND f.cleared_at IS NULL",
            &p![&id, &ctx.org_id, &ctx.user.id],
        )
        .await?;
    if n == 0 {
        return Err(ApiError::not_found("Alert"));
    }
    audit_standalone(&st.db, &Audit::new("chart.flag_clear", "success").by(&ctx).resource("patient_flag", &id)).await?;
    Ok(ok(json!({ "ok": true })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TaskIn {
    title: String,
    #[serde(default)]
    due_at: Option<String>,
    #[serde(default)]
    priority: Option<String>,
}

async fn add_task(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<TaskIn>, ApiError>) -> ApiResult<Response> {
    patient_row(&st.db, &ctx, &id).await?;
    chart_write(&st.db, &ctx, &id).await?;
    let b = take(body, "Invalid to-do")?;
    let mut errs = vec![];
    let title = req_text(&mut errs, "title", &b.title, 3, 200);
    let pr = b.priority.clone().unwrap_or_else(|| "routine".into());
    check_enum(&mut errs, "priority", &pr, &["routine", "urgent"]);
    let due = match b.due_at.as_deref().filter(|d| !d.is_empty()) {
        Some(d) => match parse_time(d) {
            Some(t) => Some(crate::platform::audit::iso_ms(t)),
            None => {
                errs.push("dueAt: not a valid time".into());
                None
            }
        },
        None => None,
    };
    finish_checks("Invalid to-do", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let visit = active_visit(&q, &ctx, &id).await?;
    let r = q
        .one(
            "INSERT INTO clinical_task (facility_id, patient_id, title, due_at, unit_code, priority, created_by) VALUES ($1,$2,$3,$4,$5,$6,$7) RETURNING id",
            &p![&ctx.facility_id, &id, &title, due, visit.map(|v| v.1), &pr, &ctx.user.id],
        )
        .await?;
    append_audit(&q, &Audit::new("chart.task", "success").by(&ctx).resource("patient", &id)).await?;
    q.commit().await?;
    Ok(created(json!({ "id": r.s("id") })))
}

#[derive(Deserialize)]
struct TasksQuery {
    unit: Option<String>,
}

/// Open clinical to-dos at this facility (optionally for one section), most urgent first.
async fn open_tasks(State(st): St, Extension(ctx): Cx, Query(qs): Query<TasksQuery>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med2a:chart.write", res("clinical_task")).await?;
    let rows = st
        .db
        .rows(
            &format!(
                r#"SELECT t.id, t.title, t.due_at AS "dueAt", t.priority, t.source, t.unit_code AS "unitCode", t.created_at AS "createdAt",
                          p.id AS "patientId", {PATIENT_LABEL} AS "patientLabel", p.uhid
                     FROM clinical_task t JOIN patient p ON p.id = t.patient_id
                    WHERE t.facility_id = $1 AND t.done_at IS NULL AND ($2::text IS NULL OR t.unit_code = $2)
                    ORDER BY t.priority DESC, t.due_at NULLS LAST, t.created_at LIMIT 200"#
            ),
            &p![&ctx.facility_id, qs.unit.filter(|u| !u.is_empty())],
        )
        .await?;
    Ok(ok(json!({ "tasks": rows })))
}

async fn task_done(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med2a:chart.write", res("clinical_task")).await?;
    if !is_uuid(&id) {
        return Err(ApiError::not_found("To-do"));
    }
    let n = st
        .db
        .exec("UPDATE clinical_task SET done_at = now(), done_by = $3 WHERE id = $1 AND facility_id = $2 AND done_at IS NULL", &p![&id, &ctx.facility_id, &ctx.user.id])
        .await?;
    if n == 0 {
        return Err(ApiError::not_found("To-do"));
    }
    audit_standalone(&st.db, &Audit::new("chart.task_done", "success").by(&ctx).resource("clinical_task", &id)).await?;
    Ok(ok(json!({ "ok": true })))
}

// ---------------- body map ----------------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct MarkIn {
    view: String,
    x: f64,
    y: f64,
    label: String,
}

async fn add_mark(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<MarkIn>, ApiError>) -> ApiResult<Response> {
    patient_row(&st.db, &ctx, &id).await?;
    chart_write(&st.db, &ctx, &id).await?;
    let b = take(body, "Invalid mark")?;
    let mut errs = vec![];
    check_enum(&mut errs, "view", &b.view, &["front", "back"]);
    check_num(&mut errs, "x", Some(b.x), 0.0, 100.0);
    check_num(&mut errs, "y", Some(b.y), 0.0, 100.0);
    let label = req_text(&mut errs, "label", &b.label, 2, 120);
    finish_checks("Invalid mark", errs)?;
    let r = st
        .db
        .one(
            "INSERT INTO body_mark (patient_id, view, x_pct, y_pct, label, recorded_by) VALUES ($1,$2,$3,$4,$5,$6) RETURNING id",
            &p![&id, &b.view, (b.x * 100.0).round() / 100.0, (b.y * 100.0).round() / 100.0, &label, &ctx.user.id],
        )
        .await?;
    audit_standalone(&st.db, &Audit::new("chart.mark", "success").by(&ctx).resource("patient", &id)).await?;
    Ok(created(json!({ "id": r.s("id") })))
}

async fn remove_mark(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med2a:chart.write", res("body_mark")).await?;
    simple_update(&st.db, &ctx, &id,
        "UPDATE body_mark m SET removed_at = now() FROM patient p WHERE m.id = $1 AND p.id = m.patient_id AND p.org_id = $2 AND m.removed_at IS NULL",
        "Mark", "chart.mark_removed").await
}

// ---------------- adverse drug reactions ----------------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReactionIn {
    drug: String,
    reaction: String,
    severity: String,
    #[serde(default)]
    onset_date: Option<String>,
    action: String,
    #[serde(default)]
    outcome: Option<String>,
}

async fn add_reaction(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<ReactionIn>, ApiError>) -> ApiResult<Response> {
    patient_row(&st.db, &ctx, &id).await?;
    chart_write(&st.db, &ctx, &id).await?;
    let b = take(body, "Invalid reaction report")?;
    let mut errs = vec![];
    let drug = req_text(&mut errs, "drug", &b.drug, 2, 80);
    let reaction = req_text(&mut errs, "reaction", &b.reaction, 3, 300);
    check_enum(&mut errs, "severity", &b.severity, &["mild", "moderate", "severe", "life_threatening"]);
    check_enum(&mut errs, "action", &b.action, &["none", "dose_reduced", "stopped", "treated"]);
    let outcome = b.outcome.clone().unwrap_or_else(|| "unknown".into());
    check_enum(&mut errs, "outcome", &outcome, &["recovered", "recovering", "not_recovered", "fatal", "unknown"]);
    let onset = parse_date(&mut errs, "onsetDate", &b.onset_date);
    finish_checks("Invalid reaction report", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let r = q
        .one(
            "INSERT INTO adverse_reaction (facility_id, patient_id, drug, reaction, severity, onset_date, action, outcome, reported_by)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9) RETURNING id",
            &p![&ctx.facility_id, &id, &drug, &reaction, &b.severity, onset, &b.action, &outcome, &ctx.user.id],
        )
        .await?;
    // A moderate or worse reaction is also recorded as a drug allergy, so the next prescription is checked.
    let mut allergy_added = false;
    if b.severity != "mild"
        && q.opt("SELECT 1 AS x FROM allergy WHERE patient_id = $1 AND status = 'active' AND lower(allergen) = lower($2)", &p![&id, &drug]).await?.is_none()
    {
        let sev = if b.severity == "moderate" { "moderate" } else { "severe" };
        q.exec(
            "INSERT INTO allergy (patient_id, allergen, kind, reaction, severity, recorded_by) VALUES ($1,$2,'drug',$3,$4,$5)",
            &p![&id, &drug, reaction.chars().take(200).collect::<String>(), sev, &ctx.user.id],
        )
        .await?;
        allergy_added = true;
    }
    append_audit(&q, &Audit::new("chart.adverse_reaction", "success").by(&ctx).resource("patient", &id)).await?;
    q.commit().await?;
    Ok(created(json!({ "id": r.s("id"), "allergyAdded": allergy_added })))
}

/// Reactions reported at this facility (pharmacovigilance list).
async fn reactions(State(st): St, Extension(ctx): Cx) -> ApiResult<Response> {
    if !ctx.has("Adm4d:dispense") {
        require_permission(&st.db, &ctx, "Med2a:chart.write", res("adverse_reaction")).await?;
    }
    let rows = st
        .db
        .rows(
            &format!(
                r#"SELECT r.id, r.drug, r.reaction, r.severity, r.onset_date AS "onsetDate", r.action, r.outcome, r.reported_at AS "reportedAt",
                          u.display_name AS "reportedBy", p.id AS "patientId", {PATIENT_LABEL} AS "patientLabel", p.uhid
                     FROM adverse_reaction r JOIN app_user u ON u.id = r.reported_by JOIN patient p ON p.id = r.patient_id
                    WHERE r.facility_id = $1 ORDER BY r.reported_at DESC LIMIT 200"#
            ),
            &p![&ctx.facility_id],
        )
        .await?;
    Ok(ok(json!({ "reactions": rows })))
}

// ---------------- attached files ----------------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AttachIn {
    file_name: String,
    mime_type: String,
    data_base64: String,
    #[serde(default)]
    caption: Option<String>,
}

const ALLOWED_MIME: &[&str] = &["image/jpeg", "image/png", "image/webp", "application/pdf", "text/plain"];

pub fn mime_for(file_name: &str) -> Option<&'static str> {
    let ext = file_name.rsplit('.').next()?.to_lowercase();
    Some(match ext.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "webp" => "image/webp",
        "pdf" => "application/pdf",
        "txt" => "text/plain",
        _ => return None,
    })
}

async fn add_attachment(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<AttachIn>, ApiError>) -> ApiResult<Response> {
    patient_row(&st.db, &ctx, &id).await?;
    chart_write(&st.db, &ctx, &id).await?;
    let b = take(body, "Invalid file")?;
    let mut errs = vec![];
    let name = req_text(&mut errs, "fileName", &b.file_name, 1, 120);
    check_enum(&mut errs, "mimeType", &b.mime_type, ALLOWED_MIME);
    let caption = opt_text(&mut errs, "caption", &b.caption, 200);
    finish_checks("Invalid file", errs)?;
    let bytes = base64::engine::general_purpose::STANDARD.decode(b.data_base64.trim()).map_err(|_| ApiError::bad_request("The file could not be read"))?;
    if bytes.is_empty() || bytes.len() > 4 * 1_048_576 {
        return Err(ApiError::bad_request("Files must be smaller than 4 MB"));
    }
    // The content must match its stated type (stops a renamed program being stored as a "photo").
    let sniff_ok = match b.mime_type.as_str() {
        "image/jpeg" => bytes.starts_with(&[0xFF, 0xD8, 0xFF]),
        "image/png" => bytes.starts_with(&[0x89, b'P', b'N', b'G']),
        "image/webp" => bytes.len() > 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP",
        "application/pdf" => bytes.starts_with(b"%PDF"),
        _ => std::str::from_utf8(&bytes).is_ok(),
    };
    if !sniff_ok {
        return Err(ApiError::bad_request("The file's content does not match its type"));
    }
    let r = st
        .db
        .one(
            "INSERT INTO patient_attachment (patient_id, file_name, mime_type, size_bytes, data_base64, caption, uploaded_by) VALUES ($1,$2,$3,$4,$5,$6,$7) RETURNING id",
            &p![&id, &name, &b.mime_type, bytes.len() as i64, base64::engine::general_purpose::STANDARD.encode(&bytes), caption, &ctx.user.id],
        )
        .await?;
    audit_standalone(&st.db, &Audit::new("chart.attachment", "success").by(&ctx).resource("patient", &id).details(json!({ "bytes": bytes.len() }))).await?;
    Ok(created(json!({ "id": r.s("id") })))
}

async fn attachment(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    if !is_uuid(&id) {
        return Err(ApiError::not_found("File"));
    }
    let a = st
        .db
        .opt(
            r#"SELECT a.id, a.patient_id AS "patientId", a.file_name AS "fileName", a.mime_type AS "mimeType", a.size_bytes AS "sizeBytes",
                      a.data_base64 AS "dataBase64", a.caption
                 FROM patient_attachment a JOIN patient p ON p.id = a.patient_id WHERE a.id = $1 AND p.org_id = $2 AND a.deleted_at IS NULL"#,
            &p![&id, &ctx.org_id],
        )
        .await?
        .ok_or_else(|| ApiError::not_found("File"))?;
    chart_read(&st.db, &ctx, &a.s("patientId")).await?;
    audit_standalone(&st.db, &Audit::new("chart.attachment_read", "success").by(&ctx).resource("patient_attachment", &id)).await?;
    Ok(ok(a))
}

async fn delete_attachment(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med2a:chart.write", res("patient_attachment")).await?;
    simple_update(&st.db, &ctx, &id,
        "UPDATE patient_attachment a SET deleted_at = now() FROM patient p WHERE a.id = $1 AND p.id = a.patient_id AND p.org_id = $2 AND a.deleted_at IS NULL",
        "File", "chart.attachment_delete").await
}

// ---------------- find in chart ----------------

#[derive(Deserialize)]
struct SearchQ {
    q: Option<String>,
}

/// Find words anywhere in one patient's chart: notes, problems, allergies, results, orders, forms, files.
async fn search(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, Query(qs): Query<SearchQ>) -> ApiResult<Response> {
    patient_row(&st.db, &ctx, &id).await?;
    chart_read(&st.db, &ctx, &id).await?;
    let q = qs.q.unwrap_or_default().trim().chars().take(80).collect::<String>();
    if q.chars().count() < 2 {
        return Ok(ok(json!({ "hits": [] })));
    }
    let like = format!("%{}%", q.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
    let hits = st
        .db
        .rows(
            r#"SELECT * FROM (
                 SELECT 'note' AS kind, n.recorded_at AS at, concat_ws(' · ', n.subjective, n.objective, n.assessment, n.plan) AS text FROM clinical_note n
                  WHERE n.patient_id = $1 AND concat_ws(' ', n.subjective, n.objective, n.assessment, n.plan) ILIKE $2
                 UNION ALL SELECT 'problem', c.recorded_at, c.name || COALESCE(' (' || c.icd_code || ')', '') || ' — ' || c.status FROM condition c
                  WHERE c.patient_id = $1 AND (c.name ILIKE $2 OR COALESCE(c.icd_code, '') ILIKE $2)
                 UNION ALL SELECT 'allergy', a.recorded_at, a.allergen || COALESCE(': ' || a.reaction, '') || ' — ' || a.severity FROM allergy a
                  WHERE a.patient_id = $1 AND (a.allergen ILIKE $2 OR COALESCE(a.reaction, '') ILIKE $2)
                 UNION ALL SELECT 'result', r.entered_at, r.component_name || ': ' || COALESCE(r.value_num::text, r.value_text) || COALESCE(' ' || r.unit, '') || ' (' || r.flag || ')'
                   FROM lab_result r JOIN clinical_order o ON o.id = r.order_id WHERE o.patient_id = $1 AND (r.component_name ILIKE $2 OR o.name ILIKE $2 OR COALESCE(r.value_text, '') ILIKE $2)
                 UNION ALL SELECT 'imaging', i.reported_at, o.name || ': ' || i.impression FROM imaging_report i JOIN clinical_order o ON o.id = i.order_id
                  WHERE o.patient_id = $1 AND (o.name ILIKE $2 OR i.findings ILIKE $2 OR i.impression ILIKE $2)
                 UNION ALL SELECT 'order', o.ordered_at, o.name || ' — ' || o.status FROM clinical_order o WHERE o.patient_id = $1 AND o.name ILIKE $2
                 UNION ALL SELECT 'form', f.entered_at, d.name || ': ' || f.answers::text FROM form_response f JOIN form_def d ON d.id = f.form_id
                  WHERE f.patient_id = $1 AND (d.name ILIKE $2 OR f.answers::text ILIKE $2)
                 UNION ALL SELECT 'file', a.uploaded_at, a.file_name || COALESCE(' — ' || a.caption, '') FROM patient_attachment a
                  WHERE a.patient_id = $1 AND a.deleted_at IS NULL AND (a.file_name ILIKE $2 OR COALESCE(a.caption, '') ILIKE $2)
               ) h ORDER BY at DESC LIMIT 50"#,
            &p![&id, &like],
        )
        .await?;
    audit_standalone(&st.db, &Audit::new("chart.search", "success").by(&ctx).resource("patient", &id).details(json!({ "results": hits.len() }))).await?;
    Ok(ok(json!({ "hits": hits })))
}
