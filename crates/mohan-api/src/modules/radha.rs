//! Med2a — patient records shared from the RADHA app.
//!
//! A patient's RADHA app makes an encrypted `.radha` file (profile, clinical record, lab reports with
//! calculators, observations and questions) and shows a share code. Here the doctor imports it with the
//! code, reviews it, corrects values and adds notes (every change is kept as a revision inside the record
//! and audited), and exports a new `.radha` file with a new code to send back to the patient.
use crate::app::{AppState, Body_, Cx, SHARE_BODY_LIMIT, SHARE_IMPORT_PATH, St, created, ok, take};
use crate::db::{P, RowExt};
use crate::error::{ApiError, ApiResult};
use crate::modules::ed_common::is_uuid;
use crate::p;
use crate::platform::audit::{Audit, append_audit, iso_ms};
use crate::platform::authz::{require_permission, res, res_id};
use crate::radha_share::{self, ShareError};
use axum::extract::{DefaultBodyLimit, Path};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Extension, Router, extract::State};
use serde::Deserialize;
use serde_json::{Value, json};

const MAX_REPORTS: usize = 200;
const MAX_ROWS: usize = 400;
const MAX_EDITS: usize = 500;
const MAX_TEXT: usize = 4000;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(SHARE_IMPORT_PATH, post(import).layer(DefaultBodyLimit::max(SHARE_BODY_LIMIT)))
        .route("/v1/radha/records", get(list))
        .route("/v1/radha/records/{id}", get(detail))
        .route("/v1/radha/records/{id}/edits", post(edit))
        .route("/v1/radha/records/{id}/export", post(export))
}

fn share_err(e: ShareError) -> ApiError {
    match e {
        ShareError::WrongCodeOrDamaged | ShareError::BadCode => ApiError::unprocessable("share_code", e.to_string()),
        _ => ApiError::bad_request(e.to_string()),
    }
}

/// Reject payloads that are not shaped like format version 1 (or are implausibly large).
fn check_payload(p: &Value) -> ApiResult<()> {
    if !p["patient"].is_object() {
        return Err(ApiError::bad_request("The shared file has no patient profile."));
    }
    let reports = p["reports"].as_array().ok_or_else(|| ApiError::bad_request("The shared file has no reports list."))?;
    if reports.len() > MAX_REPORTS {
        return Err(ApiError::bad_request(format!("The shared file has more than {MAX_REPORTS} reports.")));
    }
    for r in reports {
        if r["rows"].as_array().is_some_and(|rows| rows.len() > MAX_ROWS) {
            return Err(ApiError::bad_request(format!("A report in the shared file has more than {MAX_ROWS} results.")));
        }
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ImportIn {
    /// The .radha file's text (the JSON envelope).
    file: String,
    code: String,
    #[serde(default)]
    file_name: Option<String>,
}

async fn import(State(st): St, Extension(ctx): Cx, body: Result<Body_<ImportIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med2a:radha.import", res("radha_record")).await?;
    let b = take(body, "Invalid import request")?;
    let env: Value = serde_json::from_str(&b.file).map_err(|_| ApiError::bad_request("This is not a RADHA share file."))?;
    radha_share::check_envelope(&env).map_err(share_err)?;
    let payload = radha_share::decrypt(&env, &b.code).map_err(share_err)?;
    check_payload(&payload)?;
    let share_id = env["shareId"].as_str().filter(|s| !s.is_empty() && s.len() <= 80).unwrap_or("").to_string();
    if share_id.is_empty() {
        return Err(ApiError::bad_request("The share file has no shareId."));
    }
    let pt = &payload["patient"];
    let role = if payload["from"]["role"] == "doctor" { "doctor" } else { "patient" };
    let file_name = b.file_name.map(|f| f.chars().take(200).collect::<String>());

    let mut conn = st.db.conn().await?;
    let q = conn.begin().await?;
    if let Some(existing) = q.opt("SELECT id FROM radha_record WHERE facility_id = $1 AND share_id = $2", &p![&ctx.facility_id, &share_id]).await? {
        q.commit().await?;
        return Ok(ok(json!({ "id": existing.s("id"), "alreadyImported": true })));
    }
    let row = q
        .one(
            "INSERT INTO radha_record (org_id, facility_id, share_id, radha_patient_id, source_app, source_version, source_role, file_name,
               patient_name, patient_sex, patient_dob, report_count, payload, imported_by)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14) RETURNING id",
            &[
                P::from(&ctx.org_id), (&ctx.facility_id).into(), (&share_id).into(), P::opt(pt["id"].as_str()),
                env["createdBy"]["app"].as_str().unwrap_or("RADHA").into(), P::opt(env["createdBy"]["version"].as_str()), role.into(),
                P::opt(file_name), P::opt(pt["name"].as_str()), P::opt(pt["sex"].as_str()), P::opt(pt["dob"].as_str().filter(|s| !s.is_empty())),
                (payload["reports"].as_array().map(Vec::len).unwrap_or(0) as i64).into(), P::json(&payload), (&ctx.user.id).into(),
            ],
        )
        .await?;
    let id = row.s("id");
    append_audit(&q, &Audit::new("radha.import", "success").by(&ctx).resource("radha_record", &id)
        .details(json!({ "shareId": share_id, "reports": payload["reports"].as_array().map(Vec::len).unwrap_or(0), "sourceRole": role }))).await?;
    q.commit().await?;
    Ok(created(json!({ "id": id, "alreadyImported": false })))
}

async fn list(State(st): St, Extension(ctx): Cx) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med2a:radha.read", res("radha_record")).await?;
    let rows = st
        .db
        .rows(
            r#"SELECT r.id, r.patient_name AS "patientName", r.patient_sex AS "patientSex", r.patient_dob AS "patientDob",
                      r.report_count AS "reportCount", r.source_app AS "sourceApp", r.source_role AS "sourceRole", r.file_name AS "fileName",
                      r.version, r.imported_at AS "importedAt", r.updated_at AS "updatedAt", u.display_name AS "importedBy",
                      jsonb_array_length(COALESCE(r.payload->'revisions', '[]'::jsonb)) AS "revisionCount",
                      (SELECT max(x->>'date') FROM jsonb_array_elements(COALESCE(r.payload->'reports', '[]'::jsonb)) x) AS "latestReport"
                 FROM radha_record r JOIN app_user u ON u.id = r.imported_by
                WHERE r.facility_id = $1 ORDER BY r.imported_at DESC LIMIT 200"#,
            &p![&ctx.facility_id],
        )
        .await?;
    Ok(ok(json!({ "records": rows })))
}

async fn load(q: &crate::db::Tx<'_>, ctx: &crate::platform::context::Ctx, id: &str, lock: bool) -> ApiResult<Value> {
    if !is_uuid(id) {
        return Err(ApiError::not_found("RADHA record"));
    }
    let sql = format!(
        r#"SELECT r.id, r.share_id AS "shareId", r.radha_patient_id AS "radhaPatientId", r.source_app AS "sourceApp", r.source_version AS "sourceVersion",
                  r.source_role AS "sourceRole", r.file_name AS "fileName", r.patient_name AS "patientName", r.version, r.payload,
                  r.imported_at AS "importedAt", r.updated_at AS "updatedAt", u.display_name AS "importedBy", v.display_name AS "updatedBy"
             FROM radha_record r JOIN app_user u ON u.id = r.imported_by LEFT JOIN app_user v ON v.id = r.updated_by
            WHERE r.id = $1 AND r.facility_id = $2 {}"#,
        if lock { "FOR UPDATE OF r" } else { "" }
    );
    q.opt(&sql, &p![id, &ctx.facility_id]).await?.ok_or_else(|| ApiError::not_found("RADHA record"))
}

async fn detail(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med2a:radha.read", res_id("radha_record", &id)).await?;
    let mut conn = st.db.conn().await?;
    let q = conn.begin().await?;
    let rec = load(&q, &ctx, &id, false).await?;
    append_audit(&q, &Audit::new("radha.read", "success").by(&ctx).resource("radha_record", &id)).await?;
    q.commit().await?;
    Ok(ok(rec))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EditIn {
    path: String,
    value: Value,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct EditsIn {
    version: i64,
    edits: Vec<EditIn>,
    #[serde(default)]
    note: Option<String>,
}

const PATIENT_FIELDS: &[&str] = &[
    "heightCm", "weightKg", "sbp", "dbp", "smoking", "alcohol", "bpTreated", "otherConditions", "medications", "allergies", "familyHistory", "notes",
];
const CONDITIONS: &[&str] = &["diabetes", "hypertension", "ckd", "liver", "heart", "thyroid"];

/// Where a doctor may write, and what kind of value goes there.
enum Slot {
    Text,
    Number,
    Bool,
    Any,
}

fn slot_for(path: &str, payload: &Value) -> Result<Slot, String> {
    let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    let idx = |s: &str| s.parse::<usize>().map_err(|_| format!("{path}: not an index"));
    match parts.as_slice() {
        ["patient", "conditions", k] if CONDITIONS.contains(k) => Ok(Slot::Bool),
        ["patient", "record", k] if !k.is_empty() && k.len() <= 40 && k.chars().all(|c| c.is_ascii_alphanumeric()) => Ok(Slot::Any),
        ["patient", "bpTreated"] => Ok(Slot::Bool),
        ["patient", "heightCm" | "weightKg" | "sbp" | "dbp"] => Ok(Slot::Number),
        ["patient", f] if PATIENT_FIELDS.contains(f) => Ok(Slot::Text),
        ["reports", i, "doctorNotes"] => {
            let i = idx(i)?;
            if payload["reports"].get(i).is_none() { return Err(format!("{path}: no such report")); }
            Ok(Slot::Text)
        }
        ["reports", i, "rows", j, f @ ("rawValue" | "rawUnit" | "include")] => {
            let (i, j) = (idx(i)?, idx(j)?);
            if payload["reports"].get(i).and_then(|r| r["rows"].get(j)).is_none() { return Err(format!("{path}: no such result")); }
            Ok(match *f { "rawValue" => Slot::Number, "include" => Slot::Bool, _ => Slot::Text })
        }
        _ => Err(format!("{path}: this field cannot be changed")),
    }
}

fn check_value(path: &str, slot: &Slot, v: &Value) -> Result<(), String> {
    let ok = match (slot, v) {
        (_, Value::Null) => true,
        (Slot::Text, Value::String(s)) => s.chars().count() <= MAX_TEXT,
        (Slot::Number, Value::Number(n)) => n.as_f64().is_some_and(f64::is_finite),
        (Slot::Bool, Value::Bool(_)) => true,
        (Slot::Any, Value::String(s)) => s.chars().count() <= MAX_TEXT,
        (Slot::Any, Value::Number(n)) => n.as_f64().is_some_and(f64::is_finite),
        (Slot::Any, Value::Bool(_)) => true,
        _ => false,
    };
    if ok { Ok(()) } else { Err(format!("{path}: value of the wrong type or too long")) }
}

/// After a result's printed value changes: when it is in the standard unit, update the standard value and
/// its low/normal/high status here; otherwise mark it for RADHA to re-check (RADHA re-derives every
/// imported value from the printed value and unit).
fn refresh_row(row: &mut Value) {
    let raw = row["rawValue"].as_f64();
    let same_unit = {
        let ru = row["rawUnit"].as_str().unwrap_or("").trim().to_lowercase();
        ru.is_empty() || ru == row["unit"].as_str().unwrap_or("").trim().to_lowercase()
    };
    match raw {
        Some(v) if same_unit => {
            row["value"] = json!(v);
            let (lo, hi) = (row["low"].as_f64(), row["high"].as_f64());
            row["status"] = json!(match (lo, hi) {
                (Some(l), _) if v < l => "low",
                (_, Some(h)) if v > h => "high",
                (None, None) => "unknown",
                _ => "normal",
            });
        }
        _ => {
            row["status"] = json!("unknown");
        }
    }
    row["editedBy"] = json!("doctor");
}

async fn edit(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<EditsIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med2a:radha.edit", res_id("radha_record", &id)).await?;
    let b = take(body, "Invalid changes")?;
    if b.edits.is_empty() || b.edits.len() > MAX_EDITS {
        return Err(ApiError::bad_request(format!("Send between 1 and {MAX_EDITS} changes.")));
    }
    let mut conn = st.db.conn().await?;
    let q = conn.begin().await?;
    let rec = load(&q, &ctx, &id, true).await?;
    if rec.i("version") != b.version {
        return Err(ApiError::conflict("version_conflict", "Someone else changed this record. Reload it and make your changes again."));
    }
    let mut payload = rec["payload"].clone();
    // Older profiles may lack these objects; edits inside them need somewhere to go.
    for k in ["record", "conditions"] {
        if !payload["patient"][k].is_object() {
            payload["patient"][k] = json!({});
        }
    }
    let mut errs = vec![];
    let mut changes = vec![];
    for e in &b.edits {
        match slot_for(&e.path, &payload).and_then(|slot| check_value(&e.path, &slot, &e.value)) {
            Err(m) => errs.push(m),
            Ok(()) => {
                let ptr = e.path.trim_end_matches('/');
                let before = payload.pointer(ptr).cloned().unwrap_or(Value::Null);
                if before == e.value {
                    continue;
                }
                let (parent, key) = ptr.rsplit_once('/').unwrap_or(("", ptr));
                match payload.pointer_mut(parent).and_then(Value::as_object_mut) {
                    Some(obj) => {
                        obj.insert(key.to_string(), e.value.clone());
                    }
                    None => {
                        errs.push(format!("{}: cannot be set", e.path));
                        continue;
                    }
                }
                if key == "rawValue" || key == "rawUnit" {
                    if let Some(row) = payload.pointer_mut(parent) {
                        refresh_row(row);
                    }
                }
                changes.push(json!({ "path": ptr, "from": before, "to": e.value }));
            }
        }
    }
    if !errs.is_empty() {
        return Err(ApiError::bad_request("Some changes were not accepted").with(json!(errs.iter().map(|m| json!({ "message": m })).collect::<Vec<_>>())));
    }
    if changes.is_empty() {
        q.commit().await?;
        return Ok(ok(json!({ "id": id, "version": rec.i("version"), "changed": 0 })));
    }
    let note = b.note.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(|s| s.chars().take(500).collect::<String>());
    let revision = json!({
        "at": iso_ms(chrono::Utc::now()),
        "by": { "app": "MOHAN", "version": env!("CARGO_PKG_VERSION"), "role": "doctor", "name": ctx.user.display_name },
        "summary": note.clone().unwrap_or_else(|| format!("{} change(s)", changes.len())),
        "changes": changes,
    });
    if !payload["revisions"].is_array() {
        payload["revisions"] = json!([]);
    }
    payload["revisions"].as_array_mut().unwrap().push(revision);
    let n = changes.len();
    let new_version = rec.i("version") + 1;
    q.exec(
        "UPDATE radha_record SET payload = $1, version = $2, updated_by = $3, updated_at = now() WHERE id = $4",
        &[P::json(&payload), new_version.into(), (&ctx.user.id).into(), (&id).into()],
    )
    .await?;
    append_audit(&q, &Audit::new("radha.edit", "success").by(&ctx).resource("radha_record", &id)
        .details(json!({ "changes": n, "paths": payload["revisions"].as_array().and_then(|r| r.last()).map(|r| r["changes"].as_array().map(|c| c.iter().map(|x| x["path"].clone()).collect::<Vec<_>>()).unwrap_or_default()) }))).await?;
    q.commit().await?;
    Ok(ok(json!({ "id": id, "version": new_version, "changed": n })))
}

/// A new .radha file (role "doctor") with the current record and a new code, to send back to the patient.
async fn export(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med2a:radha.edit", res_id("radha_record", &id)).await?;
    let mut conn = st.db.conn().await?;
    let q = conn.begin().await?;
    let rec = load(&q, &ctx, &id, false).await?;
    let mut payload = rec["payload"].clone();
    let app_version = env!("CARGO_PKG_VERSION");
    payload["from"] = json!({ "app": "MOHAN", "version": app_version, "role": "doctor" });
    payload["basedOn"] = json!(rec.s("shareId"));
    payload["exportedAt"] = json!(iso_ms(chrono::Utc::now()));
    let new_share = uuid::Uuid::new_v4().to_string();
    let (env, code) = radha_share::encrypt(&payload, json!({ "app": "MOHAN", "version": app_version, "role": "doctor" }), &new_share);
    let name = rec.s("patientName");
    let safe: String = name.chars().filter(|c| c.is_alphanumeric() || *c == ' ' || *c == '-').take(60).collect();
    let file_name = format!("{} from doctor {}.radha", if safe.trim().is_empty() { "patient" } else { safe.trim() }, chrono::Utc::now().format("%Y-%m-%d"));
    append_audit(&q, &Audit::new("radha.export", "success").by(&ctx).resource("radha_record", &id)
        .details(json!({ "newShareId": new_share, "basedOn": rec.s("shareId") }))).await?;
    q.commit().await?;
    Ok(created(json!({ "fileName": file_name, "file": env.to_string(), "code": code, "shareId": new_share })))
}
