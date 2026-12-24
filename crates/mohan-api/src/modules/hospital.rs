//! The hospital's own details (Adm3a): name, address, phone, registration numbers, logo and paper size.
//! Entered once here; every printed page (prescription, bill, receipt, report, certificate) takes them from here.
use crate::app::{AppState, Body_, Cx, St, ok, take};
use crate::db::Db;
use crate::error::{ApiError, ApiResult};
use crate::modules::chart::opt_text;
use crate::modules::ed_common::*;
use crate::p;
use crate::platform::audit::{Audit, audit_standalone};
use crate::platform::authz::{require_permission, res};
use crate::platform::context::Ctx;
use axum::response::Response;
use axum::routing::get;
use axum::{Extension, Router, extract::State};
use serde::Deserialize;
use serde_json::{Value, json};

pub fn routes() -> Router<AppState> {
    Router::new().route("/v1/hospital", get(read).post(save))
}

/// The letterhead of a facility ($1 = its id).
pub const LETTERHEAD_SQL: &str = r#"SELECT f.code, f.name, o.name AS "orgName", f.address, f.phone, f.email, f.website, f.tagline, f.registration_no AS "registrationNo", f.gstin,
    f.drug_licence_no AS "drugLicenceNo", f.timings, f.logo, f.rx_paper AS "rxPaper", f.print_footer AS "printFooter", f.updated_at AS "updatedAt"
  FROM facility f JOIN organization o ON o.id = f.org_id WHERE f.id = $1"#;

/// The letterhead of the facility the user is signed in to.
pub async fn letterhead(db: &Db, ctx: &Ctx) -> ApiResult<Value> {
    db.one(LETTERHEAD_SQL, &p![&ctx.facility_id]).await
}

async fn read(State(st): St, Extension(ctx): Cx) -> ApiResult<Response> {
    let mut h = letterhead(&st.db, &ctx).await?;
    h["canEdit"] = json!(ctx.has("Adm3a:hospital.manage"));
    // A demonstration copy says so on its printed pages.
    h["demo"] = json!(is_demo(&st.db, &ctx).await?);
    h["demoOpen"] = json!(crate::platform::auth::demo_open(&st.db).await?);
    Ok(ok(h))
}

/// Whether the signed-in person is in the demonstration hospital.
pub async fn is_demo(db: &Db, ctx: &Ctx) -> ApiResult<bool> {
    use crate::db::RowExt;
    Ok(db.opt("SELECT is_demo FROM organization WHERE id = $1", &p![&ctx.org_id]).await?.is_some_and(|o| o.b("is_demo")))
}

/// The patient as printed on a page: name, UHID, age, sex, phone and address. $1 = patient id.
pub fn patient_print_sql() -> String {
    format!(
        r#"SELECT {} AS name, p.uhid, p.sex_admin AS sex, p.phone,
                  COALESCE(date_part('year', age(current_date, p.birth_date))::float, p.age_estimate_years::float) AS age,
                  (date_part('year', age(current_date, p.birth_date)) * 12 + date_part('month', age(current_date, p.birth_date)))::float AS "ageMonths",
                  (p.birth_date IS NULL AND p.age_is_estimate) AS "ageIsEstimate",
                  NULLIF(concat_ws(', ', NULLIF(p.address_line, ''), NULLIF(p.city_village, ''), NULLIF(p.district, '')), '') AS address
             FROM patient p WHERE p.id = $1"#,
        crate::modules::ed_common::PATIENT_LABEL
    )
}

pub async fn patient_print(db: &Db, patient_id: &str) -> ApiResult<Value> {
    db.one(&patient_print_sql(), &p![patient_id]).await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct HospitalIn {
    name: String,
    #[serde(default)]
    address: Option<String>,
    #[serde(default)]
    phone: Option<String>,
    #[serde(default)]
    email: Option<String>,
    #[serde(default)]
    website: Option<String>,
    #[serde(default)]
    tagline: Option<String>,
    #[serde(default)]
    registration_no: Option<String>,
    #[serde(default)]
    gstin: Option<String>,
    #[serde(default)]
    drug_licence_no: Option<String>,
    #[serde(default)]
    timings: Option<String>,
    /// A picture as a data: URL (PNG, JPEG or WebP, up to about 300 KB). Empty removes it; absent keeps the present one.
    #[serde(default)]
    logo: Option<String>,
    #[serde(default)]
    rx_paper: Option<String>,
    #[serde(default)]
    print_footer: Option<String>,
}

pub fn gstin_ok(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 15
        && b[..2].iter().all(u8::is_ascii_digit)
        && b[2..7].iter().all(u8::is_ascii_uppercase)
        && b[7..11].iter().all(u8::is_ascii_digit)
        && b[11].is_ascii_uppercase()
        && b[12].is_ascii_alphanumeric()
        && b[13] == b'Z'
        && b[14].is_ascii_alphanumeric()
}

async fn save(State(st): St, Extension(ctx): Cx, body: Result<Body_<HospitalIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm3a:hospital.manage", res("facility")).await?;
    let b = take(body, "Invalid hospital details")?;
    let mut errs = vec![];
    check_len(&mut errs, "name", &b.name, 3, 120);
    let address = opt_text(&mut errs, "address", &b.address, 300);
    let phone = opt_text(&mut errs, "phone", &b.phone, 60);
    let email = opt_text(&mut errs, "email", &b.email, 120);
    if email.as_ref().is_some_and(|e| !e.contains('@') || e.contains(char::is_whitespace)) {
        errs.push("email: not an email address".into());
    }
    let website = opt_text(&mut errs, "website", &b.website, 120);
    let tagline = opt_text(&mut errs, "tagline", &b.tagline, 120);
    let registration_no = opt_text(&mut errs, "registrationNo", &b.registration_no, 60);
    let gstin = opt_text(&mut errs, "gstin", &b.gstin, 15).map(|g| g.to_uppercase());
    if gstin.as_ref().is_some_and(|g| !gstin_ok(g)) {
        errs.push("gstin: a GSTIN has 15 characters, like 24ABCDE1234F1Z5".into());
    }
    let drug_licence_no = opt_text(&mut errs, "drugLicenceNo", &b.drug_licence_no, 80);
    let timings = opt_text(&mut errs, "timings", &b.timings, 120);
    let footer = opt_text(&mut errs, "printFooter", &b.print_footer, 200);
    let paper = b.rx_paper.clone().unwrap_or_else(|| "A4".into());
    check_enum(&mut errs, "rxPaper", &paper, mohan_core::rx::PAPERS);
    if let Some(l) = b.logo.as_ref().filter(|l| !l.is_empty()) {
        let kind_ok = ["data:image/png;base64,", "data:image/jpeg;base64,", "data:image/webp;base64,"].iter().any(|p| l.starts_with(p));
        let data_ok = l.split_once(',').is_some_and(|(_, d)| !d.is_empty() && d.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'+' || c == b'/' || c == b'='));
        if !kind_ok || !data_ok {
            errs.push("logo: use a PNG, JPEG or WebP picture".into());
        } else if l.len() > 420_000 {
            errs.push("logo: the picture is too large (keep it under 300 KB)".into());
        }
    }
    finish_checks("Invalid hospital details", errs)?;
    st.db
        .exec(
            "UPDATE facility SET name = $2, address = $3, phone = $4, email = $5, website = $6, tagline = $7, registration_no = $8, gstin = $9, drug_licence_no = $10,
               timings = $11, rx_paper = $12, print_footer = $13, logo = CASE WHEN $14::boolean THEN NULLIF($15, '') ELSE logo END, updated_at = now(), updated_by = $16
             WHERE id = $1",
            &p![&ctx.facility_id, b.name.trim(), address, phone, email, website, tagline, registration_no, gstin, drug_licence_no, timings, &paper, footer,
                b.logo.is_some(), b.logo.clone().unwrap_or_default(), &ctx.user.id],
        )
        .await?;
    audit_standalone(&st.db, &Audit::new("hospital.update", "success").by(&ctx).resource("facility", &ctx.facility_id)).await?;
    let mut h = letterhead(&st.db, &ctx).await?;
    h["canEdit"] = json!(true);
    Ok(ok(h))
}

#[cfg(test)]
mod tests {
    #[test]
    fn gstin_shape() {
        assert!(super::gstin_ok("24ABCDE1234F1Z5"));
        assert!(!super::gstin_ok("24ABCDE1234F1X5"));
        assert!(!super::gstin_ok("ABCDE1234F"));
    }
}
