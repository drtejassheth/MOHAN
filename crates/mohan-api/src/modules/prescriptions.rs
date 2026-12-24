//! The prescription writer (Med2a), brought over from the RADHA app: a doctor writes one page for a patient —
//! diagnosis with WHO ICD-11 codes, medicines by composition (generic name), advice, tests and follow-up — and
//! issues it with a number. The rules (search, hints, printed wording) are in `mohan_core::rx`.
//!
//! Entered once: allergies, problems, today's vitals and the tests already ordered come from the chart; the
//! doctor's registration details come from the staff record and the letterhead from the hospital's details.
//! Automatic on issue: vitals typed here go to the chart, coded diagnoses go to the problem list, and the
//! prescription appears in the pharmacy's queue, where each medicine is given from stock (stock, bill and the
//! patient's orders are updated) or marked as bought outside.
//!
//! MOHAN never suggests a dose. The hints (allergy, same medicine twice, two of one group) are shown to the
//! doctor and the pharmacist and are never printed.
use crate::app::{AppState, Body_, Cx, St, created, ok, take};
use crate::db::{P, RowExt, Tx};
use crate::error::{ApiError, ApiResult};
use crate::modules::billing::add_charge;
use crate::modules::chart::{active_visit, chart_read, ensure_condition, opt_text, patient_row};
use crate::modules::ed_common::*;
use crate::modules::hospital::LETTERHEAD_SQL;
use crate::p;
use crate::platform::audit::{Audit, append_audit, audit_standalone};
use crate::platform::authz::{require_permission, res, res_id};
use crate::platform::context::Ctx;
use axum::extract::{Path, Query};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Extension, Router, extract::State};
use mohan_core::rx::{self, Composition, Dx, IcdEntry, Med};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::LazyLock;

static COMPOSITIONS: LazyLock<Vec<Composition>> = LazyLock::new(|| rx::parse_composition_list(include_str!("../../data/compositions.tsv")));
static ICD: LazyLock<Vec<IcdEntry>> = LazyLock::new(|| rx::parse_icd_list(include_str!("../../data/icd11.tsv")));
static RXNORM: LazyLock<HashMap<String, (String, String)>> = LazyLock::new(|| rx::parse_rx_ingredients(include_str!("../../data/rx-ingredients.tsv")));

pub const ICD_NOTICE: &str = "ICD-11 codes and titles: World Health Organization, ICD-11 for Mortality and Morbidity Statistics, CC BY-ND 3.0 IGO, shown unchanged.";
pub const RXNORM_NOTICE: &str = "Ingredient names and RxCUI numbers: RxNorm, U.S. National Library of Medicine. The matching of names used in India is MOHAN's own.";

const MAX_MEDS: usize = 30;
const WRITE: &str = "Med2a:rx.write";

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/v1/rx/compositions", get(compositions))
        .route("/v1/rx/icd", get(icd))
        .route("/v1/rx/rxnorm", get(rxnorm))
        .route("/v1/rx/pad", get(pad).post(save_pad))
        .route("/v1/rx/favourites", get(favourites).post(add_favourite))
        .route("/v1/rx/favourites/{id}/remove", post(remove_favourite))
        .route("/v1/rx/templates", get(templates).post(add_template))
        .route("/v1/rx/templates/{id}/remove", post(remove_template))
        .route("/v1/patients/{id}/prescriptions", get(patient_list))
        .route("/v1/patients/{id}/prescriptions/draft", post(save_draft))
        .route("/v1/patients/{id}/prescriptions/draft/discard", post(discard))
        .route("/v1/patients/{id}/prescriptions/draft/issue", post(issue))
        .route("/v1/prescriptions/{id}", get(one))
        .route("/v1/prescriptions/{id}/cancel", post(cancel))
        .route("/v1/prescriptions/{id}/repeat", post(repeat))
        .route("/v1/pharmacy/prescriptions", get(pharmacy_list))
        .route("/v1/prescriptions/{id}/supply", post(supply))
        .route("/v1/prescriptions/{id}/supply/close", post(close_supply))
}

// ---------------------------------------------------------------- lists to pick from

#[derive(Deserialize)]
struct SearchQ {
    q: Option<String>,
}

fn fav_med(row: &Value) -> Value {
    let mut m = row["med"].clone();
    m["id"] = row["id"].clone();
    m
}

/// Medicines matching what is typed: the doctor's own first, then the composition list.
async fn compositions(State(st): St, Extension(ctx): Cx, Query(qs): Query<SearchQ>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, WRITE, res("prescription")).await?;
    let q = qs.q.unwrap_or_default();
    let q: String = q.trim().chars().take(80).collect();
    if q.chars().count() < 2 {
        return Ok(ok(json!({ "mine": [], "compositions": [] })));
    }
    let mine: Vec<Value> = st
        .db
        .rows("SELECT id, med FROM rx_favourite WHERE user_id = $1 ORDER BY created_at DESC LIMIT 300", &p![&ctx.user.id])
        .await?
        .iter()
        .filter(|r| rx::matches_typed(r["med"]["composition"].as_str().unwrap_or(""), r["med"]["brand"].as_str().unwrap_or(""), &q))
        .take(6)
        .map(fav_med)
        .collect();
    let hits: Vec<Value> = rx::search_compositions(&COMPOSITIONS, &q, 12).iter().map(|c| json!({ "composition": c.comp, "form": c.form })).collect();
    Ok(ok(json!({ "mine": mine, "compositions": hits })))
}

/// WHO ICD-11 diagnoses matching a code or words of the title.
async fn icd(State(st): St, Extension(ctx): Cx, Query(qs): Query<SearchQ>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med2a:chart.write", res("icd")).await?;
    let q = qs.q.unwrap_or_default();
    let q: String = q.trim().chars().take(80).collect();
    let hits: Vec<Value> = if q.chars().count() < 2 { vec![] } else { rx::search_icd(&ICD, &q, 12).iter().map(|e| json!({ "code": e.code, "title": e.title })).collect() };
    Ok(ok(json!({ "results": hits, "notice": ICD_NOTICE })))
}

#[derive(Deserialize)]
struct CompQ {
    composition: Option<String>,
}

/// The RxNorm ingredient (name and RxCUI) for each generic in a composition, where RxNorm lists it.
async fn rxnorm(State(st): St, Extension(ctx): Cx, Query(qs): Query<CompQ>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med2a:chart.write", res("rxnorm")).await?;
    let c: String = qs.composition.unwrap_or_default().chars().take(300).collect();
    Ok(ok(json!({ "ingredients": rx::rxnorm_of_composition(&c, &RXNORM), "notice": RXNORM_NOTICE })))
}

/// RxNorm codes for a composition (used by the FHIR export).
pub fn rxnorm_codes(composition: &str) -> Vec<rx::RxNorm> {
    rx::rxnorm_of_composition(composition, &RXNORM)
}

// ---------------------------------------------------------------- the doctor's details ("pad")

const PAD_SQL: &str = r#"SELECT u.display_name AS name, s.qualification, s.council, s.registration_no AS "registrationNo", s.specialty
                           FROM app_user u LEFT JOIN staff_profile s ON s.user_id = u.id WHERE u.id = $1"#;

fn pad_problems(pad: &Value) -> Vec<String> {
    if pad["registrationNo"].as_str().unwrap_or("").trim().is_empty() {
        vec!["Add your registration number: it is printed on every prescription.".into()]
    } else {
        vec![]
    }
}

fn with_pad_problems(mut pad: Value) -> Value {
    pad["problems"] = json!(pad_problems(&pad));
    pad
}

async fn pad(State(st): St, Extension(ctx): Cx) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, WRITE, res("prescription")).await?;
    Ok(ok(with_pad_problems(st.db.one(PAD_SQL, &p![&ctx.user.id]).await?)))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PadIn {
    registration_no: String,
    #[serde(default)]
    qualification: Option<String>,
    #[serde(default)]
    council: Option<String>,
    #[serde(default)]
    specialty: Option<String>,
}

/// A doctor keeps their own qualifications and registration number; they are entered once and printed on every prescription.
async fn save_pad(State(st): St, Extension(ctx): Cx, body: Result<Body_<PadIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, WRITE, res("prescription")).await?;
    let b = take(body, "Invalid details")?;
    let mut errs = vec![];
    check_len(&mut errs, "registrationNo", &b.registration_no, 2, 40);
    let qualification = opt_text(&mut errs, "qualification", &b.qualification, 120);
    let council = opt_text(&mut errs, "council", &b.council, 120);
    let specialty = opt_text(&mut errs, "specialty", &b.specialty, 80);
    finish_checks("Invalid details", errs)?;
    st.db
        .exec(
            "INSERT INTO staff_profile (user_id, cadre, registration_no, qualification, council, specialty, updated_at) VALUES ($1,'doctor',$2,$3,$4,$5,now())
             ON CONFLICT (user_id) DO UPDATE SET registration_no = $2, qualification = $3, council = $4, specialty = $5, updated_at = now()",
            &p![&ctx.user.id, b.registration_no.trim(), qualification, council, specialty],
        )
        .await?;
    audit_standalone(&st.db, &Audit::new("rx.pad", "success").by(&ctx).resource("app_user", &ctx.user.id)).await?;
    Ok(ok(with_pad_problems(st.db.one(PAD_SQL, &p![&ctx.user.id]).await?)))
}

// ---------------------------------------------------------------- my medicines and templates

async fn favourites(State(st): St, Extension(ctx): Cx) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, WRITE, res("prescription")).await?;
    let rows = st.db.rows("SELECT id, med FROM rx_favourite WHERE user_id = $1 ORDER BY lower(composition), lower(brand) LIMIT 300", &p![&ctx.user.id]).await?;
    Ok(ok(json!({ "medicines": rows.iter().map(fav_med).collect::<Vec<_>>() })))
}

async fn add_favourite(State(st): St, Extension(ctx): Cx, body: Result<Body_<Med>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, WRITE, res("prescription")).await?;
    let m = rx::clean_med(&take(body, "Invalid medicine")?);
    if m.composition.is_empty() {
        return Err(ApiError::bad_request("Write the composition (generic name) first"));
    }
    let n = st.db.one("SELECT count(*)::int AS n FROM rx_favourite WHERE user_id = $1", &p![&ctx.user.id]).await?.i("n");
    if n >= 300 {
        return Err(ApiError::conflict("too_many", "My medicines holds 300 at most; remove one first"));
    }
    let r = st
        .db
        .one(
            "INSERT INTO rx_favourite (user_id, composition, brand, med) VALUES ($1,$2,$3,$4)
             ON CONFLICT (user_id, lower(composition), lower(brand)) DO UPDATE SET med = EXCLUDED.med RETURNING id",
            &[P::from(&ctx.user.id), P::from(&m.composition), P::from(&m.brand), P::json(&m)],
        )
        .await?;
    Ok(created(json!({ "id": r.s("id") })))
}

async fn remove_favourite(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, WRITE, res("prescription")).await?;
    if !is_uuid(&id) || st.db.exec("DELETE FROM rx_favourite WHERE id = $1 AND user_id = $2", &p![&id, &ctx.user.id]).await? == 0 {
        return Err(ApiError::not_found("Medicine"));
    }
    Ok(ok(json!({ "ok": true })))
}

/// What a template or a repeated prescription carries: never the complaints, findings or vitals of one visit.
#[derive(Deserialize, Serialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
struct TemplateBody {
    diagnosis: String,
    dx: Vec<Dx>,
    meds: Vec<Med>,
    advice: String,
    tests: String,
}

fn clean_template(b: &TemplateBody) -> TemplateBody {
    TemplateBody {
        diagnosis: rx::clean_text(&b.diagnosis, 1000),
        dx: rx::clean_dx(&b.dx),
        meds: b.meds.iter().map(rx::clean_med).filter(|m| !m.is_blank()).take(MAX_MEDS).collect(),
        advice: rx::clean_text(&b.advice, 3000),
        tests: rx::clean_text(&b.tests, 2000),
    }
}

async fn templates(State(st): St, Extension(ctx): Cx) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, WRITE, res("prescription")).await?;
    let rows = st
        .db
        .rows(
            r#"SELECT t.id, t.name, t.shared, t.body, (t.user_id = $1) AS mine, u.display_name AS "by"
                 FROM rx_template t JOIN app_user u ON u.id = t.user_id
                WHERE t.user_id = $1 OR (t.shared AND t.facility_id = $2) ORDER BY lower(t.name) LIMIT 300"#,
            &p![&ctx.user.id, &ctx.facility_id],
        )
        .await?;
    Ok(ok(json!({ "templates": rows })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TemplateIn {
    name: String,
    #[serde(default)]
    shared: bool,
    body: TemplateBody,
}

async fn add_template(State(st): St, Extension(ctx): Cx, body: Result<Body_<TemplateIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, WRITE, res("prescription")).await?;
    let b = take(body, "Invalid template")?;
    let mut errs = vec![];
    check_len(&mut errs, "name", &b.name, 2, 60);
    finish_checks("Invalid template", errs)?;
    let t = clean_template(&b.body);
    if t.meds.is_empty() && t.advice.is_empty() && t.tests.is_empty() {
        return Err(ApiError::bad_request("Nothing to save: add a medicine, advice or tests first"));
    }
    let r = st
        .db
        .one(
            "INSERT INTO rx_template (facility_id, user_id, name, shared, body) VALUES ($1,$2,$3,$4,$5)
             ON CONFLICT (user_id, lower(name)) DO UPDATE SET body = EXCLUDED.body, shared = EXCLUDED.shared RETURNING id",
            &[P::from(&ctx.facility_id), P::from(&ctx.user.id), P::from(b.name.trim()), P::from(b.shared), P::json(&t)],
        )
        .await?;
    Ok(created(json!({ "id": r.s("id") })))
}

async fn remove_template(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, WRITE, res("prescription")).await?;
    if !is_uuid(&id) || st.db.exec("DELETE FROM rx_template WHERE id = $1 AND user_id = $2", &p![&id, &ctx.user.id]).await? == 0 {
        return Err(ApiError::not_found("Template"));
    }
    Ok(ok(json!({ "ok": true })))
}

// ---------------------------------------------------------------- reading

const RX_COLS: &str = r#"r.id, r.rx_no AS "rxNo", r.status, r.rx_date::text AS "rxDate", r.vitals, r.complaints, r.findings, r.diagnosis, r.dx, r.meds, r.advice, r.tests,
    r.follow_up AS "followUp", r.referral, r.printed, r.repeat_of AS "repeatOf", r.doctor_id AS "doctorId", u.display_name AS doctor, r.supply,
    r.created_at AS "createdAt", r.updated_at AS "updatedAt", r.issued_at AS "issuedAt", r.cancelled_at AS "cancelledAt", r.cancel_reason AS "cancelReason",
    r.patient_id AS "patientId", r.visit_id AS "visitId", r.unit_code AS "unitCode", r.version"#;
const RX_FROM: &str = "FROM prescription r JOIN app_user u ON u.id = r.doctor_id";

fn meds_of(row: &Value) -> Vec<Med> {
    serde_json::from_value(row["meds"].clone()).unwrap_or_default()
}

/// Adds what the screens and the printed page show: each medicine's label and dose line, the hints and a one-line summary.
fn decorate(mut row: Value, allergies: &str) -> Value {
    let meds = meds_of(&row);
    row["lines"] = json!(meds.iter().map(|m| json!({ "label": rx::med_label(m), "doseLine": rx::dose_line(m) })).collect::<Vec<_>>());
    row["warnings"] = json!(rx::warnings(&meds, allergies));
    row["summary"] = json!(rx::summary_of(row["diagnosis"].as_str().unwrap_or(""), &meds, row["tests"].as_str().unwrap_or("")));
    row
}

async fn allergy_names(q: &Tx<'_>, patient_id: &str) -> ApiResult<Vec<String>> {
    Ok(q.rows("SELECT allergen FROM allergy WHERE patient_id = $1 AND status = 'active' ORDER BY recorded_at", &p![patient_id]).await?.iter().map(|a| a.s("allergen")).collect())
}

/// Vitals as written on a prescription. All optional; the same limits as the chart.
#[derive(Deserialize, Serialize, Default, Clone, PartialEq, Debug)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct Vitals {
    #[serde(skip_serializing_if = "Option::is_none")]
    bp_systolic: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bp_diastolic: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pulse: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    temp_c: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    spo2: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    weight_kg: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    height_cm: Option<f64>,
}

impl Vitals {
    fn check(&self, errs: &mut Vec<String>) {
        for (k, v, lo, hi) in [
            ("bpSystolic", self.bp_systolic, 30.0, 300.0), ("bpDiastolic", self.bp_diastolic, 10.0, 200.0), ("pulse", self.pulse, 10.0, 300.0),
            ("tempC", self.temp_c, 25.0, 45.0), ("spo2", self.spo2, 30.0, 100.0), ("weightKg", self.weight_kg, 0.3, 400.0), ("heightCm", self.height_cm, 20.0, 260.0),
        ] {
            check_num(errs, k, v, lo, hi);
        }
        if self.bp_systolic.is_some() != self.bp_diastolic.is_some() {
            errs.push("bp: give both numbers".into());
        }
        if let (Some(s), Some(d)) = (self.bp_systolic, self.bp_diastolic) {
            if d >= s {
                errs.push("bp: the lower number must be below the upper".into());
            }
        }
    }
    fn is_empty(&self) -> bool {
        *self == Vitals::default()
    }
}

const VITALS_SQL: &str = r#"SELECT bp_systolic::float AS s, bp_diastolic::float AS d, pulse::float AS p, temp_c::float AS t, spo2::float AS o, weight_kg::float AS w,
       height_cm::float AS h, (taken_at > now() - interval '24 hours') AS recent
  FROM vital_sign
 WHERE patient_id = $1 AND facility_id = $2 AND entered_in_error_at IS NULL
   AND (taken_at > now() - interval '24 hours' OR weight_kg IS NOT NULL OR height_cm IS NOT NULL)
 ORDER BY taken_at DESC LIMIT 40"#;

/// What the chart already holds: today's blood pressure, pulse, temperature and oxygen, and the last known weight and height.
fn chart_vitals(rows: &[Value]) -> Vitals {
    let mut v = Vitals::default();
    for r in rows {
        if r.b("recent") {
            if v.bp_systolic.is_none() && r.f("s").is_some() && r.f("d").is_some() {
                v.bp_systolic = r.f("s");
                v.bp_diastolic = r.f("d");
            }
            v.pulse = v.pulse.or(r.f("p"));
            v.temp_c = v.temp_c.or(r.f("t"));
            v.spo2 = v.spo2.or(r.f("o"));
        }
        v.weight_kg = v.weight_kg.or(r.f("w"));
        v.height_cm = v.height_cm.or(r.f("h"));
    }
    v
}

async fn patient_list(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    patient_row(&st.db, &ctx, &id).await?;
    chart_read(&st.db, &ctx, &id).await?;
    let can_write = ctx.has(WRITE);
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let allergies = allergy_names(&q, &id).await?;
    let allergy_text = allergies.join(", ");
    let list = q
        .rows(&format!("SELECT {RX_COLS} {RX_FROM} WHERE r.patient_id = $1 AND r.facility_id = $2 AND r.status <> 'draft' ORDER BY r.issued_at DESC LIMIT 100"), &p![&id, &ctx.facility_id])
        .await?;
    let draft = if can_write {
        q.opt(&format!("SELECT {RX_COLS} {RX_FROM} WHERE r.patient_id = $1 AND r.doctor_id = $2 AND r.status = 'draft'"), &p![&id, &ctx.user.id]).await?
    } else {
        None
    };
    let conditions = q.rows(r#"SELECT name, icd_code AS "icdCode" FROM condition WHERE patient_id = $1 AND status = 'active' ORDER BY recorded_at"#, &p![&id]).await?;
    let mut vitals = chart_vitals(&q.rows(VITALS_SQL, &p![&id, &ctx.facility_id]).await?);
    // What the desk entered when the patient arrived (why they came, their weight) is not typed again.
    let visit = q
        .opt(
            "SELECT reason, weight_kg::float AS w FROM patient_visit WHERE patient_id = $1 AND facility_id = $2 AND status = 'active' ORDER BY arrived_at DESC LIMIT 1",
            &p![&id, &ctx.facility_id],
        )
        .await?;
    if vitals.weight_kg.is_none() {
        vitals.weight_kg = visit.as_ref().and_then(|v| v.f("w"));
    }
    // Tests and scans ordered in this visit, to print under "Investigations" without typing them again.
    let ordered: Vec<String> = q
        .rows(
            "SELECT o.name FROM clinical_order o JOIN patient_visit v ON v.id = o.visit_id AND v.status = 'active'
              WHERE o.patient_id = $1 AND o.facility_id = $2 AND o.kind IN ('lab','imaging') AND o.status IN ('ordered','in_progress') ORDER BY o.ordered_at",
            &p![&id, &ctx.facility_id],
        )
        .await?
        .iter()
        .map(|o| o.s("name"))
        .collect();
    let pad = if can_write { with_pad_problems(q.one(PAD_SQL, &p![&ctx.user.id]).await?) } else { Value::Null };
    q.commit().await?;
    Ok(ok(json!({
        "canWrite": can_write,
        "pad": pad,
        "allergies": allergies,
        "conditions": conditions,
        "vitals": vitals,
        "reason": visit.as_ref().and_then(|v| v.os("reason")),
        "orderedTests": ordered,
        "draft": draft.map(|d| decorate(d, &allergy_text)),
        "prescriptions": list.into_iter().map(|r| decorate(r, &allergy_text)).collect::<Vec<_>>(),
    })))
}

/// Patient, doctor and hospital as printed. Locked into the prescription when it is issued.
async fn printed_now(q: &Tx<'_>, ctx: &Ctx, patient_id: &str, doctor_id: &str) -> ApiResult<Value> {
    let patient = q.one(&crate::modules::hospital::patient_print_sql(), &p![patient_id]).await?;
    let doctor = q.one(PAD_SQL, &p![doctor_id]).await?;
    let hospital = q.one(LETTERHEAD_SQL, &p![&ctx.facility_id]).await?;
    Ok(json!({ "patient": patient, "doctor": doctor, "hospital": hospital, "allergies": allergy_names(q, patient_id).await?.join(", ") }))
}

/// One prescription in full, as printed. A draft is shown to its own doctor as a preview.
async fn one(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    if !is_uuid(&id) {
        return Err(ApiError::not_found("Prescription"));
    }
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let mut r = q
        .opt(&format!("SELECT {RX_COLS} {RX_FROM} WHERE r.id = $1 AND r.facility_id = $2"), &p![&id, &ctx.facility_id])
        .await?
        .ok_or_else(|| ApiError::not_found("Prescription"))?;
    let pid = r.s("patientId");
    if r.s("status") == "draft" && r.s("doctorId") != ctx.user.id {
        return Err(ApiError::not_found("Prescription"));
    }
    // The pharmacy reads issued prescriptions it has to supply; everyone else needs to be able to read the chart.
    if !(ctx.has("Adm4d:dispense") && r.s("status") != "draft") {
        chart_read(&st.db, &ctx, &pid).await?;
    }
    if r.s("status") == "draft" {
        r["printed"] = printed_now(&q, &ctx, &pid, &r.s("doctorId")).await?;
        r["preview"] = json!(true);
    }
    let allergies = allergy_names(&q, &pid).await?.join(", ");
    q.commit().await?;
    Ok(ok(decorate(r, &allergies)))
}

// ---------------------------------------------------------------- writing

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DraftIn {
    #[serde(default)]
    rx_date: Option<String>,
    #[serde(default)]
    vitals: Vitals,
    #[serde(default)]
    complaints: Option<String>,
    #[serde(default)]
    findings: Option<String>,
    #[serde(default)]
    diagnosis: Option<String>,
    #[serde(default)]
    dx: Vec<Dx>,
    #[serde(default)]
    meds: Vec<Med>,
    #[serde(default)]
    advice: Option<String>,
    #[serde(default)]
    tests: Option<String>,
    #[serde(default)]
    follow_up: Option<String>,
    #[serde(default)]
    referral: Option<String>,
}

fn long_text(errs: &mut Vec<String>, path: &str, s: &Option<String>, max: usize) -> Option<String> {
    let t = s.as_ref().map(|x| rx::clean_text(x, 100_000)).filter(|x| !x.is_empty());
    if t.as_ref().is_some_and(|x| x.chars().count() > max) {
        errs.push(format!("{path}: keep it under {max} characters"));
    }
    t
}

async fn save_draft(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<DraftIn>, ApiError>) -> ApiResult<Response> {
    patient_row(&st.db, &ctx, &id).await?;
    require_permission(&st.db, &ctx, WRITE, res_id("patient", &id)).await?;
    let b = take(body, "Invalid prescription")?;
    let mut errs = vec![];
    let today = crate::modules::hr_common::today();
    let date = match b.rx_date.as_deref().map(str::trim).filter(|d| !d.is_empty()) {
        None => today,
        Some(d) => match chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d") {
            Ok(d) if d > today => {
                errs.push("rxDate: cannot be in the future".into());
                today
            }
            Ok(d) if d < today - chrono::Duration::days(7) => {
                errs.push("rxDate: cannot be more than 7 days ago".into());
                today
            }
            Ok(d) => d,
            Err(_) => {
                errs.push("rxDate: use YYYY-MM-DD".into());
                today
            }
        },
    };
    b.vitals.check(&mut errs);
    let complaints = long_text(&mut errs, "complaints", &b.complaints, 2000);
    let findings = long_text(&mut errs, "findings", &b.findings, 2000);
    let diagnosis = long_text(&mut errs, "diagnosis", &b.diagnosis, 1000);
    let advice = long_text(&mut errs, "advice", &b.advice, 3000);
    let tests = long_text(&mut errs, "tests", &b.tests, 2000);
    let follow_up = long_text(&mut errs, "followUp", &b.follow_up, 300);
    let referral = long_text(&mut errs, "referral", &b.referral, 500);
    let meds: Vec<Med> = b.meds.iter().map(rx::clean_med).filter(|m| !m.is_blank()).collect();
    if meds.len() > MAX_MEDS {
        errs.push(format!("meds: {MAX_MEDS} medicines at most on one prescription"));
    }
    let dx = rx::clean_dx(&b.dx);
    finish_checks("Invalid prescription", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let visit = active_visit(&q, &ctx, &id).await?;
    let (vid, unit) = (visit.as_ref().map(|v| v.0.clone()), visit.as_ref().map(|v| v.1.clone()));
    let r = q
        .one(
            "INSERT INTO prescription (facility_id, patient_id, visit_id, unit_code, rx_date, vitals, complaints, findings, diagnosis, dx, meds, advice, tests, follow_up, referral, doctor_id)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16)
             ON CONFLICT (patient_id, doctor_id) WHERE status = 'draft' DO UPDATE SET facility_id = EXCLUDED.facility_id, visit_id = EXCLUDED.visit_id,
               unit_code = EXCLUDED.unit_code, rx_date = EXCLUDED.rx_date, vitals = EXCLUDED.vitals, complaints = EXCLUDED.complaints, findings = EXCLUDED.findings,
               diagnosis = EXCLUDED.diagnosis, dx = EXCLUDED.dx, meds = EXCLUDED.meds, advice = EXCLUDED.advice, tests = EXCLUDED.tests, follow_up = EXCLUDED.follow_up,
               referral = EXCLUDED.referral, updated_at = now(), version = prescription.version + 1
             RETURNING id",
            &[P::from(&ctx.facility_id), P::from(&id), vid.into(), unit.into(), P::from(date.to_string()), P::json(&b.vitals), complaints.into(), findings.into(),
              diagnosis.into(), P::json(&dx), P::json(&meds), advice.into(), tests.into(), follow_up.into(), referral.into(), P::from(&ctx.user.id)],
        )
        .await?;
    let row = q.one(&format!("SELECT {RX_COLS} {RX_FROM} WHERE r.id = $1"), &p![r.s("id")]).await?;
    let allergies = allergy_names(&q, &id).await?.join(", ");
    q.commit().await?;
    Ok(ok(decorate(row, &allergies)))
}

async fn discard(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    patient_row(&st.db, &ctx, &id).await?;
    require_permission(&st.db, &ctx, WRITE, res_id("patient", &id)).await?;
    let n = st.db.exec("DELETE FROM prescription WHERE patient_id = $1 AND doctor_id = $2 AND status = 'draft'", &p![&id, &ctx.user.id]).await?;
    Ok(ok(json!({ "discarded": n > 0 })))
}

/// Vitals typed on the prescription that the chart does not have yet are written to the chart, so they are entered once.
async fn vitals_to_chart(q: &Tx<'_>, ctx: &Ctx, patient_id: &str, visit_id: Option<&str>, v: &Vitals) -> ApiResult<bool> {
    if v.is_empty() {
        return Ok(false);
    }
    let have = chart_vitals(&q.rows(VITALS_SQL, &p![patient_id, &ctx.facility_id]).await?);
    let differs = |a: Option<f64>, b: Option<f64>| match (a, b) {
        (Some(a), Some(b)) => (a - b).abs() > 0.05,
        (Some(_), None) => true,
        _ => false,
    };
    let bp = differs(v.bp_systolic, have.bp_systolic) || differs(v.bp_diastolic, have.bp_diastolic);
    let pick = |on: bool, x: Option<f64>| if on { x } else { None };
    let new = Vitals {
        bp_systolic: pick(bp, v.bp_systolic),
        bp_diastolic: pick(bp, v.bp_diastolic),
        pulse: pick(differs(v.pulse, have.pulse), v.pulse),
        temp_c: pick(differs(v.temp_c, have.temp_c), v.temp_c),
        spo2: pick(differs(v.spo2, have.spo2), v.spo2),
        weight_kg: pick(differs(v.weight_kg, have.weight_kg), v.weight_kg),
        height_cm: pick(differs(v.height_cm, have.height_cm), v.height_cm),
    };
    if new.is_empty() {
        return Ok(false);
    }
    let r = |x: Option<f64>| x.map(|n| n.round() as i64);
    q.exec(
        "INSERT INTO vital_sign (facility_id, patient_id, visit_id, bp_systolic, bp_diastolic, pulse, temp_c, spo2, weight_kg, height_cm, note, recorded_by)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,'Written on the prescription',$11)",
        &p![&ctx.facility_id, patient_id, visit_id, r(new.bp_systolic), r(new.bp_diastolic), r(new.pulse), new.temp_c.map(|t| (t * 10.0).round() / 10.0), r(new.spo2),
            new.weight_kg, new.height_cm, &ctx.user.id],
    )
    .await?;
    if let (Some(w), Some(vid)) = (new.weight_kg, visit_id) {
        q.exec("UPDATE patient_visit SET weight_kg = $2 WHERE id = $1", &p![vid, w]).await?;
    }
    Ok(true)
}

async fn issue(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    patient_row(&st.db, &ctx, &id).await?;
    require_permission(&st.db, &ctx, WRITE, res_id("patient", &id)).await?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let d = q
        .opt("SELECT * FROM prescription WHERE patient_id = $1 AND doctor_id = $2 AND status = 'draft' FOR UPDATE", &p![&id, &ctx.user.id])
        .await?
        .ok_or_else(|| ApiError::not_found("Draft prescription"))?;
    let rid = d.s("id");
    let meds = meds_of(&d);
    let pad = q.one(PAD_SQL, &p![&ctx.user.id]).await?;
    let mut problems = pad_problems(&pad);
    problems.extend(rx::issue_problems(&meds, d["advice"].as_str().unwrap_or(""), d["tests"].as_str().unwrap_or("")));
    if !problems.is_empty() {
        return Err(ApiError::conflict("not_ready", "This prescription is not ready to issue").with(json!(problems.iter().map(|m| json!({ "message": m })).collect::<Vec<_>>())));
    }
    let visit = active_visit(&q, &ctx, &id).await?;
    let (vid, unit) = (visit.as_ref().map(|v| v.0.clone()), visit.as_ref().map(|v| v.1.clone()));
    let vitals: Vitals = serde_json::from_value(d["vitals"].clone()).unwrap_or_default();
    let charted = vitals_to_chart(&q, &ctx, &id, vid.as_deref(), &vitals).await?;
    let dx: Vec<Dx> = serde_json::from_value(d["dx"].clone()).unwrap_or_default();
    let mut problems_added = 0;
    for x in &dx {
        let name: String = x.title.chars().take(120).collect();
        if ensure_condition(&q, &ctx, &id, name.trim(), Some(x.code.clone()), None).await?.1 {
            problems_added += 1;
        }
    }
    let printed = printed_now(&q, &ctx, &id, &ctx.user.id).await?;
    let now = now_iso();
    let no = format!("PR-{}{}-{:05}", &now[2..4], &now[5..7], next_seq(&q, &ctx.facility_id, "prescription").await?);
    q.exec(
        "UPDATE prescription SET status = 'issued', rx_no = $2, printed = $3, issued_at = now(), updated_at = now(), supply = $4, visit_id = $5, unit_code = $6,
           version = version + 1 WHERE id = $1",
        &[P::from(&rid), P::from(&no), P::json(&printed), P::from(if meds.is_empty() { "none" } else { "waiting" }), vid.into(), unit.into()],
    )
    .await?;
    append_audit(
        &q,
        &Audit::new("rx.issue", "success").by(&ctx).resource("prescription", &rid).details(json!({ "patientId": id, "rxNo": no, "medicines": meds.len() })),
    )
    .await?;
    let row = q.one(&format!("SELECT {RX_COLS} {RX_FROM} WHERE r.id = $1"), &p![&rid]).await?;
    let allergies = allergy_names(&q, &id).await?.join(", ");
    q.commit().await?;
    let mut out = decorate(row, &allergies);
    out["automatic"] = json!({ "vitalsCharted": charted, "problemsAdded": problems_added, "sentToPharmacy": !meds.is_empty() });
    Ok(created(out))
}

async fn lock_rx(q: &Tx<'_>, ctx: &Ctx, id: &str) -> ApiResult<Value> {
    if !is_uuid(id) {
        return Err(ApiError::not_found("Prescription"));
    }
    q.opt("SELECT * FROM prescription WHERE id = $1 AND facility_id = $2 FOR UPDATE", &p![id, &ctx.facility_id]).await?.ok_or_else(|| ApiError::not_found("Prescription"))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReasonIn {
    reason: String,
}

/// An issued prescription is never edited or deleted: it is cancelled with a reason and stays in the history.
async fn cancel(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<ReasonIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, WRITE, res_id("prescription", &id)).await?;
    let b = take(body, "Invalid request")?;
    let mut errs = vec![];
    check_len(&mut errs, "reason", &b.reason, 3, 200);
    finish_checks("Invalid request", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let r = lock_rx(&q, &ctx, &id).await?;
    if r.s("status") != "issued" {
        return Err(ApiError::conflict("not_issued", "Only an issued prescription can be cancelled"));
    }
    let given = q.one("SELECT count(*)::int AS n FROM prescription_supply WHERE prescription_id = $1 AND outcome = 'dispensed'", &p![&id]).await?.i("n");
    q.exec(
        "UPDATE prescription SET status = 'cancelled', cancelled_at = now(), cancelled_by = $2, cancel_reason = $3, supply = $4, updated_at = now(), version = version + 1 WHERE id = $1",
        &p![&id, &ctx.user.id, b.reason.trim(), if given > 0 { "done" } else { "none" }],
    )
    .await?;
    append_audit(&q, &Audit::new("rx.cancel", "success").by(&ctx).resource("prescription", &id).details(json!({ "alreadyDispensed": given }))).await?;
    q.commit().await?;
    Ok(ok(json!({ "ok": true, "alreadyDispensed": given })))
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
struct RepeatIn {
    /// Replace a draft that is already being written for this patient.
    replace: bool,
}

/// Start a new draft from an older prescription: its medicines, diagnosis, codes, advice and tests — not that visit's complaints, findings or vitals.
async fn repeat(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<RepeatIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, WRITE, res_id("prescription", &id)).await?;
    let b = body.map(|Body_(b)| b).unwrap_or_default();
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let src = lock_rx(&q, &ctx, &id).await?;
    if src.s("status") == "draft" {
        return Err(ApiError::conflict("not_issued", "Only an issued prescription can be repeated"));
    }
    let pid = src.s("patient_id");
    let mine = q.opt("SELECT id, meds, advice, tests, diagnosis FROM prescription WHERE patient_id = $1 AND doctor_id = $2 AND status = 'draft' FOR UPDATE", &p![&pid, &ctx.user.id]).await?;
    if let Some(m) = &mine {
        let empty = meds_of(m).is_empty() && ["advice", "tests", "diagnosis"].iter().all(|k| m[*k].as_str().unwrap_or("").is_empty());
        if !empty && !b.replace {
            return Err(ApiError::conflict("draft_exists", "You are already writing a prescription for this patient. Issue or discard it first."));
        }
        q.exec("DELETE FROM prescription WHERE id = $1", &p![m.s("id")]).await?;
    }
    let visit = active_visit(&q, &ctx, &pid).await?;
    let (vid, unit) = (visit.as_ref().map(|v| v.0.clone()), visit.as_ref().map(|v| v.1.clone()));
    let t = clean_template(&TemplateBody {
        diagnosis: src["diagnosis"].as_str().unwrap_or("").into(),
        dx: serde_json::from_value(src["dx"].clone()).unwrap_or_default(),
        meds: meds_of(&src),
        advice: src["advice"].as_str().unwrap_or("").into(),
        tests: src["tests"].as_str().unwrap_or("").into(),
    });
    let text = |s: &str| if s.is_empty() { None } else { Some(s.to_string()) };
    let r = q
        .one(
            "INSERT INTO prescription (facility_id, patient_id, visit_id, unit_code, rx_date, diagnosis, dx, meds, advice, tests, doctor_id, repeat_of)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12) RETURNING id",
            &[P::from(&ctx.facility_id), P::from(&pid), vid.into(), unit.into(), P::from(crate::modules::hr_common::today().to_string()), text(&t.diagnosis).into(),
              P::json(&t.dx), P::json(&t.meds), text(&t.advice).into(), text(&t.tests).into(), P::from(&ctx.user.id), P::from(&id)],
        )
        .await?;
    let row = q.one(&format!("SELECT {RX_COLS} {RX_FROM} WHERE r.id = $1"), &p![r.s("id")]).await?;
    let allergies = allergy_names(&q, &pid).await?.join(", ");
    q.commit().await?;
    Ok(created(decorate(row, &allergies)))
}

// ---------------------------------------------------------------- pharmacy

fn tight(s: &str) -> String {
    s.to_lowercase().chars().filter(|c| !c.is_whitespace() && *c != '(' && *c != ')').collect()
}

/// How many to give, where the prescription says it plainly: "1 tab", twice a day, 5 days → 10.
fn suggested_quantity(m: &Med) -> Option<f64> {
    let each: f64 = m.dose.split_whitespace().next().and_then(|n| n.replace('½', "0.5").parse().ok()).filter(|n: &f64| *n > 0.0 && *n <= 20.0)?;
    if !matches!(m.form.as_str(), "Tablet" | "Capsule" | "Sachet" | "Rotacap" | "Respules" | "Lozenge" | "Suppository" | "Patch") {
        return None;
    }
    Some((each * rx::doses_per_day(&m.timing)? * rx::duration_days(m)? as f64).ceil())
}

/// Stock items that are the same medicine as a prescribed composition, the same strength first.
fn stock_matches(m: &Med, items: &[Value]) -> Vec<Value> {
    let want = rx::ingredient_keys(&m.composition);
    if want.is_empty() {
        return vec![];
    }
    let strength = tight(&rx::parse_composition(&m.composition).iter().map(|i| i.strength.clone()).collect::<Vec<_>>().join("+"));
    let mut hits: Vec<(bool, Value)> = items
        .iter()
        .filter(|i| {
            let have = rx::ingredient_keys(&i.s("name"));
            have.len() == want.len() && want.iter().all(|k| have.contains(k))
        })
        .map(|i| {
            let same = !strength.is_empty() && tight(&i.s("strength")) == strength;
            let mut v = i.clone();
            v["sameStrength"] = json!(same);
            (same, v)
        })
        .collect();
    hits.sort_by_key(|(same, _)| !*same);
    hits.into_iter().map(|(_, v)| v).collect()
}

const DRUG_ITEMS_SQL: &str = r#"SELECT i.id, i.code, i.name, i.strength, i.form, i.base_unit AS "baseUnit", i.price_paise AS "pricePaise",
       COALESCE((SELECT sum(b.qty) FROM stock_batch b WHERE b.item_id = i.id AND (b.expiry_date IS NULL OR b.expiry_date >= current_date)), 0)::float AS "onHand"
  FROM item i WHERE i.facility_id = $1 AND i.item_type = 'drug' AND i.status = 'active' ORDER BY i.name"#;

/// Issued prescriptions whose medicines the pharmacy has not yet given or marked as bought outside.
async fn pharmacy_list(State(st): St, Extension(ctx): Cx) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm4d:dispense", res("prescription")).await?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let items = q.rows(DRUG_ITEMS_SQL, &p![&ctx.facility_id]).await?;
    let rows = q
        .rows(
            &format!(
                r#"SELECT r.id, r.rx_no AS "rxNo", r.rx_date::text AS "rxDate", r.issued_at AS "issuedAt", r.meds, r.patient_id AS "patientId", u.display_name AS doctor,
                          {PATIENT_LABEL} AS "patientLabel", p.uhid, r.unit_code AS "unitCode"
                     FROM prescription r JOIN app_user u ON u.id = r.doctor_id JOIN patient p ON p.id = r.patient_id
                    WHERE r.facility_id = $1 AND r.status = 'issued' AND r.supply = 'waiting' ORDER BY r.issued_at LIMIT 200"#
            ),
            &p![&ctx.facility_id],
        )
        .await?;
    let mut out = vec![];
    for mut r in rows {
        let rid = r.s("id");
        let meds = meds_of(&r);
        let done = q
            .rows(
                r#"SELECT s.line, s.outcome, s.quantity::float AS quantity, i.name AS "itemName" FROM prescription_supply s LEFT JOIN item i ON i.id = s.item_id
                    WHERE s.prescription_id = $1"#,
                &p![&rid],
            )
            .await?;
        let allergies = allergy_names(&q, &r.s("patientId")).await?;
        r["allergies"] = json!(allergies);
        r["warnings"] = json!(rx::warnings(&meds, &allergies.join(", ")));
        r["lines"] = json!(
            meds.iter()
                .enumerate()
                .map(|(i, m)| json!({
                    "line": i + 1,
                    "label": rx::med_label(m),
                    "doseLine": rx::dose_line(m),
                    "note": m.note,
                    "suggestedQuantity": suggested_quantity(m),
                    "matches": stock_matches(m, &items),
                    "supply": done.iter().find(|d| d.i("line") == (i + 1) as i64).cloned().unwrap_or(Value::Null),
                }))
                .collect::<Vec<_>>()
        );
        r.as_object_mut().map(|o| o.remove("meds"));
        out.push(r);
    }
    q.commit().await?;
    Ok(ok(json!({ "prescriptions": out, "items": items })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SupplyIn {
    line: i64,
    #[serde(default)]
    item_id: Option<String>,
    #[serde(default)]
    quantity: Option<f64>,
    /// The patient buys this medicine outside; nothing is taken from stock.
    #[serde(default)]
    outside: bool,
}

async fn finish_supply(q: &Tx<'_>, id: &str, lines: usize) -> ApiResult<bool> {
    let n = q.one("SELECT count(*)::int AS n FROM prescription_supply WHERE prescription_id = $1", &p![id]).await?.i("n");
    let done = n as usize >= lines;
    if done {
        q.exec("UPDATE prescription SET supply = 'done', updated_at = now(), version = version + 1 WHERE id = $1", &p![id]).await?;
    }
    Ok(done)
}

/// Give one medicine of a prescription from stock (earliest expiry first; the bill and the patient's orders are
/// updated), or record that the patient buys it outside.
async fn supply(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<SupplyIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm4d:dispense", res_id("prescription", &id)).await?;
    let b = take(body, "Invalid request")?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let r = lock_rx(&q, &ctx, &id).await?;
    if r.s("status") != "issued" || r.s("supply") != "waiting" {
        return Err(ApiError::conflict("not_waiting", "This prescription is not waiting at the pharmacy"));
    }
    let meds = meds_of(&r);
    if b.line < 1 || b.line as usize > meds.len() {
        return Err(ApiError::bad_request("line: no such medicine on this prescription"));
    }
    if q.opt("SELECT 1 AS x FROM prescription_supply WHERE prescription_id = $1 AND line = $2", &p![&id, b.line]).await?.is_some() {
        return Err(ApiError::conflict("already_done", "This medicine has already been dealt with"));
    }
    let m = &meds[b.line as usize - 1];
    let mut batches = json!([]);
    if b.outside {
        q.exec("INSERT INTO prescription_supply (prescription_id, line, outcome, done_by) VALUES ($1,$2,'outside',$3)", &p![&id, b.line, &ctx.user.id]).await?;
    } else {
        let item_id = b.item_id.clone().filter(|i| is_uuid(i)).ok_or_else(|| ApiError::bad_request("itemId: choose the stock item to give"))?;
        let qty = b.quantity.ok_or_else(|| ApiError::bad_request("quantity: how many to give"))?;
        let mut errs = vec![];
        check_num(&mut errs, "quantity", Some(qty), 0.01, 10_000.0);
        finish_checks("Invalid quantity", errs)?;
        let item = q
            .opt("SELECT id, name, strength, COALESCE(price_paise, 0) AS price FROM item WHERE id = $1 AND facility_id = $2 AND item_type = 'drug' AND status = 'active'", &p![&item_id, &ctx.facility_id])
            .await?
            .ok_or_else(|| ApiError::not_found("Medicine"))?;
        let label = format!("{}{}", item.s("name"), item.os("strength").map(|s| format!(" {s}")).unwrap_or_default());
        let now = now_iso();
        let no = format!("RX-{}{}-{:05}", &now[2..4], &now[5..7], next_seq(&q, &ctx.facility_id, "rx").await?);
        let instructions: String = rx::dose_line(m).chars().take(300).collect();
        let order = q
            .one(
                "INSERT INTO clinical_order (facility_id, order_no, patient_id, visit_id, kind, item_id, name, status, instructions, quantity, dispensed_qty, ordering_unit,
                   ordered_by, completed_by, completed_at, prescription_id)
                 VALUES ($1,$2,$3,$4,'drug',$5,$6,'completed',$7,$8,$8,$9,$10,$11,now(),$12) RETURNING id",
                &p![&ctx.facility_id, &no, r.s("patient_id"), r.os("visit_id"), &item_id, &label, if instructions.is_empty() { None } else { Some(instructions) }, qty,
                    r.os("unit_code"), r.s("doctor_id"), &ctx.user.id, &id],
            )
            .await?
            .s("id");
        batches = json!(crate::modules::stock::take_fefo(&q, &ctx, &item_id, qty, "dispense", None, Some(&order), None).await?);
        add_charge(&q, &ctx, &r.s("patient_id"), r.os("visit_id").as_deref(), "dispense", Some(&order), &label, qty, item.i("price")).await?;
        q.exec(
            "INSERT INTO prescription_supply (prescription_id, line, outcome, item_id, quantity, order_id, done_by) VALUES ($1,$2,'dispensed',$3,$4,$5,$6)",
            &p![&id, b.line, &item_id, qty, &order, &ctx.user.id],
        )
        .await?;
    }
    let done = finish_supply(&q, &id, meds.len()).await?;
    append_audit(
        &q,
        &Audit::new("pharmacy.supply", "success").by(&ctx).resource("prescription", &id).details(json!({ "line": b.line, "outside": b.outside, "qty": b.quantity })),
    )
    .await?;
    q.commit().await?;
    Ok(ok(json!({ "batches": batches, "completed": done })))
}

/// The rest of the medicines are bought outside: the prescription leaves the pharmacy's queue.
async fn close_supply(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm4d:dispense", res_id("prescription", &id)).await?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let r = lock_rx(&q, &ctx, &id).await?;
    if r.s("status") != "issued" || r.s("supply") != "waiting" {
        return Err(ApiError::conflict("not_waiting", "This prescription is not waiting at the pharmacy"));
    }
    let lines = meds_of(&r).len();
    let n = q
        .exec(
            "INSERT INTO prescription_supply (prescription_id, line, outcome, done_by)
             SELECT $1, g, 'outside', $3 FROM generate_series(1, $2::int) g ON CONFLICT (prescription_id, line) DO NOTHING",
            &p![&id, lines, &ctx.user.id],
        )
        .await?;
    finish_supply(&q, &id, lines).await?;
    append_audit(&q, &Audit::new("pharmacy.supply_close", "success").by(&ctx).resource("prescription", &id).details(json!({ "outside": n }))).await?;
    q.commit().await?;
    Ok(ok(json!({ "ok": true, "markedOutside": n })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lists_load_and_search() {
        assert!(COMPOSITIONS.len() > 15_000, "{}", COMPOSITIONS.len());
        assert!(ICD.len() > 15_000, "{}", ICD.len());
        assert!(RXNORM.len() > 10_000, "{}", RXNORM.len());
        assert_eq!(rx::search_compositions(&COMPOSITIONS, "pan 40", 12)[0].comp, "Pantoprazole (40mg)");
        assert!(rx::search_icd(&ICD, "type 2 diab", 12).iter().any(|e| e.title == "Type 2 diabetes mellitus"));
        assert!(rxnorm_codes("Paracetamol (650mg)").iter().any(|r| r.name == "acetaminophen" && r.us));
        // Every United States name MOHAN maps an Indian name to is one RxNorm really lists.
        for (ours, us) in rx::US_NAMES {
            assert!(RXNORM.contains_key(*us), "{ours} → {us} is not in RxNorm");
        }
    }

    #[test]
    fn quantity_is_suggested_only_when_the_prescription_says_it_plainly() {
        let m = |dose: &str, timing: &str, n: i64, unit: &str, form: &str| Med { dose: dose.into(), timing: timing.into(), n: Some(n), unit: unit.into(), form: form.into(), ..Default::default() };
        assert_eq!(suggested_quantity(&m("1 tab", "1-0-1", 5, "days", "Tablet")), Some(10.0));
        assert_eq!(suggested_quantity(&m("½ tab", "1-1-1", 1, "weeks", "Tablet")), Some(11.0));
        assert_eq!(suggested_quantity(&m("5 ml", "1-0-1", 5, "days", "Syrup")), None);
        assert_eq!(suggested_quantity(&m("1 tab", "SOS", 5, "days", "Tablet")), None);
        assert_eq!(suggested_quantity(&m("1 tab", "1-0-1", 0, "continue", "Tablet")), None);
    }

    #[test]
    fn stock_is_matched_by_generic_name_and_strength() {
        let items = vec![
            json!({ "id": "a", "name": "Paracetamol", "strength": "500 mg" }),
            json!({ "id": "b", "name": "Paracetamol", "strength": "650 mg" }),
            json!({ "id": "c", "name": "Amoxicillin + Clavulanic acid", "strength": "500 mg + 125 mg" }),
            json!({ "id": "d", "name": "Amoxicillin", "strength": "500 mg" }),
        ];
        let ids = |c: &str| stock_matches(&Med { composition: c.into(), ..Default::default() }, &items).iter().map(|v| v.s("id")).collect::<Vec<_>>();
        assert_eq!(ids("Paracetamol (650mg)"), ["b", "a"]);
        assert_eq!(ids("Amoxycillin (500mg) + Clavulanic Acid (125mg)"), ["c"]);
        assert_eq!(ids("Amoxycillin (250mg)"), ["d"]);
        assert!(ids("Pantoprazole (40mg)").is_empty());
    }
}
