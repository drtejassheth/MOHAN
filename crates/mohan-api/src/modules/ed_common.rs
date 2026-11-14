//! Shared helpers for the Medical-ring emergency modules.
use crate::db::{RowExt, Tx};
use crate::error::{ApiError, ApiResult};
use crate::p;
use crate::platform::context::Ctx;
use mohan_core::schemas::UUID_RE;
use serde_json::{Value, json};

pub fn is_uuid(s: &str) -> bool {
    UUID_RE.is_match(s)
}

pub const PATIENT_LABEL: &str = "COALESCE(p.given_name || COALESCE(' ' || p.family_name, ''), p.alias)";

/// Facility-scoped load; another facility's episode is indistinguishable from a missing one.
/// Fields: e.* plus uhid, age_estimate_years, sex_admin, patient_label.
pub async fn load_episode(q: &Tx<'_>, ctx: &Ctx, id: &str, lock: bool) -> ApiResult<Value> {
    if !is_uuid(id) {
        return Err(ApiError::not_found("ED episode"));
    }
    let sql = format!(
        "SELECT e.*, p.uhid, p.age_estimate_years::float AS age_estimate_years, p.sex_admin, {PATIENT_LABEL} AS patient_label
           FROM ed_episode e JOIN patient p ON p.id = e.patient_id
          WHERE e.id = $1 AND e.facility_id = $2 {}",
        if lock { "FOR UPDATE OF e" } else { "" }
    );
    q.opt(&sql, &p![id, &ctx.facility_id]).await?.ok_or_else(|| ApiError::not_found("ED episode"))
}

pub fn assert_open(ep: &Value) -> ApiResult<()> {
    if ep.s("status") == "departed" {
        return Err(ApiError::conflict("episode_closed", "This ED episode has ended; corrections require an addendum"));
    }
    Ok(())
}

pub fn assert_version(ep: &Value, expected: i64) -> ApiResult<()> {
    if ep.i("version") != expected {
        return Err(ApiError::conflict("version_conflict", "The episode was updated by someone else; reload and retry")
            .with(json!({ "currentVersion": ep.i("version") })));
    }
    Ok(())
}

pub async fn content_status(q: &Tx<'_>, code: &str, version: &str) -> ApiResult<String> {
    Ok(q.opt("SELECT status FROM clinical_content_version WHERE code = $1 AND version = $2", &p![code, version])
        .await?
        .map(|r| r.s("status"))
        .unwrap_or_else(|| "unknown".into()))
}

pub async fn next_seq(q: &Tx<'_>, facility_id: &str, name: &str) -> ApiResult<i64> {
    let r = q
        .one(
            "INSERT INTO id_sequence (facility_id, name, next_value) VALUES ($1, $2, 2)
             ON CONFLICT (facility_id, name) DO UPDATE SET next_value = id_sequence.next_value + 1
             RETURNING next_value - 1 AS v",
            &p![facility_id, name],
        )
        .await?;
    Ok(r.i("v"))
}

pub fn parse_time(iso: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    chrono::DateTime::parse_from_rfc3339(iso).ok().map(|t| t.with_timezone(&chrono::Utc))
}

/// Timestamps entered by staff: not more than 5 min in the future, not more than 7 days in the past.
pub fn plausible_time(iso: Option<&str>, label: &str) -> ApiResult<Option<String>> {
    let Some(iso) = iso.filter(|s| !s.is_empty()) else { return Ok(None) };
    let t = parse_time(iso).ok_or_else(|| ApiError::bad_request(format!("{label} is not a valid time")))?;
    let now = chrono::Utc::now();
    if t > now + chrono::Duration::minutes(5) {
        return Err(ApiError::bad_request(format!("{label} cannot be in the future")));
    }
    if t < now - chrono::Duration::days(7) {
        return Err(ApiError::bad_request(format!("{label} is more than 7 days ago")));
    }
    Ok(Some(crate::platform::audit::iso_ms(t)))
}

pub fn now_iso() -> String {
    crate::platform::audit::iso_ms(chrono::Utc::now())
}

/// Trimmed length check for optional/required strings (zod `.trim().min().max()`).
pub fn check_len(errs: &mut Vec<String>, path: &str, s: &str, min: usize, max: usize) {
    let n = s.trim().chars().count();
    if n < min || n > max {
        errs.push(format!("{path}: length must be {min}–{max}"));
    }
}

pub fn check_num(errs: &mut Vec<String>, path: &str, x: Option<f64>, lo: f64, hi: f64) {
    if let Some(x) = x {
        if !x.is_finite() || x < lo || x > hi {
            errs.push(format!("{path}: must be between {lo} and {hi}"));
        }
    }
}

pub fn check_enum(errs: &mut Vec<String>, path: &str, s: &str, allowed: &[&str]) {
    if !allowed.contains(&s) {
        errs.push(format!("{path}: must be one of {}", allowed.join(", ")));
    }
}

/// Turn collected messages into a 400 with the given headline.
pub fn finish_checks(headline: &str, errs: Vec<String>) -> ApiResult<()> {
    if errs.is_empty() {
        Ok(())
    } else {
        Err(ApiError::bad_request(headline).with(json!(errs.iter().map(|m| json!({ "message": m })).collect::<Vec<_>>())))
    }
}

pub fn trim_opt(s: &Option<String>) -> Option<String> {
    s.as_ref().map(|x| x.trim().to_string())
}
