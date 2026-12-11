//! Adm1a — patients: search, the patient record (details + visits), editing details and confirming identity,
//! and the list of everyone currently in the hospital (active visits). Features modelled on OpenMRS patient
//! search, registration and active visits; MOHAN's own code and data model.
use crate::app::{AppState, Body_, Cx, St, ok, take};
use crate::db::RowExt;
use crate::error::{ApiError, ApiResult};
use crate::modules::ed_common::*;
use crate::p;
use crate::platform::audit::{Audit, append_audit, audit_standalone};
use crate::platform::authz::{require_permission, res, res_id};
use axum::extract::{Path, Query};
use axum::response::Response;
use axum::routing::get;
use axum::{Extension, Router, extract::State};
use serde::Deserialize;
use serde_json::{Value, json};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/v1/patients", get(search))
        .route("/v1/patients/{id}", get(detail).post(edit))
        .route("/v1/visits/active", get(active_visits))
        .route("/v1/address/districts", get(districts))
}

/// Patient columns for lists (search results, active visits).
const LIST_COLS: &str = r#"p.id, p.uhid, COALESCE(p.given_name || COALESCE(' ' || p.family_name, ''), p.alias) AS label,
    p.sex_admin AS sex, p.age_estimate_years::float AS "ageYears", p.age_is_estimate AS "ageIsEstimate",
    p.phone, p.is_provisional AS provisional, p.abha_number AS "abhaNumber""#;

#[derive(Deserialize)]
struct SearchQuery {
    q: Option<String>,
}

/// Find patients by name, alias, UHID, ABHA number or phone. Results show where each patient is now.
async fn search(State(st): St, Extension(ctx): Cx, Query(qs): Query<SearchQuery>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm1a:patient.read", res("patient")).await?;
    let q = qs.q.unwrap_or_default().trim().to_string();
    if q.chars().count() < 2 {
        return Ok(ok(json!({ "patients": [] })));
    }
    let q: String = q.chars().take(80).collect();
    let like = format!("%{}%", q.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
    let digits: String = q.chars().filter(|c| c.is_ascii_digit()).collect();
    // Phone and ABHA columns are compared as digits only; "-" can never match them.
    let digits_like = if digits.len() >= 4 { format!("%{digits}%") } else { "-".into() };
    // A full UHID with a wrong check digit is a typing mistake: say so rather than "not found".
    let uhid_typo = mohan_core::records::uhid_check(&q) == Some(false);
    let sounds: Vec<String> = mohan_core::records::phonetic_words(&q);
    let rows = st
        .db
        .rows(
            &format!(
                r#"SELECT {LIST_COLS}, v.unit_code AS "unitCode", v.id AS "visitId", v.ed_episode_id AS "edEpisodeId",
                          (SELECT max(x.arrived_at) FROM patient_visit x WHERE x.patient_id = p.id) AS "lastSeen"
                     FROM patient p
                     LEFT JOIN patient_visit v ON v.patient_id = p.id AND v.status = 'active'
                    WHERE p.org_id = $1 AND (
                          p.uhid ILIKE $2 OR p.alias ILIKE $2
                       OR (COALESCE(p.given_name, '') || ' ' || COALESCE(p.family_name, '')) ILIKE $2
                       OR (COALESCE(p.family_name, '') || ' ' || COALESCE(p.given_name, '')) ILIKE $2
                       OR regexp_replace(COALESCE(p.phone, ''), '[^0-9]', '', 'g') LIKE $3
                       OR COALESCE(p.abha_number, '') LIKE $3
                       OR p.given_phonetic = ANY($4::text[]) OR p.family_phonetic = ANY($4::text[]))
                    ORDER BY (v.id IS NULL), p.created_at DESC
                    LIMIT 25"#
            ),
            &[crate::db::P::from(&ctx.org_id), crate::db::P::from(&like), crate::db::P::from(&digits_like), crate::db::P::arr(&sounds)],
        )
        .await?;
    // Exact text matches first; sound-alike matches are marked.
    let ql = q.to_lowercase();
    let mut rows: Vec<Value> = rows
        .into_iter()
        .map(|mut r| {
            let exact = r.s("label").to_lowercase().contains(&ql) || r.s("uhid").to_lowercase().contains(&ql)
                || r.os("phone").is_some_and(|p| digits.len() >= 4 && p.chars().filter(|c| c.is_ascii_digit()).collect::<String>().contains(&digits))
                || r.os("abhaNumber").is_some_and(|a| digits.len() >= 4 && a.contains(&digits));
            r["soundsLike"] = json!(!exact);
            r
        })
        .collect();
    rows.sort_by_key(|r| (r["unitCode"].is_null(), r.b("soundsLike")));
    // The search text may be a name, so only its length is audited.
    audit_standalone(&st.db, &Audit::new("patient.search", "success").by(&ctx).resource("patient", "search")
        .details(json!({ "queryLength": q.chars().count(), "results": rows.len() }))).await?;
    Ok(ok(json!({ "patients": rows, "uhidTypo": uhid_typo })))
}

/// The patient record: details, current placement, every visit with its moves, emergency episodes.
async fn detail(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm1a:patient.read", res_id("patient", &id)).await?;
    if !is_uuid(&id) {
        return Err(ApiError::not_found("Patient"));
    }
    let patient = st
        .db
        .opt(
            r#"SELECT p.id, p.uhid, p.name_known AS "nameKnown", p.given_name AS "givenName", p.family_name AS "familyName", p.alias,
                      p.sex_admin AS sex, p.birth_date AS "birthDate", p.age_estimate_years::float AS "ageYears", p.age_is_estimate AS "ageIsEstimate",
                      p.phone, p.address_line AS "addressLine", p.city_village AS "cityVillage", p.district, p.state, p.pin_code AS "pinCode",
                      p.abha_number AS "abhaNumber", p.other_id_type AS "otherIdType", p.other_id_value AS "otherIdValue",
                      p.kin_name AS "kinName", p.kin_relation AS "kinRelation", p.kin_phone AS "kinPhone",
                      p.is_provisional AS provisional, p.verified_at AS "verifiedAt", vu.display_name AS "verifiedBy",
                      p.created_at AS "registeredAt", p.updated_at AS "updatedAt", p.version
                 FROM patient p LEFT JOIN app_user vu ON vu.id = p.verified_by
                WHERE p.id = $1 AND p.org_id = $2"#,
            &p![&id, &ctx.org_id],
        )
        .await?
        .ok_or_else(|| ApiError::not_found("Patient"))?;
    let visits = st
        .db
        .rows(
            r#"SELECT v.id, v.unit_code AS "unitCode", v.reason, v.arrival_mode AS "arrivalMode", v.arrived_at AS "arrivedAt",
                      v.status, v.closed_at AS "closedAt", v.close_reason AS "closeReason", v.version, v.ed_episode_id AS "edEpisodeId",
                      COALESCE((SELECT json_agg(json_build_object('from', m.from_unit, 'to', m.to_unit, 'reason', m.reason, 'at', m.at, 'by', u.display_name) ORDER BY m.id)
                                  FROM patient_visit_move m JOIN app_user u ON u.id = m.actor_id WHERE m.visit_id = v.id), '[]'::json) AS moves
                 FROM patient_visit v WHERE v.patient_id = $1 AND v.facility_id = $2 ORDER BY v.arrived_at DESC"#,
            &p![&id, &ctx.facility_id],
        )
        .await?;
    let episodes = st
        .db
        .rows(
            r#"SELECT e.id, e.episode_no AS "episodeNo", e.arrival_at AS "arrivalAt", e.presentation, e.status, e.triage_category AS "triageCategory",
                      e.disposition FROM ed_episode e WHERE e.patient_id = $1 AND e.facility_id = $2 ORDER BY e.arrival_at DESC"#,
            &p![&id, &ctx.facility_id],
        )
        .await?;
    let appointments = st
        .db
        .rows(
            &format!(
                r#"SELECT a.id, a.unit_code AS "unitCode", a.starts_at AS "startsAt", a.duration_min AS "durationMin", a.reason,
                          {} AS status, u.display_name AS provider, a.version
                     FROM appointment a LEFT JOIN app_user u ON u.id = a.provider_id
                    WHERE a.patient_id = $1 AND a.facility_id = $2 ORDER BY a.starts_at DESC LIMIT 50"#,
                crate::modules::appointments::SHOWN_STATUS
            ),
            &p![&id, &ctx.facility_id],
        )
        .await?;
    let lists = st
        .db
        .rows(
            "SELECT l.id, l.name FROM patient_list_member m JOIN patient_list l ON l.id = m.list_id
              WHERE m.patient_id = $1 AND l.facility_id = $2 AND l.deleted_at IS NULL ORDER BY l.name",
            &p![&id, &ctx.facility_id],
        )
        .await?;
    audit_standalone(&st.db, &Audit::new("patient.read", "success").by(&ctx).resource("patient", &id)).await?;
    let flags = crate::modules::chart::banner_flags(&st.db, &ctx, &id).await?;
    Ok(ok(json!({ "patient": patient, "visits": visits, "episodes": episodes, "appointments": appointments, "lists": lists, "flags": flags })))
}

/// Editable details. Every field is sent; an empty or absent optional field clears it.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Edit {
    expected_version: i64,
    #[serde(default)]
    given_name: Option<String>,
    #[serde(default)]
    family_name: Option<String>,
    sex_admin: String,
    #[serde(default)]
    birth_date: Option<String>,
    #[serde(default)]
    age_years: Option<f64>,
    #[serde(default)]
    age_is_estimate: Option<bool>,
    #[serde(default)]
    phone: Option<String>,
    #[serde(default)]
    address_line: Option<String>,
    #[serde(default)]
    city_village: Option<String>,
    #[serde(default)]
    district: Option<String>,
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    pin_code: Option<String>,
    #[serde(default)]
    abha_number: Option<String>,
    #[serde(default)]
    other_id_type: Option<String>,
    #[serde(default)]
    other_id_value: Option<String>,
    #[serde(default)]
    kin_name: Option<String>,
    #[serde(default)]
    kin_relation: Option<String>,
    #[serde(default)]
    kin_phone: Option<String>,
    /// true = identity checked against a document; clears "provisional".
    #[serde(default)]
    verified: bool,
}

fn clean(s: &Option<String>) -> Option<String> {
    s.as_ref().map(|x| x.trim().to_string()).filter(|x| !x.is_empty())
}

async fn edit(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<Edit>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm1a:patient.edit", res_id("patient", &id)).await?;
    let b = take(body, "Invalid patient details")?;
    let given = clean(&b.given_name);
    let family = clean(&b.family_name);
    let phone = clean(&b.phone);
    let address_line = clean(&b.address_line);
    let city = clean(&b.city_village);
    let district = clean(&b.district);
    let state = clean(&b.state);
    let pin = clean(&b.pin_code);
    let abha: Option<String> = clean(&b.abha_number).map(|a| a.chars().filter(|c| c.is_ascii_digit()).collect());
    let other_type = clean(&b.other_id_type);
    let other_value = clean(&b.other_id_value);
    let kin_name = clean(&b.kin_name);
    let kin_relation = clean(&b.kin_relation);
    let kin_phone = clean(&b.kin_phone);
    let mut errs = vec![];
    for (k, v, max) in [
        ("givenName", &given, 80), ("familyName", &family, 80), ("addressLine", &address_line, 200), ("cityVillage", &city, 100),
        ("district", &district, 80), ("state", &state, 80), ("otherIdType", &other_type, 40), ("otherIdValue", &other_value, 40),
        ("kinName", &kin_name, 120), ("kinRelation", &kin_relation, 40),
    ] {
        if let Some(x) = v {
            check_len(&mut errs, k, x, 1, max);
        }
    }
    check_enum(&mut errs, "sexAdmin", &b.sex_admin, &["male", "female", "other", "unknown"]);
    check_num(&mut errs, "ageYears", b.age_years, 0.0, 129.0);
    let phone_re = regex::Regex::new(r"^[0-9+ -]{6,20}$").unwrap();
    for (k, v) in [("phone", &phone), ("kinPhone", &kin_phone)] {
        if v.as_ref().is_some_and(|x| !phone_re.is_match(x)) {
            errs.push(format!("{k}: invalid"));
        }
    }
    if pin.as_ref().is_some_and(|x| !regex::Regex::new(r"^[1-9][0-9]{5}$").unwrap().is_match(x)) {
        errs.push("pinCode: must be a 6-digit PIN code".into());
    }
    if abha.as_ref().is_some_and(|a| a.len() != 14) {
        errs.push("abhaNumber: must have 14 digits".into());
    }
    if other_type.is_some() != other_value.is_some() {
        errs.push("otherId: give both the kind of ID and its number".into());
    }
    finish_checks("Invalid patient details", errs)?;
    if family.is_some() && given.is_none() {
        return Err(ApiError::bad_request("A family name needs a given name"));
    }
    if b.verified && given.is_none() {
        return Err(ApiError::bad_request("A patient can only be confirmed with a name"));
    }
    let birth_date = match clean(&b.birth_date) {
        Some(d) => Some(chrono::NaiveDate::parse_from_str(&d, "%Y-%m-%d").map_err(|_| ApiError::bad_request("birthDate: use YYYY-MM-DD"))?),
        None => None,
    };
    let today = chrono::Utc::now().date_naive();
    if birth_date.is_some_and(|d| d > today || d < today - chrono::Duration::days(130 * 366)) {
        return Err(ApiError::bad_request("birthDate: not a plausible date of birth"));
    }
    // A date of birth gives the exact age; otherwise the age entered (estimated or not).
    let (age, age_est) = match birth_date {
        Some(d) => (Some(today.years_since(d).unwrap_or(0) as f64), false),
        None => (b.age_years, b.age_is_estimate.unwrap_or(true)),
    };

    let mut conn = st.db.conn().await?;
    let q = conn.begin().await?;
    let cur = q
        .opt("SELECT * FROM patient WHERE id = $1 AND org_id = $2 FOR UPDATE", &p![&id, &ctx.org_id])
        .await?
        .ok_or_else(|| ApiError::not_found("Patient"))?;
    if cur.i("version") != b.expected_version {
        return Err(ApiError::conflict("version_conflict", "These details were changed by someone else; reload and retry")
            .with(json!({ "currentVersion": cur.i("version") })));
    }
    if given.is_none() && cur.b("name_known") {
        return Err(ApiError::bad_request("The patient's name cannot be removed once known"));
    }
    if let Some(a) = &abha {
        if let Some(other) = q.opt("SELECT uhid FROM patient WHERE org_id = $1 AND abha_number = $2 AND id <> $3", &p![&ctx.org_id, a, &id]).await? {
            return Err(ApiError::conflict("duplicate_patient", format!("This ABHA number belongs to patient {} — the two records may be the same person", other.s("uhid"))));
        }
    }
    let verified = b.verified || (cur.os("verified_at").is_some() && !cur.b("is_provisional"));
    q.exec(
        "UPDATE patient SET name_known = $2, given_name = $3, family_name = $4, sex_admin = $5, birth_date = $6, age_estimate_years = $7,
            age_is_estimate = $8, phone = $9, address_line = $10, city_village = $11, district = $12, state = $13, pin_code = $14,
            abha_number = $15, other_id_type = $16, other_id_value = $17, kin_name = $18, kin_relation = $19, kin_phone = $20,
            given_phonetic = $24, family_phonetic = $25,
            is_provisional = $21, verified_at = CASE WHEN $22::boolean AND verified_at IS NULL THEN now() ELSE verified_at END,
            verified_by = CASE WHEN $22::boolean AND verified_by IS NULL THEN $23::uuid ELSE verified_by END,
            updated_at = now(), version = version + 1
          WHERE id = $1",
        &p![&id, given.is_some(), given.clone(), family.clone(), &b.sex_admin, birth_date.map(|d| d.to_string()), age, age_est, phone.clone(),
            address_line.clone(), city.clone(), district.clone(), state.clone(), pin.clone(), abha.clone(), other_type.clone(), other_value.clone(),
            kin_name.clone(), kin_relation.clone(), kin_phone.clone(), !verified, b.verified, &ctx.user.id,
            given.as_deref().map(mohan_core::records::phonetic), family.as_deref().map(mohan_core::records::phonetic)],
    )
    .await?;
    // Which fields changed — never their values (they are personal data).
    let changed: Vec<&str> = [
        ("name", cur.os("given_name") != given || cur.os("family_name") != family),
        ("sex", cur.s("sex_admin") != b.sex_admin),
        ("birthDate/age", cur.os("birth_date") != birth_date.map(|d| d.to_string()) || cur.f("age_estimate_years") != age),
        ("phone", cur.os("phone") != phone),
        ("address", cur.os("address_line") != address_line || cur.os("city_village") != city || cur.os("district") != district
            || cur.os("state") != state || cur.os("pin_code") != pin),
        ("abha", cur.os("abha_number") != abha),
        ("otherId", cur.os("other_id_type") != other_type || cur.os("other_id_value") != other_value),
        ("nextOfKin", cur.os("kin_name") != kin_name || cur.os("kin_relation") != kin_relation || cur.os("kin_phone") != kin_phone),
        ("identityConfirmed", b.verified && cur.b("is_provisional")),
    ]
    .into_iter()
    .filter(|(_, c)| *c)
    .map(|(k, _)| k)
    .collect();
    append_audit(&q, &Audit::new("patient.edit", "success").by(&ctx).resource("patient", &id).details(json!({ "changed": changed }))).await?;
    q.commit().await?;
    Ok(ok(json!({ "id": id, "version": cur.i("version") + 1, "provisional": !verified, "changed": changed })))
}

/// Everyone currently placed in a Medical section, oldest arrival first.
async fn active_visits(State(st): St, Extension(ctx): Cx) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm1a:patient.read", res("patient_visit")).await?;
    let rows: Vec<Value> = st
        .db
        .rows(
            &format!(
                r#"SELECT v.id AS "visitId", v.version AS "visitVersion", v.unit_code AS "unitCode", v.reason, v.arrived_at AS "arrivedAt", v.unit_since AS "unitSince",
                          v.ed_episode_id AS "edEpisodeId", e.triage_category AS "triageCategory", {LIST_COLS}
                     FROM patient_visit v JOIN patient p ON p.id = v.patient_id LEFT JOIN ed_episode e ON e.id = v.ed_episode_id
                    WHERE v.facility_id = $1 AND v.status = 'active'
                    ORDER BY v.unit_code, v.arrived_at"#
            ),
            &p![&ctx.facility_id],
        )
        .await?;
    Ok(ok(json!({ "visits": rows, "serverTime": now_iso() })))
}

#[derive(Deserialize)]
struct DistrictQ {
    state: Option<String>,
}

/// Districts already used for a state (the address list learns from registrations), plus the state list.
async fn districts(State(st): St, Extension(ctx): Cx, Query(qs): Query<DistrictQ>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm1a:patient.read", res("patient")).await?;
    let rows = match qs.state.filter(|s| !s.is_empty()) {
        Some(state) => st
            .db
            .rows(
                "SELECT DISTINCT initcap(trim(district)) AS d FROM patient WHERE org_id = $1 AND lower(state) = lower($2) AND district IS NOT NULL ORDER BY 1 LIMIT 200",
                &p![&ctx.org_id, &state],
            )
            .await?
            .into_iter()
            .map(|r| r.s("d"))
            .collect::<Vec<_>>(),
        None => vec![],
    };
    Ok(ok(json!({ "districts": rows, "states": mohan_core::records::INDIAN_STATES })))
}
