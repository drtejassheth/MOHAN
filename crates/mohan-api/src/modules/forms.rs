//! Clinical forms (features modelled on OpenMRS form builder, form engine and fast data entry): design a form
//! from fields without code (draft → published → retired), fill it for a patient from the chart, or back-enter
//! paper forms quickly one patient after another. Answers are checked against the form's own field rules.
use crate::app::{AppState, Body_, Cx, St, created, ok, take};
use crate::db::RowExt;
use crate::error::{ApiError, ApiResult};
use crate::modules::chart::{active_visit, chart_read, chart_write, patient_row};
use crate::modules::ed_common::*;
use crate::p;
use crate::platform::audit::{Audit, append_audit, audit_standalone};
use crate::platform::authz::{require_permission, res, res_id};
use axum::extract::Path;
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Extension, Router, extract::State};
use serde::Deserialize;
use serde_json::{Map, Value, json};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/v1/forms", get(list).post(create))
        .route("/v1/forms/{id}", get(one).post(update))
        .route("/v1/forms/{id}/publish", post(publish))
        .route("/v1/forms/{id}/retire", post(retire))
        .route("/v1/patients/{id}/forms", get(responses).post(fill))
}

pub const FIELD_TYPES: &[&str] = &["text", "number", "choice", "yesno", "date", "note"];

/// Check a form's fields; returns the cleaned list.
pub fn check_fields(fields: &Value) -> Result<Vec<Value>, Vec<String>> {
    let mut errs = vec![];
    let Some(list) = fields.as_array() else { return Err(vec!["fields: must be a list".into()]) };
    if list.is_empty() || list.len() > 60 {
        errs.push("fields: between 1 and 60".into());
    }
    let key_re = regex::Regex::new(r"^[a-z][a-z0-9_]{0,39}$").unwrap();
    let mut keys = std::collections::HashSet::new();
    let mut out = vec![];
    for (i, f) in list.iter().enumerate() {
        let n = i + 1;
        let key = f["key"].as_str().unwrap_or("").trim().to_string();
        let label = f["label"].as_str().unwrap_or("").trim().to_string();
        let ty = f["type"].as_str().unwrap_or("").to_string();
        if !key_re.is_match(&key) {
            errs.push(format!("field {n}: key must be lower-case letters, digits or _"));
        } else if !keys.insert(key.clone()) {
            errs.push(format!("field {n}: key '{key}' used twice"));
        }
        if label.is_empty() || label.chars().count() > 120 {
            errs.push(format!("field {n}: label 1–120 characters"));
        }
        if !FIELD_TYPES.contains(&ty.as_str()) {
            errs.push(format!("field {n}: type must be one of {}", FIELD_TYPES.join(", ")));
        }
        let options: Vec<String> = f["options"].as_array().map(|a| a.iter().filter_map(|o| o.as_str().map(|s| s.trim().to_string())).filter(|s| !s.is_empty()).collect()).unwrap_or_default();
        if ty == "choice" && options.len() < 2 {
            errs.push(format!("field {n}: a choice needs at least 2 options"));
        }
        let mut c = json!({ "key": key, "label": label, "type": ty, "required": f["required"].as_bool().unwrap_or(false) && ty != "note" });
        if ty == "choice" {
            c["options"] = json!(options);
        }
        if ty == "number" {
            for k in ["min", "max"] {
                if let Some(x) = f[k].as_f64() {
                    c[k] = json!(x);
                }
            }
            if let Some(u) = f["unit"].as_str().map(str::trim).filter(|u| !u.is_empty()) {
                c["unit"] = json!(u.chars().take(20).collect::<String>());
            }
        }
        out.push(c);
    }
    if errs.is_empty() { Ok(out) } else { Err(errs) }
}

/// Check answers against fields; returns the cleaned answers (only known keys).
pub fn check_answers(fields: &[Value], answers: &Value) -> Result<Value, Vec<String>> {
    let mut errs = vec![];
    let mut out = Map::new();
    let empty = Map::new();
    let a = answers.as_object().unwrap_or(&empty);
    for f in fields {
        let key = f["key"].as_str().unwrap_or("");
        let label = f["label"].as_str().unwrap_or(key);
        let ty = f["type"].as_str().unwrap_or("text");
        if ty == "note" {
            continue;
        }
        let v = a.get(key).cloned().unwrap_or(Value::Null);
        let blank = v.is_null() || v.as_str().is_some_and(|s| s.trim().is_empty());
        if blank {
            if f["required"].as_bool().unwrap_or(false) {
                errs.push(format!("{label}: required"));
            }
            continue;
        }
        let cleaned = match ty {
            "number" => {
                let x = v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().parse::<f64>().ok()));
                match x {
                    Some(x) if x.is_finite() => {
                        if f["min"].as_f64().is_some_and(|m| x < m) || f["max"].as_f64().is_some_and(|m| x > m) {
                            errs.push(format!("{label}: out of range"));
                        }
                        json!(x)
                    }
                    _ => {
                        errs.push(format!("{label}: must be a number"));
                        continue;
                    }
                }
            }
            "yesno" => match v.as_bool().or_else(|| v.as_str().map(|s| s == "yes" || s == "true")) {
                Some(b) => json!(b),
                None => {
                    errs.push(format!("{label}: yes or no"));
                    continue;
                }
            },
            "choice" => {
                let s = v.as_str().unwrap_or("").trim().to_string();
                if !f["options"].as_array().is_some_and(|o| o.iter().any(|x| x.as_str() == Some(s.as_str()))) {
                    errs.push(format!("{label}: not one of the options"));
                }
                json!(s)
            }
            "date" => {
                let s = v.as_str().unwrap_or("").trim().to_string();
                if chrono::NaiveDate::parse_from_str(&s, "%Y-%m-%d").is_err() {
                    errs.push(format!("{label}: use YYYY-MM-DD"));
                }
                json!(s)
            }
            _ => {
                let s = v.as_str().map(|s| s.trim().to_string()).unwrap_or_else(|| v.to_string());
                if s.chars().count() > 2000 {
                    errs.push(format!("{label}: too long"));
                }
                json!(s)
            }
        };
        out.insert(key.to_string(), cleaned);
    }
    if out.is_empty() && errs.is_empty() {
        errs.push("The form is empty".into());
    }
    if errs.is_empty() { Ok(Value::Object(out)) } else { Err(errs) }
}

const COLS: &str = r#"f.id, f.name, f.description, f.unit_code AS "unitCode", f.fields, f.status, f.version, f.created_at AS "createdAt",
    cu.display_name AS "createdBy", f.published_at AS "publishedAt", pu.display_name AS "publishedBy",
    (SELECT count(*)::int FROM form_response r WHERE r.form_id = f.id) AS responses"#;
const JOINS: &str = "JOIN app_user cu ON cu.id = f.created_by LEFT JOIN app_user pu ON pu.id = f.published_by";

async fn list(State(st): St, Extension(ctx): Cx) -> ApiResult<Response> {
    let designer = ctx.has("Edu3d:form.design");
    if !designer {
        require_permission(&st.db, &ctx, "Med2a:chart.write", res("form_def")).await?;
    }
    let filter = if designer { "f.status <> 'retired' OR f.published_at IS NOT NULL" } else { "f.status = 'published'" };
    let rows = st
        .db
        .rows(&format!("SELECT {COLS} FROM form_def f {JOINS} WHERE f.facility_id = $1 AND ({filter}) ORDER BY f.status, f.name"), &p![&ctx.facility_id])
        .await?;
    Ok(ok(json!({ "forms": rows, "canDesign": designer })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct FormIn {
    name: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    unit_code: Option<String>,
    fields: Value,
}

fn clean(b: &FormIn) -> ApiResult<(String, Option<String>, Option<String>, Vec<Value>)> {
    let mut errs = vec![];
    check_len(&mut errs, "name", &b.name, 3, 80);
    let desc = crate::modules::chart::opt_text(&mut errs, "description", &b.description, 300);
    let unit = b.unit_code.as_ref().map(|u| u.trim().to_string()).filter(|u| !u.is_empty());
    if unit.as_deref().is_some_and(|u| !mohan_core::is_subdivision_code(u)) {
        errs.push("unitCode: not a section".into());
    }
    let fields = match check_fields(&b.fields) {
        Ok(f) => f,
        Err(e) => {
            errs.extend(e);
            vec![]
        }
    };
    finish_checks("Invalid form", errs)?;
    Ok((b.name.trim().to_string(), desc, unit, fields))
}

fn taken(e: ApiError) -> ApiError {
    if e.is_unique_violation() { ApiError::conflict("duplicate_form", "A form with this name already exists") } else { e }
}

async fn create(State(st): St, Extension(ctx): Cx, body: Result<Body_<FormIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Edu3d:form.design", res("form_def")).await?;
    let (name, desc, unit, fields) = clean(&take(body, "Invalid form")?)?;
    let r = st
        .db
        .one(
            "INSERT INTO form_def (facility_id, name, description, unit_code, fields, created_by) VALUES ($1,$2,$3,$4,$5,$6) RETURNING id",
            &p![&ctx.facility_id, &name, desc, unit, crate::db::P::json(&fields), &ctx.user.id],
        )
        .await
        .map_err(taken)?;
    audit_standalone(&st.db, &Audit::new("form.create", "success").by(&ctx).resource("form_def", r.s("id"))).await?;
    Ok(created(json!({ "id": r.s("id") })))
}

async fn load(st: &AppState, ctx: &crate::platform::context::Ctx, id: &str) -> ApiResult<Value> {
    if !is_uuid(id) {
        return Err(ApiError::not_found("Form"));
    }
    st.db.opt(&format!("SELECT {COLS} FROM form_def f {JOINS} WHERE f.id = $1 AND f.facility_id = $2"), &p![id, &ctx.facility_id]).await?.ok_or_else(|| ApiError::not_found("Form"))
}

async fn one(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    if !ctx.has("Edu3d:form.design") {
        require_permission(&st.db, &ctx, "Med2a:chart.write", res_id("form_def", &id)).await?;
    }
    Ok(ok(load(&st, &ctx, &id).await?))
}

/// Edit a draft. A published form is changed by editing it again: it returns to draft as the next version.
async fn update(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<FormIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Edu3d:form.design", res_id("form_def", &id)).await?;
    let (name, desc, unit, fields) = clean(&take(body, "Invalid form")?)?;
    let f = load(&st, &ctx, &id).await?;
    if f.s("status") == "retired" {
        return Err(ApiError::conflict("form_retired", "This form is retired"));
    }
    let bump = f.s("status") == "published";
    st.db
        .exec(
            "UPDATE form_def SET name = $2, description = $3, unit_code = $4, fields = $5, status = 'draft', version = version + $6 WHERE id = $1",
            &p![&id, &name, desc, unit, crate::db::P::json(&fields), if bump { 1 } else { 0 }],
        )
        .await
        .map_err(taken)?;
    audit_standalone(&st.db, &Audit::new("form.edit", "success").by(&ctx).resource("form_def", &id)).await?;
    Ok(ok(json!({ "ok": true, "status": "draft" })))
}

async fn publish(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Edu3d:form.design", res_id("form_def", &id)).await?;
    let f = load(&st, &ctx, &id).await?;
    if f.s("status") != "draft" {
        return Err(ApiError::conflict("not_draft", "Only a draft can be published"));
    }
    st.db.exec("UPDATE form_def SET status = 'published', published_by = $2, published_at = now() WHERE id = $1", &p![&id, &ctx.user.id]).await?;
    audit_standalone(&st.db, &Audit::new("form.publish", "success").by(&ctx).resource("form_def", &id)).await?;
    Ok(ok(json!({ "ok": true })))
}

async fn retire(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Edu3d:form.design", res_id("form_def", &id)).await?;
    load(&st, &ctx, &id).await?;
    st.db.exec("UPDATE form_def SET status = 'retired' WHERE id = $1", &p![&id]).await?;
    audit_standalone(&st.db, &Audit::new("form.retire", "success").by(&ctx).resource("form_def", &id)).await?;
    Ok(ok(json!({ "ok": true })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct FillIn {
    form_id: String,
    answers: Value,
    /// Entered later from a paper form (fast data entry).
    #[serde(default)]
    back_entry: bool,
}

async fn fill(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<FillIn>, ApiError>) -> ApiResult<Response> {
    patient_row(&st.db, &ctx, &id).await?;
    chart_write(&st.db, &ctx, &id).await?;
    let b = take(body, "Invalid form entry")?;
    let f = load(&st, &ctx, &b.form_id).await?;
    if f.s("status") != "published" {
        return Err(ApiError::conflict("form_not_published", "This form is not in use"));
    }
    let fields = f["fields"].as_array().cloned().unwrap_or_default();
    let answers = check_answers(&fields, &b.answers).map_err(|e| ApiError::bad_request("Invalid form entry").with(json!(e.iter().map(|m| json!({ "message": m })).collect::<Vec<_>>())))?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let visit = active_visit(&q, &ctx, &id).await?;
    let r = q
        .one(
            "INSERT INTO form_response (form_id, form_version, patient_id, visit_id, answers, entered_by, back_entry) VALUES ($1,$2,$3,$4,$5,$6,$7) RETURNING id",
            &p![&b.form_id, f.i("version"), &id, visit.map(|v| v.0), crate::db::P::json(&answers), &ctx.user.id, b.back_entry],
        )
        .await?;
    append_audit(&q, &Audit::new("form.fill", "success").by(&ctx).resource("patient", &id).details(json!({ "formId": b.form_id, "backEntry": b.back_entry }))).await?;
    q.commit().await?;
    Ok(created(json!({ "id": r.s("id") })))
}

async fn responses(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    patient_row(&st.db, &ctx, &id).await?;
    chart_read(&st.db, &ctx, &id).await?;
    let rows = st
        .db
        .rows(
            r#"SELECT r.id, r.form_id AS "formId", d.name AS "formName", r.form_version AS "formVersion", d.fields, r.answers, r.entered_at AS "enteredAt",
                      u.display_name AS "enteredBy", r.back_entry AS "backEntry"
                 FROM form_response r JOIN form_def d ON d.id = r.form_id JOIN app_user u ON u.id = r.entered_by
                WHERE r.patient_id = $1 AND d.facility_id = $2 ORDER BY r.entered_at DESC LIMIT 100"#,
            &p![&id, &ctx.facility_id],
        )
        .await?;
    Ok(ok(json!({ "responses": rows })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_and_answers_are_checked() {
        let f = check_fields(&json!([
            { "key": "smoker", "label": "Smoker", "type": "yesno", "required": true },
            { "key": "cigs", "label": "Cigarettes a day", "type": "number", "min": 0, "max": 100 },
            { "key": "stage", "label": "Stage", "type": "choice", "options": ["I", "II", "III"] },
        ]))
        .unwrap();
        assert!(check_fields(&json!([{ "key": "Bad Key", "label": "x", "type": "text" }])).is_err());
        assert!(check_fields(&json!([{ "key": "c", "label": "x", "type": "choice", "options": ["one"] }])).is_err());
        let ok = check_answers(&f, &json!({ "smoker": "yes", "cigs": "10", "stage": "II", "junk": 1 })).unwrap();
        assert_eq!(ok, json!({ "smoker": true, "cigs": 10.0, "stage": "II" }));
        assert!(check_answers(&f, &json!({ "cigs": 200 })).is_err());
        assert!(check_answers(&f, &json!({ "smoker": true, "stage": "IV" })).is_err());
    }
}
