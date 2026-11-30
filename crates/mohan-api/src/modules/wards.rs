//! Wards and beds (features modelled on the OpenMRS ward app and bed management): the ward view of a section
//! (beds with their occupants, patients without a bed, pending admission requests), admitting from a request
//! (the ED "admit" decision), assigning and swapping beds, ward notes, and setting up bed types and beds.
//! Discharge and transfer to another section reuse placement (close / Send to), which free the bed.
use crate::app::{AppState, Body_, Cx, St, created, ok, take};
use crate::db::{RowExt, Tx};
use crate::error::{ApiError, ApiResult};
use crate::modules::ed_common::*;
use crate::modules::visits::move_in_tx;
use crate::p;
use crate::platform::audit::{Audit, append_audit};
use crate::platform::authz::{require_permission, res, res_id};
use crate::platform::context::Ctx;
use axum::extract::Path;
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Extension, Router, extract::State};
use mohan_core::clinical::{emergency_presentation, is_patient_unit};
use mohan_core::{QueueAccess, queue_permission};
use serde::Deserialize;
use serde_json::json;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/v1/units/{code}/ward", get(ward))
        .route("/v1/admissions/{id}/admit", post(admit))
        .route("/v1/admissions/{id}/cancel", post(cancel_request))
        .route("/v1/beds/{id}/assign", post(assign))
        .route("/v1/visits/{id}/notes", post(add_note))
        .route("/v1/beds/config", get(config))
        .route("/v1/beds", post(create_bed))
        .route("/v1/beds/{id}", post(update_bed))
        .route("/v1/bed-types", post(create_type))
}

async fn require_unit(st: &AppState, ctx: &Ctx, unit: &str, kind: QueueAccess, id: &str) -> ApiResult<()> {
    if kind == QueueAccess::View && ctx.has("Adm3c:task.read_all") {
        return Ok(());
    }
    require_permission(&st.db, ctx, &queue_permission(unit, kind), res_id("unit", id)).await.map(|_| ())
}

/// Record an admission request when a doctor decides to admit from the ED (called inside the disposition).
pub(crate) async fn request_admission(q: &Tx<'_>, ctx: &Ctx, episode_id: &str, target: &str, note: &str) -> ApiResult<()> {
    if !is_patient_unit(target) || emergency_presentation(target).is_some() {
        return Err(ApiError::bad_request("admitTo: choose an Inpatients (or other non-emergency) section"));
    }
    if let Some(v) = q.opt("SELECT id FROM patient_visit WHERE ed_episode_id = $1 AND status = 'active'", &p![episode_id]).await? {
        q.exec(
            "INSERT INTO admission_request (facility_id, visit_id, ed_episode_id, target_unit, note, requested_by) VALUES ($1,$2,$3,$4,$5,$6)
             ON CONFLICT (visit_id) WHERE status = 'pending' DO UPDATE SET target_unit = EXCLUDED.target_unit, note = EXCLUDED.note",
            &p![&ctx.facility_id, v.s("id"), episode_id, target, note, &ctx.user.id],
        )
        .await?;
    }
    Ok(())
}

/// The ward: its beds (with who is in them), patients here without a bed, and admission requests for it.
async fn ward(State(st): St, Extension(ctx): Cx, Path(code): Path<String>) -> ApiResult<Response> {
    if !is_patient_unit(&code) {
        return Err(ApiError::not_found("Section"));
    }
    require_unit(&st, &ctx, &code, QueueAccess::View, &code).await?;
    let beds = st
        .db
        .rows(
            &format!(
                r#"SELECT b.id, b.label, b.bed_type AS "bedType", t.name AS "typeName", b.tags, b.row_no AS "row", b.col_no AS "col",
                          v.id AS "visitId", v.version AS "visitVersion", ba.assigned_at AS "since", p.id AS "patientId", p.uhid,
                          {PATIENT_LABEL} AS "patientLabel", p.sex_admin AS sex, p.age_estimate_years::float AS "ageYears", v.reason,
                          (SELECT n.text FROM ward_note n WHERE n.visit_id = v.id ORDER BY n.at DESC LIMIT 1) AS "lastNote"
                     FROM bed b JOIN bed_type t ON t.code = b.bed_type
                     LEFT JOIN bed_assignment ba ON ba.bed_id = b.id AND ba.released_at IS NULL
                     LEFT JOIN patient_visit v ON v.id = ba.visit_id
                     LEFT JOIN patient p ON p.id = v.patient_id
                    WHERE b.facility_id = $1 AND b.unit_code = $2 AND b.active
                    ORDER BY b.row_no, b.col_no, b.label"#
            ),
            &p![&ctx.facility_id, &code],
        )
        .await?;
    let unplaced = st
        .db
        .rows(
            &format!(
                r#"SELECT v.id AS "visitId", v.version AS "visitVersion", v.unit_since AS "since", v.reason, p.id AS "patientId", p.uhid,
                          {PATIENT_LABEL} AS "patientLabel", p.sex_admin AS sex, p.age_estimate_years::float AS "ageYears",
                          (SELECT n.text FROM ward_note n WHERE n.visit_id = v.id ORDER BY n.at DESC LIMIT 1) AS "lastNote"
                     FROM patient_visit v JOIN patient p ON p.id = v.patient_id
                    WHERE v.facility_id = $1 AND v.unit_code = $2 AND v.status = 'active'
                      AND NOT EXISTS (SELECT 1 FROM bed_assignment ba WHERE ba.visit_id = v.id AND ba.released_at IS NULL)
                    ORDER BY v.unit_since"#
            ),
            &p![&ctx.facility_id, &code],
        )
        .await?;
    let requests = st
        .db
        .rows(
            &format!(
                r#"SELECT r.id, r.version, r.note, r.requested_at AS "requestedAt", u.display_name AS "requestedBy", v.unit_code AS "fromUnit",
                          p.id AS "patientId", p.uhid, {PATIENT_LABEL} AS "patientLabel", p.sex_admin AS sex, p.age_estimate_years::float AS "ageYears",
                          e.triage_category AS "triageCategory"
                     FROM admission_request r JOIN patient_visit v ON v.id = r.visit_id JOIN patient p ON p.id = v.patient_id
                     JOIN app_user u ON u.id = r.requested_by LEFT JOIN ed_episode e ON e.id = r.ed_episode_id
                    WHERE r.facility_id = $1 AND r.target_unit = $2 AND r.status = 'pending'
                    ORDER BY r.requested_at"#
            ),
            &p![&ctx.facility_id, &code],
        )
        .await?;
    let free = beds.iter().filter(|b| b.os("visitId").is_none()).count();
    Ok(ok(json!({
        "unit": code, "beds": beds, "unplaced": unplaced, "requests": requests,
        "summary": { "beds": beds.len(), "free": free, "occupied": beds.len() - free, "patients": beds.len() - free + unplaced.len(), "requests": requests.len() },
    })))
}

/// Lock a bed of this facility that is active and free; returns its section.
async fn free_bed(q: &Tx<'_>, ctx: &Ctx, bed_id: &str) -> ApiResult<serde_json::Value> {
    if !is_uuid(bed_id) {
        return Err(ApiError::not_found("Bed"));
    }
    let b = q
        .opt("SELECT * FROM bed WHERE id = $1 AND facility_id = $2 FOR UPDATE", &p![bed_id, &ctx.facility_id])
        .await?
        .ok_or_else(|| ApiError::not_found("Bed"))?;
    if !b.b("active") {
        return Err(ApiError::unprocessable("bed_inactive", "This bed is out of use"));
    }
    if q.opt("SELECT 1 AS x FROM bed_assignment WHERE bed_id = $1 AND released_at IS NULL", &p![bed_id]).await?.is_some() {
        return Err(ApiError::conflict("bed_occupied", format!("Bed {} is occupied", b.s("label"))));
    }
    Ok(b)
}

async fn put_in_bed(q: &Tx<'_>, ctx: &Ctx, bed_id: &str, visit_id: &str) -> ApiResult<()> {
    q.exec("UPDATE bed_assignment SET released_at = now() WHERE visit_id = $1 AND released_at IS NULL", &p![visit_id]).await?;
    q.exec("INSERT INTO bed_assignment (bed_id, visit_id, assigned_by) VALUES ($1,$2,$3)", &p![bed_id, visit_id, &ctx.user.id]).await?;
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Admit {
    expected_version: i64,
    #[serde(default)]
    bed_id: Option<String>,
}

/// Admit from a request: the patient moves into the ward (leaving the ED, whose decision is already made)
/// and, if chosen, into a bed.
async fn admit(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<Admit>, ApiError>) -> ApiResult<Response> {
    let b = take(body, "Invalid admission")?;
    if !is_uuid(&id) {
        return Err(ApiError::not_found("Admission request"));
    }
    let mut conn = st.db.conn().await?;
    let q = conn.begin().await?;
    let r = q
        .opt("SELECT * FROM admission_request WHERE id = $1 AND facility_id = $2 FOR UPDATE", &p![&id, &ctx.facility_id])
        .await?
        .ok_or_else(|| ApiError::not_found("Admission request"))?;
    let target = r.s("target_unit");
    require_unit(&st, &ctx, &target, QueueAccess::Work, &id).await?;
    if r.s("status") != "pending" {
        return Err(ApiError::conflict("request_closed", "This admission request has already been dealt with"));
    }
    if r.i("version") != b.expected_version {
        return Err(ApiError::conflict("version_conflict", "The request changed; reload and retry"));
    }
    let bed = match &b.bed_id {
        Some(bid) => {
            let bed = free_bed(&q, &ctx, bid).await?;
            if bed.s("unit_code") != target {
                return Err(ApiError::bad_request("That bed is in another section"));
            }
            Some(bed)
        }
        None => None,
    };
    let v = q
        .opt(&format!("SELECT v.*, p.uhid, {PATIENT_LABEL} AS patient_label FROM patient_visit v JOIN patient p ON p.id = v.patient_id WHERE v.id = $1 FOR UPDATE OF v"), &p![r.s("visit_id")])
        .await?
        .ok_or_else(|| ApiError::not_found("Patient placement"))?;
    if v.s("status") != "active" {
        return Err(ApiError::conflict("visit_closed", "This patient has already left"));
    }
    let vid = v.s("id");
    let mut notes = vec![];
    if v.s("unit_code") != target {
        let (_, n, _) = move_in_tx(&q, &ctx, &v, &target, Some("Admitted".into())).await?;
        notes.extend(n);
    }
    if let Some(bed) = &bed {
        put_in_bed(&q, &ctx, &bed.s("id"), &vid).await?;
        notes.push(format!("Bed {}", bed.s("label")));
    }
    q.exec(
        "UPDATE admission_request SET status = 'admitted', decided_by = $2, decided_at = now(), version = version + 1 WHERE id = $1",
        &p![&id, &ctx.user.id],
    )
    .await?;
    append_audit(&q, &Audit::new("ward.admit", "success").by(&ctx).resource("patient_visit", &vid)
        .details(json!({ "unit": target, "bed": bed.as_ref().map(|b| b.s("label")) }))).await?;
    q.commit().await?;
    Ok(ok(json!({ "visitId": vid, "unitCode": target, "notes": notes })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CancelRequest {
    expected_version: i64,
    reason: String,
}

async fn cancel_request(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<CancelRequest>, ApiError>) -> ApiResult<Response> {
    let b = take(body, "Invalid cancellation")?;
    let reason = b.reason.trim().to_string();
    if reason.chars().count() < 2 || !is_uuid(&id) {
        return Err(ApiError::bad_request("Give a reason"));
    }
    let mut conn = st.db.conn().await?;
    let q = conn.begin().await?;
    let r = q
        .opt("SELECT * FROM admission_request WHERE id = $1 AND facility_id = $2 FOR UPDATE", &p![&id, &ctx.facility_id])
        .await?
        .ok_or_else(|| ApiError::not_found("Admission request"))?;
    require_unit(&st, &ctx, &r.s("target_unit"), QueueAccess::Work, &id).await?;
    if r.s("status") != "pending" || r.i("version") != b.expected_version {
        return Err(ApiError::conflict("request_closed", "This admission request changed or was already dealt with"));
    }
    q.exec(
        "UPDATE admission_request SET status = 'cancelled', cancel_reason = $2, decided_by = $3, decided_at = now(), version = version + 1 WHERE id = $1",
        &p![&id, &reason, &ctx.user.id],
    )
    .await?;
    append_audit(&q, &Audit::new("ward.request_cancel", "success").by(&ctx).resource("admission_request", &id).reason(Some(reason))).await?;
    q.commit().await?;
    Ok(ok(json!({ "id": id, "status": "cancelled" })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Assign {
    visit_id: String,
}

/// Put a patient who is in the bed's section into that bed (from no bed, or moving from another bed).
async fn assign(State(st): St, Extension(ctx): Cx, Path(bed_id): Path<String>, body: Result<Body_<Assign>, ApiError>) -> ApiResult<Response> {
    let b = take(body, "Invalid bed assignment")?;
    let mut conn = st.db.conn().await?;
    let q = conn.begin().await?;
    let bed = free_bed(&q, &ctx, &bed_id).await?;
    let unit = bed.s("unit_code");
    require_unit(&st, &ctx, &unit, QueueAccess::Work, &bed_id).await?;
    if !is_uuid(&b.visit_id) {
        return Err(ApiError::not_found("Patient placement"));
    }
    let v = q
        .opt("SELECT * FROM patient_visit WHERE id = $1 AND facility_id = $2 FOR UPDATE", &p![&b.visit_id, &ctx.facility_id])
        .await?
        .ok_or_else(|| ApiError::not_found("Patient placement"))?;
    if v.s("status") != "active" || v.s("unit_code") != unit {
        return Err(ApiError::unprocessable("not_in_ward", "Only a patient who is in this section can be given one of its beds"));
    }
    put_in_bed(&q, &ctx, &bed.s("id"), &b.visit_id).await?;
    append_audit(&q, &Audit::new("ward.bed_assign", "success").by(&ctx).resource("patient_visit", &b.visit_id).details(json!({ "bed": bed.s("label") })))
        .await?;
    q.commit().await?;
    Ok(ok(json!({ "bedId": bed.s("id"), "label": bed.s("label"), "visitId": b.visit_id })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Note {
    text: String,
}

async fn add_note(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<Note>, ApiError>) -> ApiResult<Response> {
    let b = take(body, "Invalid note")?;
    let text = b.text.trim().to_string();
    let mut errs = vec![];
    check_len(&mut errs, "text", &text, 2, 2000);
    finish_checks("Invalid note", errs)?;
    if !is_uuid(&id) {
        return Err(ApiError::not_found("Patient placement"));
    }
    let mut conn = st.db.conn().await?;
    let q = conn.begin().await?;
    let v = q
        .opt("SELECT unit_code, status FROM patient_visit WHERE id = $1 AND facility_id = $2", &p![&id, &ctx.facility_id])
        .await?
        .ok_or_else(|| ApiError::not_found("Patient placement"))?;
    require_unit(&st, &ctx, &v.s("unit_code"), QueueAccess::Work, &id).await?;
    if v.s("status") != "active" {
        return Err(ApiError::conflict("visit_closed", "This patient has already left"));
    }
    q.exec("INSERT INTO ward_note (visit_id, text, author_id) VALUES ($1,$2,$3)", &p![&id, &text, &ctx.user.id]).await?;
    append_audit(&q, &Audit::new("ward.note", "success").by(&ctx).resource("patient_visit", &id)).await?;
    q.commit().await?;
    Ok(created(json!({ "ok": true })))
}

// ---------------- Bed set-up ----------------
async fn config(State(st): St, Extension(ctx): Cx) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med3a:bed.configure", res("bed")).await?;
    let types = st.db.rows("SELECT code, name FROM bed_type ORDER BY name", &[]).await?;
    let beds = st
        .db
        .rows(
            r#"SELECT b.id, b.unit_code AS "unitCode", b.label, b.bed_type AS "bedType", b.tags, b.row_no AS "row", b.col_no AS "col", b.active,
                      EXISTS (SELECT 1 FROM bed_assignment ba WHERE ba.bed_id = b.id AND ba.released_at IS NULL) AS occupied
                 FROM bed b WHERE b.facility_id = $1 ORDER BY b.unit_code, b.row_no, b.col_no, b.label"#,
            &p![&ctx.facility_id],
        )
        .await?;
    Ok(ok(json!({ "types": types, "beds": beds })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BedIn {
    #[serde(default)]
    unit_code: Option<String>,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    bed_type: Option<String>,
    #[serde(default)]
    tags: Option<Vec<String>>,
    #[serde(default)]
    row: Option<i64>,
    #[serde(default)]
    col: Option<i64>,
    #[serde(default)]
    active: Option<bool>,
}

fn check_bed(b: &BedIn, errs: &mut Vec<String>) {
    if let Some(u) = &b.unit_code {
        if !is_patient_unit(u) || emergency_presentation(u).is_some() {
            errs.push("unitCode: beds belong to Outpatients, Inpatients or Diagnostics sections".into());
        }
    }
    if let Some(l) = &b.label {
        check_len(errs, "label", l, 1, 20);
    }
    if let Some(t) = &b.tags {
        if t.len() > 8 || t.iter().any(|x| x.trim().is_empty() || x.chars().count() > 30) {
            errs.push("tags: up to 8 short tags".into());
        }
    }
    for (k, v) in [("row", b.row), ("col", b.col)] {
        if v.is_some_and(|x| !(1..=50).contains(&x)) {
            errs.push(format!("{k}: 1–50"));
        }
    }
}

async fn create_bed(State(st): St, Extension(ctx): Cx, body: Result<Body_<BedIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med3a:bed.configure", res("bed")).await?;
    let b = take(body, "Invalid bed")?;
    let mut errs = vec![];
    if b.unit_code.is_none() || b.label.is_none() || b.bed_type.is_none() {
        errs.push("unitCode, label and bedType are required".into());
    }
    check_bed(&b, &mut errs);
    finish_checks("Invalid bed", errs)?;
    let tags: Vec<String> = b.tags.clone().unwrap_or_default().iter().map(|t| t.trim().to_string()).collect();
    let r = st
        .db
        .opt(
            "INSERT INTO bed (facility_id, unit_code, label, bed_type, tags, row_no, col_no) VALUES ($1,$2,$3,$4,$5,$6,$7)
             ON CONFLICT (facility_id, label) DO NOTHING RETURNING id",
            &[(&ctx.facility_id).into(), b.unit_code.clone().into(), b.label.clone().map(|l| l.trim().to_string()).into(), b.bed_type.clone().into(),
              crate::db::P::arr(&tags), b.row.unwrap_or(1).into(), b.col.unwrap_or(1).into()],
        )
        .await
        .map_err(|e| if e.pg_code.as_deref() == Some("23503") { ApiError::bad_request("bedType: unknown bed type") } else { e })?
        .ok_or_else(|| ApiError::conflict("duplicate_bed", "A bed with that label already exists"))?;
    let id = r.s("id");
    crate::platform::audit::audit_standalone(&st.db, &Audit::new("bed.create", "success").by(&ctx).resource("bed", &id)).await?;
    Ok(created(json!({ "id": id })))
}

async fn update_bed(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<BedIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med3a:bed.configure", res_id("bed", &id)).await?;
    let b = take(body, "Invalid bed")?;
    let mut errs = vec![];
    check_bed(&b, &mut errs);
    finish_checks("Invalid bed", errs)?;
    if !is_uuid(&id) {
        return Err(ApiError::not_found("Bed"));
    }
    let mut conn = st.db.conn().await?;
    let q = conn.begin().await?;
    let cur = q.opt("SELECT * FROM bed WHERE id = $1 AND facility_id = $2 FOR UPDATE", &p![&id, &ctx.facility_id]).await?.ok_or_else(|| ApiError::not_found("Bed"))?;
    let occupied = q.opt("SELECT 1 AS x FROM bed_assignment WHERE bed_id = $1 AND released_at IS NULL", &p![&id]).await?.is_some();
    if occupied && (b.active == Some(false) || b.unit_code.as_ref().is_some_and(|u| *u != cur.s("unit_code"))) {
        return Err(ApiError::conflict("bed_occupied", "Move the patient out of this bed first"));
    }
    let tags: Option<Vec<String>> = b.tags.clone().map(|t| t.iter().map(|x| x.trim().to_string()).collect());
    q.exec(
        "UPDATE bed SET unit_code = COALESCE($2, unit_code), label = COALESCE($3, label), bed_type = COALESCE($4, bed_type),
            tags = COALESCE($5::text[], tags), row_no = COALESCE($6::int, row_no), col_no = COALESCE($7::int, col_no), active = COALESCE($8::boolean, active)
          WHERE id = $1",
        &[(&id).into(), b.unit_code.clone().into(), b.label.clone().into(), b.bed_type.clone().into(), tags.map(|t| crate::db::P::arr(&t)).unwrap_or(crate::db::P::Null),
          b.row.into(), b.col.into(), b.active.into()],
    )
    .await?;
    append_audit(&q, &Audit::new("bed.update", "success").by(&ctx).resource("bed", &id)).await?;
    q.commit().await?;
    Ok(ok(json!({ "id": id })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TypeIn {
    code: String,
    name: String,
}

async fn create_type(State(st): St, Extension(ctx): Cx, body: Result<Body_<TypeIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med3a:bed.configure", res("bed_type")).await?;
    let b = take(body, "Invalid bed type")?;
    let (code, name) = (b.code.trim().to_lowercase(), b.name.trim().to_string());
    if !regex::Regex::new(r"^[a-z][a-z0-9_]{1,29}$").unwrap().is_match(&code) || name.chars().count() < 2 || name.chars().count() > 60 {
        return Err(ApiError::bad_request("code: lowercase letters/digits/_ (2–30); name: 2–60 characters"));
    }
    st.db.exec("INSERT INTO bed_type (code, name) VALUES ($1,$2) ON CONFLICT (code) DO UPDATE SET name = EXCLUDED.name", &p![&code, &name]).await?;
    Ok(created(json!({ "code": code, "name": name })))
}
