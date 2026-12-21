//! Adm1c — hiring (openings, applicants, interviews, offers), appraisal (cycles, goals, reviews, feedback) and
//! Edu1a training sessions. An accepted offer becomes the staff record, the salary and the joining checklist in
//! one step. Features modelled on Frappe HRMS (recruitment, performance, training); MOHAN's own code.
use crate::app::{AppState, Body_, Cx, St, created, ok, take};
use crate::db::{RowExt, Tx};
use crate::error::{ApiError, ApiResult};
use crate::modules::chart::{opt_text, req_text};
use crate::modules::ed_common::*;
use crate::modules::hr_common::*;
use crate::modules::hr_people::{EMPLOYMENT, new_employee};
use crate::p;
use crate::platform::audit::{Audit, append_audit};
use crate::platform::authz::{require_permission, res, res_id};
use crate::platform::context::Ctx;
use axum::extract::{Path, Query};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Extension, Router, extract::State};
use serde::Deserialize;
use serde_json::{Value, json};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/v1/hr/hiring", get(hiring))
        .route("/v1/hr/openings", post(add_opening))
        .route("/v1/hr/openings/{id}/status", post(opening_status))
        .route("/v1/hr/applicants", post(add_applicant))
        .route("/v1/hr/applicants/{id}/stage", post(set_stage))
        .route("/v1/hr/applicants/{id}/interviews", post(plan_interview))
        .route("/v1/hr/interviews/{id}/feedback", post(interview_feedback))
        .route("/v1/hr/applicants/{id}/offer", post(make_offer))
        .route("/v1/hr/offers/{id}/status", post(offer_status))
        .route("/v1/hr/applicants/{id}/join", post(join))
        .route("/v1/hr/appraisal", get(appraisal))
        .route("/v1/hr/cycles", post(add_cycle))
        .route("/v1/hr/cycles/{id}/close", post(close_cycle))
        .route("/v1/hr/goals", post(add_goal))
        .route("/v1/hr/goals/{id}", post(update_goal))
        .route("/v1/hr/goals/{id}/remove", post(remove_goal))
        .route("/v1/hr/appraisals", post(review))
        .route("/v1/hr/feedback", post(give_feedback))
        .route("/v1/hr/training", get(training).post(add_training))
        .route("/v1/hr/training/{id}/attendees", post(invite))
        .route("/v1/hr/training/{id}/results", post(results))
        .route("/v1/hr/training/{id}/feedback", post(training_feedback))
}

async fn need_hr(st: &AppState, ctx: &Ctx, ty: &str) -> ApiResult<()> {
    require_permission(&st.db, ctx, HR, res(ty)).await.map(|_| ())
}

// ---------------- hiring ----------------

/// Openings, applicants, interviews and offers for the HR office; everyone else sees the open posts (to refer
/// someone) and the people they referred.
async fn hiring(State(st): St, Extension(ctx): Cx) -> ApiResult<Response> {
    let hr = ctx.has(HR);
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let openings = q
        .rows(
            r#"SELECT o.id, o.title, o.unit_code AS "unitCode", o.employment_type AS "employmentType", o.positions, o.description, o.status,
                      o.closes_on AS "closesOn", o.created_at AS "createdAt",
                      (SELECT count(*) FROM hr_applicant a WHERE a.opening_id = o.id)::int AS applicants,
                      (SELECT count(*) FROM hr_applicant a WHERE a.opening_id = o.id AND a.stage = 'joined')::int AS joined
                 FROM hr_opening o WHERE o.facility_id = $1 AND ($2::boolean OR o.status = 'open')
                ORDER BY (o.status = 'closed'), o.created_at DESC LIMIT 100"#,
            &p![&ctx.facility_id, hr],
        )
        .await?;
    let applicants = q
        .rows(
            r#"SELECT a.id, a.opening_id AS "openingId", o.title AS opening, a.name, a.stage, a.source, a.created_at AS "createdAt", r.display_name AS "referredBy",
                      CASE WHEN $2::boolean THEN a.phone END AS phone, CASE WHEN $2::boolean THEN a.email END AS email, CASE WHEN $2::boolean THEN a.note END AS note,
                      CASE WHEN $2::boolean THEN COALESCE((SELECT json_agg(json_build_object('id', i.id, 'round', i.round, 'at', i.at, 'interviewer', iu.display_name,
                                'status', i.status, 'rating', i.rating, 'result', i.result, 'feedback', i.feedback) ORDER BY i.at)
                           FROM hr_interview i JOIN app_user iu ON iu.id = i.interviewer_id WHERE i.applicant_id = a.id), '[]'::json) END AS interviews,
                      CASE WHEN $2::boolean THEN (SELECT json_build_object('id', f.id, 'designation', f.designation, 'monthlyBasic', f.monthly_basic,
                                'structureId', f.structure_id, 'joinOn', f.join_on, 'terms', f.terms, 'status', f.status) FROM hr_offer f WHERE f.applicant_id = a.id) END AS offer
                 FROM hr_applicant a JOIN hr_opening o ON o.id = a.opening_id LEFT JOIN app_user r ON r.id = a.referred_by
                WHERE o.facility_id = $1 AND ($2::boolean OR a.referred_by = $3) ORDER BY a.created_at DESC LIMIT 300"#,
            &p![&ctx.facility_id, hr, &ctx.user.id],
        )
        .await?;
    let structures = if hr { q.rows("SELECT id, name FROM hr_pay_structure WHERE active ORDER BY name", &[]).await? } else { vec![] };
    let staff = if hr {
        q.rows(
            r#"SELECT u.id, u.display_name AS name FROM app_user u WHERE u.org_id = $2 AND u.status = 'active'
                  AND EXISTS (SELECT 1 FROM user_role ur WHERE ur.user_id = u.id AND ur.facility_id = $1) ORDER BY u.display_name"#,
            &p![&ctx.facility_id, &ctx.org_id],
        )
        .await?
    } else {
        vec![]
    };
    q.commit().await?;
    Ok(ok(json!({ "openings": openings, "applicants": applicants, "structures": structures, "staff": staff, "canHr": hr, "canGiveRoles": ctx.has("Adm3a:user.manage") })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OpeningIn {
    title: String,
    #[serde(default)]
    unit_code: Option<String>,
    employment_type: String,
    positions: i64,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    closes_on: Option<String>,
}

async fn add_opening(State(st): St, Extension(ctx): Cx, body: Result<Body_<OpeningIn>, ApiError>) -> ApiResult<Response> {
    need_hr(&st, &ctx, "hr_opening").await?;
    let b = take(body, "Invalid opening")?;
    let mut errs = vec![];
    let title = req_text(&mut errs, "title", &b.title, 3, 100);
    check_enum(&mut errs, "employmentType", &b.employment_type, EMPLOYMENT);
    check_num(&mut errs, "positions", Some(b.positions as f64), 1.0, 500.0);
    let description = opt_text(&mut errs, "description", &b.description, 2000);
    let closes = date_opt(&mut errs, "closesOn", &b.closes_on).map(|d| d.to_string());
    let unit = b.unit_code.clone().filter(|u| !u.is_empty());
    if unit.as_deref().is_some_and(|u| !mohan_core::catalog::is_subdivision_code(u)) {
        errs.push("unitCode: unknown section".into());
    }
    finish_checks("Invalid opening", errs)?;
    let r = st
        .db
        .one(
            "INSERT INTO hr_opening (facility_id, title, unit_code, employment_type, positions, description, closes_on, created_by) VALUES ($1,$2,$3,$4,$5,$6,$7::date,$8) RETURNING id",
            &p![&ctx.facility_id, title, unit, &b.employment_type, b.positions, description, closes, &ctx.user.id],
        )
        .await?;
    Ok(created(json!({ "id": r.s("id") })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StatusIn {
    status: String,
}

async fn opening_status(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<StatusIn>, ApiError>) -> ApiResult<Response> {
    need_hr(&st, &ctx, "hr_opening").await?;
    let b = take(body, "Invalid status")?;
    let mut errs = vec![];
    check_enum(&mut errs, "status", &b.status, &["open", "on_hold", "closed"]);
    finish_checks("Invalid status", errs)?;
    let n = match is_uuid(&id) {
        true => st.db.exec("UPDATE hr_opening SET status = $3 WHERE id = $1 AND facility_id = $2", &p![&id, &ctx.facility_id, &b.status]).await?,
        false => 0,
    };
    if n == 0 {
        return Err(ApiError::not_found("Opening"));
    }
    Ok(ok(json!({ "ok": true })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ApplicantIn {
    opening_id: String,
    name: String,
    #[serde(default)]
    phone: Option<String>,
    #[serde(default)]
    email: Option<String>,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    note: Option<String>,
}

/// Add an applicant. Anyone on the staff can refer someone to an open post; the HR office can add from any source.
async fn add_applicant(State(st): St, Extension(ctx): Cx, body: Result<Body_<ApplicantIn>, ApiError>) -> ApiResult<Response> {
    let b = take(body, "Invalid applicant")?;
    let hr = ctx.has(HR);
    let mut errs = vec![];
    let name = req_text(&mut errs, "name", &b.name, 3, 80);
    let phone = opt_text(&mut errs, "phone", &b.phone, 20);
    let email = opt_text(&mut errs, "email", &b.email, 120);
    let note = opt_text(&mut errs, "note", &b.note, 500);
    let source = if hr { b.source.clone().filter(|s| !s.is_empty()).unwrap_or_else(|| "walk_in".into()) } else { "referral".into() };
    check_enum(&mut errs, "source", &source, &["walk_in", "referral", "portal", "agency", "campus", "other"]);
    if email.as_deref().is_some_and(|e| !e.contains('@')) {
        errs.push("email: not an e-mail address".into());
    }
    finish_checks("Invalid applicant", errs)?;
    let open = is_uuid(&b.opening_id)
        && st.db.opt("SELECT 1 AS x FROM hr_opening WHERE id = $1 AND facility_id = $2 AND (status = 'open' OR $3::boolean)", &p![&b.opening_id, &ctx.facility_id, hr]).await?.is_some();
    if !open {
        return Err(ApiError::not_found("Open post"));
    }
    let referred = (source == "referral" && !hr).then(|| ctx.user.id.clone());
    let r = st
        .db
        .one(
            "INSERT INTO hr_applicant (opening_id, name, phone, email, source, referred_by, note, created_by) VALUES ($1,$2,$3,$4,$5,$6,$7,$8) RETURNING id",
            &p![&b.opening_id, name, phone, email, &source, referred, note, &ctx.user.id],
        )
        .await?;
    Ok(created(json!({ "id": r.s("id") })))
}

/// The applicant at this campus, locked (404 otherwise).
async fn applicant(q: &Tx<'_>, ctx: &Ctx, id: &str) -> ApiResult<Value> {
    match is_uuid(id) {
        true => {
            q.opt(
                "SELECT a.*, o.title, o.unit_code, o.employment_type, o.positions FROM hr_applicant a JOIN hr_opening o ON o.id = a.opening_id
                  WHERE a.id = $1 AND o.facility_id = $2 FOR UPDATE OF a",
                &p![id, &ctx.facility_id],
            )
            .await?
        }
        false => None,
    }
    .ok_or_else(|| ApiError::not_found("Applicant"))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StageIn {
    stage: String,
    #[serde(default)]
    note: Option<String>,
}

async fn set_stage(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<StageIn>, ApiError>) -> ApiResult<Response> {
    need_hr(&st, &ctx, "hr_applicant").await?;
    let b = take(body, "Invalid stage")?;
    let mut errs = vec![];
    check_enum(&mut errs, "stage", &b.stage, &["applied", "shortlisted", "rejected", "withdrawn"]);
    let note = opt_text(&mut errs, "note", &b.note, 500);
    finish_checks("Invalid stage", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let a = applicant(&q, &ctx, &id).await?;
    if a.s("stage") == "joined" {
        return Err(ApiError::conflict("joined", "This applicant has joined"));
    }
    q.exec("UPDATE hr_applicant SET stage = $2, note = COALESCE($3, note) WHERE id = $1", &p![&id, &b.stage, note]).await?;
    if ["rejected", "withdrawn"].contains(&b.stage.as_str()) {
        q.exec("UPDATE hr_interview SET status = 'cancelled' WHERE applicant_id = $1 AND status = 'planned'", &p![&id]).await?;
        q.exec("UPDATE hr_offer SET status = 'withdrawn', decided_at = now() WHERE applicant_id = $1 AND status = 'sent'", &p![&id]).await?;
    }
    q.commit().await?;
    Ok(ok(json!({ "ok": true })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct InterviewIn {
    round: String,
    at: String,
    interviewer_id: String,
}

async fn plan_interview(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<InterviewIn>, ApiError>) -> ApiResult<Response> {
    need_hr(&st, &ctx, "hr_interview").await?;
    let b = take(body, "Invalid interview")?;
    let mut errs = vec![];
    let round = req_text(&mut errs, "round", &b.round, 2, 60);
    let at = parse_time(&b.at);
    if at.is_none() {
        errs.push("at: give the date and time".into());
    }
    finish_checks("Invalid interview", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let a = applicant(&q, &ctx, &id).await?;
    if ["joined", "rejected", "withdrawn"].contains(&a.s("stage").as_str()) {
        return Err(ApiError::conflict("closed", "This application is closed"));
    }
    staff_name(&q, &ctx, &b.interviewer_id).await?;
    let r = q
        .one(
            "INSERT INTO hr_interview (applicant_id, round, at, interviewer_id, created_by) VALUES ($1,$2,$3::timestamptz,$4,$5) RETURNING id",
            &p![&id, round, at.map(|t| t.to_rfc3339()), &b.interviewer_id, &ctx.user.id],
        )
        .await?;
    q.exec("UPDATE hr_applicant SET stage = 'interview' WHERE id = $1 AND stage IN ('applied','shortlisted')", &p![&id]).await?;
    q.commit().await?;
    Ok(created(json!({ "id": r.s("id") })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InterviewResult {
    rating: i64,
    result: String,
    feedback: String,
}

/// The interviewer (or the HR office) records how the interview went.
async fn interview_feedback(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<InterviewResult>, ApiError>) -> ApiResult<Response> {
    let b = take(body, "Invalid feedback")?;
    let mut errs = vec![];
    check_num(&mut errs, "rating", Some(b.rating as f64), 1.0, 5.0);
    check_enum(&mut errs, "result", &b.result, &["pass", "hold", "fail"]);
    let feedback = req_text(&mut errs, "feedback", &b.feedback, 3, 1000);
    finish_checks("Invalid feedback", errs)?;
    let n = match is_uuid(&id) {
        true => {
            st.db
                .exec(
                    "UPDATE hr_interview i SET status = 'done', rating = $2, result = $3, feedback = $4 FROM hr_applicant a, hr_opening o
                      WHERE i.id = $1 AND a.id = i.applicant_id AND o.id = a.opening_id AND o.facility_id = $5 AND i.status <> 'cancelled'
                        AND (i.interviewer_id = $6 OR $7::boolean)",
                    &p![&id, b.rating, &b.result, feedback, &ctx.facility_id, &ctx.user.id, ctx.has(HR)],
                )
                .await?
        }
        false => 0,
    };
    if n == 0 {
        return Err(ApiError::not_found("Interview of yours"));
    }
    Ok(ok(json!({ "ok": true })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OfferIn {
    designation: String,
    monthly_basic: i64,
    #[serde(default)]
    structure_id: Option<String>,
    join_on: String,
    #[serde(default)]
    terms: Option<String>,
}

async fn make_offer(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<OfferIn>, ApiError>) -> ApiResult<Response> {
    need_hr(&st, &ctx, "hr_offer").await?;
    let b = take(body, "Invalid offer")?;
    let mut errs = vec![];
    let designation = req_text(&mut errs, "designation", &b.designation, 2, 80);
    money(&mut errs, "monthlyBasic", b.monthly_basic, 5_000_000_00);
    let join_on = date_req(&mut errs, "joinOn", &b.join_on);
    let terms = opt_text(&mut errs, "terms", &b.terms, 2000);
    let structure = b.structure_id.clone().filter(|s| !s.is_empty());
    finish_checks("Invalid offer", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let a = applicant(&q, &ctx, &id).await?;
    if ["joined", "rejected", "withdrawn"].contains(&a.s("stage").as_str()) {
        return Err(ApiError::conflict("closed", "This application is closed"));
    }
    if let Some(s) = &structure {
        if !is_uuid(s) || q.opt("SELECT 1 AS x FROM hr_pay_structure WHERE id = $1 AND active", &p![s]).await?.is_none() {
            return Err(ApiError::bad_request("structureId: choose a salary structure"));
        }
    }
    if q.opt("SELECT 1 AS x FROM hr_offer WHERE applicant_id = $1 AND status = 'accepted'", &p![&id]).await?.is_some() {
        return Err(ApiError::conflict("accepted", "The offer has been accepted and cannot be changed"));
    }
    let r = q
        .one(
            "INSERT INTO hr_offer (applicant_id, designation, monthly_basic, structure_id, join_on, terms, created_by) VALUES ($1,$2,$3,$4,$5::date,$6,$7)
             ON CONFLICT (applicant_id) DO UPDATE SET designation = $2, monthly_basic = $3, structure_id = $4, join_on = $5::date, terms = $6,
               status = 'sent', decided_at = NULL, created_by = $7, created_at = now() RETURNING id",
            &p![&id, designation, b.monthly_basic, structure, join_on.to_string(), terms, &ctx.user.id],
        )
        .await?;
    q.exec("UPDATE hr_applicant SET stage = 'offered' WHERE id = $1", &p![&id]).await?;
    append_audit(&q, &Audit::new("hr.offer", "success").by(&ctx).resource("hr_applicant", &id)).await?;
    q.commit().await?;
    Ok(created(json!({ "id": r.s("id") })))
}

async fn offer_status(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<StatusIn>, ApiError>) -> ApiResult<Response> {
    need_hr(&st, &ctx, "hr_offer").await?;
    let b = take(body, "Invalid status")?;
    let mut errs = vec![];
    check_enum(&mut errs, "status", &b.status, &["accepted", "declined", "withdrawn"]);
    finish_checks("Invalid status", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let f = match is_uuid(&id) {
        true => {
            q.opt(
                "SELECT f.applicant_id, f.status, a.stage FROM hr_offer f JOIN hr_applicant a ON a.id = f.applicant_id JOIN hr_opening o ON o.id = a.opening_id
                  WHERE f.id = $1 AND o.facility_id = $2 FOR UPDATE OF f",
                &p![&id, &ctx.facility_id],
            )
            .await?
        }
        false => None,
    }
    .ok_or_else(|| ApiError::not_found("Offer"))?;
    if f.s("stage") == "joined" {
        return Err(ApiError::conflict("joined", "This applicant has joined"));
    }
    q.exec("UPDATE hr_offer SET status = $2, decided_at = now() WHERE id = $1", &p![&id, &b.status]).await?;
    let stage = match b.status.as_str() {
        "accepted" => "accepted",
        "declined" => "withdrawn",
        _ => "rejected",
    };
    q.exec("UPDATE hr_applicant SET stage = $2 WHERE id = $1", &p![f.s("applicant_id"), stage]).await?;
    q.commit().await?;
    Ok(ok(json!({ "ok": true })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct JoinIn {
    username: String,
    cadre: String,
    /// Roles to give straight away — only for someone who may manage access; otherwise IT gets a task to do it.
    #[serde(default)]
    roles: Vec<String>,
}

/// The applicant has joined. From the accepted offer this makes the person's account, staff record, leave
/// allowance, salary and joining checklist — nothing is typed again.
async fn join(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<JoinIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, HR, res_id("hr_applicant", &id)).await?;
    let b = take(body, "Invalid joining entry")?;
    if !b.roles.is_empty() {
        require_permission(&st.db, &ctx, "Adm3a:user.manage", res("app_user")).await?;
    }
    let mut errs = vec![];
    let username = b.username.trim().to_lowercase();
    if !regex::Regex::new(r"^[a-z][a-z0-9._-]{2,39}$").unwrap().is_match(&username) {
        errs.push("username: 3–40 lower-case letters, digits, . _ -".into());
    }
    check_enum(&mut errs, "cadre", &b.cadre, &["doctor", "nurse", "technician", "pharmacist", "admin", "support", "other"]);
    if b.roles.iter().any(|r| r == "dev_master") {
        errs.push("roles: the development master role cannot be given".into());
    }
    finish_checks("Invalid joining entry", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let a = applicant(&q, &ctx, &id).await?;
    let offer = q
        .opt("SELECT designation, monthly_basic, structure_id, join_on FROM hr_offer WHERE applicant_id = $1 AND status = 'accepted'", &p![&id])
        .await?
        .ok_or_else(|| ApiError::conflict("no_accepted_offer", "The applicant has to accept an offer first"))?;
    if a.s("stage") == "joined" {
        return Err(ApiError::conflict("joined", "This applicant has already joined"));
    }
    for r in &b.roles {
        if q.opt("SELECT 1 AS x FROM role WHERE code = $1", &p![r]).await?.is_none() {
            return Err(ApiError::bad_request(format!("Unknown role {r}")));
        }
    }
    let name = a.s("name");
    let uid = q
        .one("INSERT INTO app_user (org_id, username, display_name) VALUES ($1,$2,$3) RETURNING id", &p![&ctx.org_id, &username, &name])
        .await
        .map_err(|e| if e.is_unique_violation() { ApiError::conflict("duplicate_username", "This username is taken") } else { e })?
        .s("id");
    for r in &b.roles {
        q.exec("INSERT INTO user_role (user_id, role_code, facility_id) VALUES ($1,$2,$3)", &p![&uid, r, &ctx.facility_id]).await?;
    }
    q.exec("INSERT INTO staff_profile (user_id, cadre, phone) VALUES ($1,$2,$3)", &p![&uid, &b.cadre, a.os("phone")]).await?;
    let joined = chrono::NaiveDate::parse_from_str(&offer.s("join_on"), "%Y-%m-%d").unwrap_or_else(|_| today());
    let designation = offer.s("designation");
    let number = new_employee(&q, &ctx, &uid, joined, &a.s("employment_type"), Some(&designation), a.os("unit_code").as_deref()).await?;
    let salary_set = match offer.os("structure_id") {
        Some(s) => {
            crate::modules::hr_pay::set_salary(&q, &ctx, &uid, &s, offer.i("monthly_basic"), joined).await?;
            true
        }
        None => false,
    };
    let steps = start_checklist(&q, &ctx, &uid, &name, "joining").await?;
    q.exec("UPDATE hr_applicant SET stage = 'joined', user_id = $2 WHERE id = $1", &p![&id, &uid]).await?;
    // The post closes by itself once every position is filled.
    q.exec(
        "UPDATE hr_opening o SET status = 'closed' WHERE o.id = $1 AND (SELECT count(*) FROM hr_applicant x WHERE x.opening_id = o.id AND x.stage = 'joined') >= o.positions",
        &p![a.s("opening_id")],
    )
    .await?;
    append_audit(&q, &Audit::new("hr.join", "success").by(&ctx).resource("app_user", &uid).details(json!({ "applicant": id, "roles": b.roles, "salarySet": salary_set }))).await?;
    q.commit().await?;
    Ok(created(json!({ "userId": uid, "employeeNo": number, "steps": steps, "salarySet": salary_set, "rolesGiven": !b.roles.is_empty() })))
}

// ---------------- appraisal ----------------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CycleQ {
    cycle_id: Option<String>,
}

const GOAL: &str = r#"g.id, g.user_id AS "userId", g.title, g.area, g.weight::float AS weight, g.progress, g.self_score::float AS "selfScore",
    g.manager_score::float AS "managerScore" FROM hr_goal g"#;

/// The appraisal page for a cycle: my goals and review, my team's (everyone's for the HR office), feedback about me.
async fn appraisal(State(st): St, Extension(ctx): Cx, Query(qs): Query<CycleQ>) -> ApiResult<Response> {
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let cycles = q
        .rows(r#"SELECT id, name, from_day AS "fromDay", to_day AS "toDay", status FROM hr_cycle WHERE facility_id = $1 ORDER BY from_day DESC LIMIT 20"#, &p![&ctx.facility_id])
        .await?;
    let wanted = qs.cycle_id.filter(|c| is_uuid(c));
    let cycle = cycles.iter().find(|c| Some(c.s("id")) == wanted).or_else(|| cycles.iter().find(|c| c.s("status") == "open")).or(cycles.first()).cloned();
    let (mut mine, mut team, mut about_me) = (json!(null), vec![], vec![]);
    if let Some(cy) = &cycle {
        let cid = cy.s("id");
        let review = r#"SELECT a.user_id AS "userId", a.self_comment AS "selfComment", a.manager_comment AS "managerComment", a.final_score::float AS "finalScore", a.status FROM hr_appraisal a"#;
        mine = json!({
            "goals": q.rows(&format!("SELECT {GOAL} WHERE g.cycle_id = $1 AND g.user_id = $2 ORDER BY g.created_at"), &p![&cid, &ctx.user.id]).await?,
            "review": q.opt(&format!("{review} WHERE a.cycle_id = $1 AND a.user_id = $2"), &p![&cid, &ctx.user.id]).await?,
        });
        let people = q
            .rows(
                r#"SELECT e.user_id AS id, u.display_name AS name, e.designation FROM hr_employee e JOIN app_user u ON u.id = e.user_id
                    WHERE e.facility_id = $1 AND e.status <> 'left' AND e.user_id <> $2
                      AND ($3::boolean OR EXISTS (SELECT 1 FROM staff_profile sp WHERE sp.user_id = e.user_id AND sp.supervisor_id = $2)) ORDER BY u.display_name"#,
                &p![&ctx.facility_id, &ctx.user.id, ctx.has(HR)],
            )
            .await?;
        let goals = q.rows(&format!("SELECT {GOAL} WHERE g.cycle_id = $1 ORDER BY g.created_at"), &p![&cid]).await?;
        let reviews = q.rows(&format!("{review} WHERE a.cycle_id = $1"), &p![&cid]).await?;
        let ratings = q
            .rows(r#"SELECT about_id, count(*)::int AS n, round(avg(rating), 1)::float AS avg FROM hr_feedback WHERE cycle_id = $1 GROUP BY about_id"#, &p![&cid])
            .await?;
        for p in people {
            let id = p.s("id");
            let fb = ratings.iter().find(|r| r.s("about_id") == id);
            team.push(json!({
                "userId": id, "name": p.s("name"), "designation": p.os("designation"),
                "goals": goals.iter().filter(|g| g.s("userId") == id).collect::<Vec<_>>(),
                "review": reviews.iter().find(|r| r.s("userId") == id),
                "feedbackCount": fb.map(|f| f.i("n")).unwrap_or(0), "feedbackAvg": fb.and_then(|f| f.f("avg")),
            }));
        }
        // Feedback is shown to the person without names.
        about_me = q
            .rows(r#"SELECT rating, comment, created_at AS "createdAt" FROM hr_feedback WHERE about_id = $1 AND (cycle_id = $2 OR cycle_id IS NULL) ORDER BY created_at DESC LIMIT 50"#, &p![&ctx.user.id, &cid])
            .await?;
    }
    let colleagues = q
        .rows(
            r#"SELECT e.user_id AS id, u.display_name AS name FROM hr_employee e JOIN app_user u ON u.id = e.user_id
                WHERE e.facility_id = $1 AND e.status <> 'left' AND e.user_id <> $2 ORDER BY u.display_name"#,
            &p![&ctx.facility_id, &ctx.user.id],
        )
        .await?;
    q.commit().await?;
    Ok(ok(json!({ "cycles": cycles, "cycle": cycle, "mine": mine, "team": team, "feedback": about_me, "colleagues": colleagues, "canHr": ctx.has(HR) })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CycleIn {
    name: String,
    from_day: String,
    to_day: String,
}

async fn add_cycle(State(st): St, Extension(ctx): Cx, body: Result<Body_<CycleIn>, ApiError>) -> ApiResult<Response> {
    need_hr(&st, &ctx, "hr_cycle").await?;
    let b = take(body, "Invalid cycle")?;
    let mut errs = vec![];
    let name = req_text(&mut errs, "name", &b.name, 3, 60);
    let from = date_req(&mut errs, "fromDay", &b.from_day);
    let to = date_req(&mut errs, "toDay", &b.to_day);
    if to <= from {
        errs.push("toDay: after the first day".into());
    }
    finish_checks("Invalid cycle", errs)?;
    let r = st
        .db
        .one(
            "INSERT INTO hr_cycle (facility_id, name, from_day, to_day, created_by) VALUES ($1,$2,$3::date,$4::date,$5) RETURNING id",
            &p![&ctx.facility_id, name, from.to_string(), to.to_string(), &ctx.user.id],
        )
        .await
        .map_err(|e| if e.is_unique_violation() { ApiError::conflict("duplicate_name", "A cycle with this name exists") } else { e })?;
    Ok(created(json!({ "id": r.s("id") })))
}

async fn close_cycle(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    need_hr(&st, &ctx, "hr_cycle").await?;
    let n = match is_uuid(&id) {
        true => st.db.exec("UPDATE hr_cycle SET status = 'closed' WHERE id = $1 AND facility_id = $2", &p![&id, &ctx.facility_id]).await?,
        false => 0,
    };
    if n == 0 {
        return Err(ApiError::not_found("Cycle"));
    }
    Ok(ok(json!({ "ok": true })))
}

async fn open_cycle(q: &Tx<'_>, ctx: &Ctx, id: &str) -> ApiResult<()> {
    let c = match is_uuid(id) {
        true => q.opt("SELECT status FROM hr_cycle WHERE id = $1 AND facility_id = $2", &p![id, &ctx.facility_id]).await?,
        false => None,
    }
    .ok_or_else(|| ApiError::not_found("Cycle"))?;
    if c.s("status") != "open" {
        return Err(ApiError::conflict("cycle_closed", "This appraisal cycle is closed"));
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct GoalIn {
    cycle_id: String,
    #[serde(default)]
    user_id: Option<String>,
    title: String,
    #[serde(default)]
    area: Option<String>,
    #[serde(default)]
    weight: f64,
}

/// A goal for the cycle: your own, or one a supervisor or the HR office sets for someone.
async fn add_goal(State(st): St, Extension(ctx): Cx, body: Result<Body_<GoalIn>, ApiError>) -> ApiResult<Response> {
    let b = take(body, "Invalid goal")?;
    let mut errs = vec![];
    let title = req_text(&mut errs, "title", &b.title, 3, 200);
    let area = opt_text(&mut errs, "area", &b.area, 60);
    check_num(&mut errs, "weight", Some(b.weight), 0.0, 100.0);
    finish_checks("Invalid goal", errs)?;
    let uid = b.user_id.clone().filter(|u| !u.is_empty()).unwrap_or_else(|| ctx.user.id.clone());
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    open_cycle(&q, &ctx, &b.cycle_id).await?;
    if uid != ctx.user.id {
        staff_name(&q, &ctx, &uid).await?;
        may_decide(&q, &ctx, &uid).await?;
    }
    let r = q
        .one(
            "INSERT INTO hr_goal (cycle_id, user_id, title, area, weight, created_by) VALUES ($1,$2,$3,$4,$5::numeric,$6) RETURNING id",
            &p![&b.cycle_id, &uid, title, area, b.weight, &ctx.user.id],
        )
        .await?;
    q.commit().await?;
    Ok(created(json!({ "id": r.s("id") })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct GoalUpdate {
    #[serde(default)]
    progress: Option<i64>,
    #[serde(default)]
    self_score: Option<f64>,
    #[serde(default)]
    manager_score: Option<f64>,
}

async fn goal_row(q: &Tx<'_>, ctx: &Ctx, id: &str) -> ApiResult<Value> {
    let g = match is_uuid(id) {
        true => q.opt("SELECT g.user_id, g.cycle_id FROM hr_goal g JOIN hr_cycle c ON c.id = g.cycle_id WHERE g.id = $1 AND c.facility_id = $2 FOR UPDATE OF g", &p![id, &ctx.facility_id]).await?,
        false => None,
    }
    .ok_or_else(|| ApiError::not_found("Goal"))?;
    open_cycle(q, ctx, &g.s("cycle_id")).await?;
    Ok(g)
}

/// Progress and your own score are yours to set; the manager's score is your supervisor's or the HR office's.
async fn update_goal(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<GoalUpdate>, ApiError>) -> ApiResult<Response> {
    let b = take(body, "Invalid goal")?;
    let mut errs = vec![];
    check_num(&mut errs, "progress", b.progress.map(|x| x as f64), 0.0, 100.0);
    check_num(&mut errs, "selfScore", b.self_score, 0.0, 5.0);
    check_num(&mut errs, "managerScore", b.manager_score, 0.0, 5.0);
    finish_checks("Invalid goal", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let g = goal_row(&q, &ctx, &id).await?;
    let own = g.s("user_id") == ctx.user.id;
    if b.manager_score.is_some() || !own {
        may_decide(&q, &ctx, &g.s("user_id")).await?;
    }
    if b.self_score.is_some() && !own {
        return Err(ApiError::forbidden("Only the person can give their own score"));
    }
    q.exec(
        "UPDATE hr_goal SET progress = COALESCE($2, progress), self_score = COALESCE($3::numeric, self_score), manager_score = COALESCE($4::numeric, manager_score) WHERE id = $1",
        &p![&id, b.progress, b.self_score, b.manager_score],
    )
    .await?;
    q.commit().await?;
    Ok(ok(json!({ "ok": true })))
}

async fn remove_goal(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let g = goal_row(&q, &ctx, &id).await?;
    if g.s("user_id") != ctx.user.id {
        may_decide(&q, &ctx, &g.s("user_id")).await?;
    }
    q.exec("DELETE FROM hr_goal WHERE id = $1", &p![&id]).await?;
    q.commit().await?;
    Ok(ok(json!({ "ok": true })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReviewIn {
    cycle_id: String,
    #[serde(default)]
    user_id: Option<String>,
    comment: String,
}

/// Finish a review. Your own: the self-review. Someone else's (supervisor or HR office): the manager's review,
/// with the final score worked out from the manager's scores and the goals' weights.
async fn review(State(st): St, Extension(ctx): Cx, body: Result<Body_<ReviewIn>, ApiError>) -> ApiResult<Response> {
    let b = take(body, "Invalid review")?;
    let mut errs = vec![];
    let comment = req_text(&mut errs, "comment", &b.comment, 3, 2000);
    finish_checks("Invalid review", errs)?;
    let uid = b.user_id.clone().filter(|u| !u.is_empty()).unwrap_or_else(|| ctx.user.id.clone());
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    open_cycle(&q, &ctx, &b.cycle_id).await?;
    let mut score = None;
    if uid == ctx.user.id && b.user_id.as_deref().is_none_or(|u| u.is_empty()) {
        q.exec(
            "INSERT INTO hr_appraisal (cycle_id, user_id, self_comment, status) VALUES ($1,$2,$3,'self_done')
             ON CONFLICT (cycle_id, user_id) DO UPDATE SET self_comment = $3, status = CASE WHEN hr_appraisal.status = 'reviewed' THEN 'reviewed' ELSE 'self_done' END",
            &p![&b.cycle_id, &uid, comment],
        )
        .await?;
    } else {
        staff_name(&q, &ctx, &uid).await?;
        may_decide(&q, &ctx, &uid).await?;
        let goals: Vec<(f64, Option<f64>)> = q
            .rows("SELECT weight::float AS w, manager_score::float AS s FROM hr_goal WHERE cycle_id = $1 AND user_id = $2", &p![&b.cycle_id, &uid])
            .await?
            .iter()
            .map(|g| (g.f("w").unwrap_or(0.0), g.f("s")))
            .collect();
        score = mohan_core::hr::weighted_score(&goals);
        if score.is_none() {
            return Err(ApiError::conflict("no_scores", "Score at least one goal before finishing the review"));
        }
        q.exec(
            "INSERT INTO hr_appraisal (cycle_id, user_id, manager_comment, final_score, status, reviewed_by, reviewed_at) VALUES ($1,$2,$3,$4::numeric,'reviewed',$5,now())
             ON CONFLICT (cycle_id, user_id) DO UPDATE SET manager_comment = $3, final_score = $4::numeric, status = 'reviewed', reviewed_by = $5, reviewed_at = now()",
            &p![&b.cycle_id, &uid, comment, score, &ctx.user.id],
        )
        .await?;
        append_audit(&q, &Audit::new("hr.appraisal_review", "success").by(&ctx).resource("hr_employee", &uid)).await?;
    }
    q.commit().await?;
    Ok(ok(json!({ "finalScore": score })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct FeedbackIn {
    about_id: String,
    #[serde(default)]
    cycle_id: Option<String>,
    rating: i64,
    comment: String,
}

/// Feedback about a colleague. The colleague sees the rating and the words, not who wrote them.
async fn give_feedback(State(st): St, Extension(ctx): Cx, body: Result<Body_<FeedbackIn>, ApiError>) -> ApiResult<Response> {
    let b = take(body, "Invalid feedback")?;
    let mut errs = vec![];
    check_num(&mut errs, "rating", Some(b.rating as f64), 1.0, 5.0);
    let comment = req_text(&mut errs, "comment", &b.comment, 3, 1000);
    if b.about_id == ctx.user.id {
        errs.push("aboutId: feedback is about someone else".into());
    }
    finish_checks("Invalid feedback", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    staff_name(&q, &ctx, &b.about_id).await?;
    let cycle = b.cycle_id.clone().filter(|c| !c.is_empty());
    if let Some(cy) = &cycle {
        open_cycle(&q, &ctx, cy).await?;
    }
    q.exec("INSERT INTO hr_feedback (about_id, by_id, cycle_id, rating, comment) VALUES ($1,$2,$3,$4,$5)", &p![&b.about_id, &ctx.user.id, cycle, b.rating, comment]).await?;
    q.commit().await?;
    Ok(created(json!({ "ok": true })))
}

// ---------------- training ----------------

/// Training sessions: what I am invited to, and for the HR office every session with who attended.
async fn training(State(st): St, Extension(ctx): Cx) -> ApiResult<Response> {
    let hr = ctx.has(HR);
    let rows = st
        .db
        .rows(
            r#"SELECT t.id, t.title, t.kind, t.trainer, t.starts_at AS "startsAt", t.hours::float AS hours, t.place, t.status,
                      (SELECT count(*) FROM hr_training_attendee a WHERE a.training_id = t.id)::int AS invited,
                      (SELECT count(*) FROM hr_training_attendee a WHERE a.training_id = t.id AND a.status = 'attended')::int AS attended,
                      (SELECT round(avg(a.rating), 1)::float FROM hr_training_attendee a WHERE a.training_id = t.id) AS rating,
                      (SELECT json_build_object('status', a.status, 'result', a.result, 'score', a.score, 'rating', a.rating)
                         FROM hr_training_attendee a WHERE a.training_id = t.id AND a.user_id = $2) AS mine,
                      CASE WHEN $3::boolean THEN COALESCE((SELECT json_agg(json_build_object('userId', a.user_id, 'name', u.display_name, 'status', a.status,
                                'result', a.result, 'score', a.score, 'rating', a.rating, 'comment', a.comment) ORDER BY u.display_name)
                           FROM hr_training_attendee a JOIN app_user u ON u.id = a.user_id WHERE a.training_id = t.id), '[]'::json) END AS attendees
                 FROM hr_training t
                WHERE t.facility_id = $1 AND ($3::boolean OR EXISTS (SELECT 1 FROM hr_training_attendee a WHERE a.training_id = t.id AND a.user_id = $2))
                ORDER BY (t.status <> 'planned'), t.starts_at DESC LIMIT 100"#,
            &p![&ctx.facility_id, &ctx.user.id, hr],
        )
        .await?;
    let staff = if hr {
        st.db
            .rows(
                r#"SELECT u.id, u.display_name AS name FROM app_user u WHERE u.org_id = $2 AND u.status = 'active'
                      AND EXISTS (SELECT 1 FROM user_role ur WHERE ur.user_id = u.id AND ur.facility_id = $1) ORDER BY u.display_name"#,
                &p![&ctx.facility_id, &ctx.org_id],
            )
            .await?
    } else {
        vec![]
    };
    Ok(ok(json!({ "sessions": rows, "staff": staff, "canHr": hr })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TrainingIn {
    title: String,
    kind: String,
    #[serde(default)]
    trainer: Option<String>,
    starts_at: String,
    hours: f64,
    #[serde(default)]
    place: Option<String>,
    #[serde(default)]
    attendee_ids: Vec<String>,
}

async fn add_training(State(st): St, Extension(ctx): Cx, body: Result<Body_<TrainingIn>, ApiError>) -> ApiResult<Response> {
    need_hr(&st, &ctx, "hr_training").await?;
    let b = take(body, "Invalid training")?;
    let mut errs = vec![];
    let title = req_text(&mut errs, "title", &b.title, 3, 120);
    check_enum(&mut errs, "kind", &b.kind, &["induction", "mandatory", "cme", "skill", "drill", "other"]);
    let trainer = opt_text(&mut errs, "trainer", &b.trainer, 80);
    let place = opt_text(&mut errs, "place", &b.place, 80);
    let at = parse_time(&b.starts_at);
    if at.is_none() {
        errs.push("startsAt: give the date and time".into());
    }
    check_num(&mut errs, "hours", Some(b.hours), 0.5, 200.0);
    finish_checks("Invalid training", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let id = q
        .one(
            "INSERT INTO hr_training (facility_id, title, kind, trainer, starts_at, hours, place, created_by) VALUES ($1,$2,$3,$4,$5::timestamptz,$6::numeric,$7,$8) RETURNING id",
            &p![&ctx.facility_id, title, &b.kind, trainer, at.map(|t| t.to_rfc3339()), b.hours, place, &ctx.user.id],
        )
        .await?
        .s("id");
    let n = add_attendees(&q, &ctx, &id, &b.attendee_ids).await?;
    q.commit().await?;
    Ok(created(json!({ "id": id, "invited": n })))
}

async fn add_attendees(q: &Tx<'_>, ctx: &Ctx, training_id: &str, ids: &[String]) -> ApiResult<u64> {
    let mut n = 0;
    for u in ids {
        staff_name(q, ctx, u).await?;
        n += q.exec("INSERT INTO hr_training_attendee (training_id, user_id) VALUES ($1,$2) ON CONFLICT DO NOTHING", &p![training_id, u]).await?;
    }
    Ok(n)
}

async fn session(q: &Tx<'_>, ctx: &Ctx, id: &str) -> ApiResult<Value> {
    match is_uuid(id) {
        true => q.opt("SELECT status FROM hr_training WHERE id = $1 AND facility_id = $2 FOR UPDATE", &p![id, &ctx.facility_id]).await?,
        false => None,
    }
    .ok_or_else(|| ApiError::not_found("Training session"))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct InviteIn {
    user_ids: Vec<String>,
}

async fn invite(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<InviteIn>, ApiError>) -> ApiResult<Response> {
    need_hr(&st, &ctx, "hr_training").await?;
    let b = take(body, "Invalid list")?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    if session(&q, &ctx, &id).await?.s("status") != "planned" {
        return Err(ApiError::conflict("closed", "This session is over"));
    }
    let n = add_attendees(&q, &ctx, &id, &b.user_ids).await?;
    q.commit().await?;
    Ok(ok(json!({ "invited": n })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AttendeeResult {
    user_id: String,
    status: String,
    #[serde(default)]
    result: Option<String>,
    #[serde(default)]
    score: Option<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ResultsIn {
    status: String,
    #[serde(default)]
    results: Vec<AttendeeResult>,
}

/// Close a session: who attended, and pass or fail where there was an assessment.
async fn results(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<ResultsIn>, ApiError>) -> ApiResult<Response> {
    need_hr(&st, &ctx, "hr_training").await?;
    let b = take(body, "Invalid results")?;
    let mut errs = vec![];
    check_enum(&mut errs, "status", &b.status, &["done", "cancelled"]);
    for (i, r) in b.results.iter().enumerate() {
        check_enum(&mut errs, &format!("results.{i}.status"), &r.status, &["attended", "absent"]);
        if let Some(x) = &r.result {
            check_enum(&mut errs, &format!("results.{i}.result"), x, &["pass", "fail"]);
        }
        check_num(&mut errs, &format!("results.{i}.score"), r.score, 0.0, 1000.0);
    }
    finish_checks("Invalid results", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    session(&q, &ctx, &id).await?;
    q.exec("UPDATE hr_training SET status = $2 WHERE id = $1", &p![&id, &b.status]).await?;
    for r in &b.results {
        q.exec(
            "UPDATE hr_training_attendee SET status = $3, result = $4, score = $5::numeric WHERE training_id = $1 AND user_id = $2",
            &p![&id, &r.user_id, &r.status, r.result.clone().filter(|_| r.status == "attended"), r.score.filter(|_| r.status == "attended")],
        )
        .await?;
    }
    append_audit(&q, &Audit::new("hr.training_results", "success").by(&ctx).resource("hr_training", &id).details(json!({ "status": b.status }))).await?;
    q.commit().await?;
    Ok(ok(json!({ "ok": true })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SessionFeedback {
    rating: i64,
    #[serde(default)]
    comment: Option<String>,
}

async fn training_feedback(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<SessionFeedback>, ApiError>) -> ApiResult<Response> {
    let b = take(body, "Invalid feedback")?;
    let mut errs = vec![];
    check_num(&mut errs, "rating", Some(b.rating as f64), 1.0, 5.0);
    let comment = opt_text(&mut errs, "comment", &b.comment, 500);
    finish_checks("Invalid feedback", errs)?;
    let n = match is_uuid(&id) {
        true => {
            st.db
                .exec(
                    "UPDATE hr_training_attendee a SET rating = $3, comment = $4 FROM hr_training t
                      WHERE a.training_id = $1 AND a.user_id = $2 AND t.id = a.training_id AND t.facility_id = $5 AND a.status = 'attended'",
                    &p![&id, &ctx.user.id, b.rating, comment, &ctx.facility_id],
                )
                .await?
        }
        false => 0,
    };
    if n == 0 {
        return Err(ApiError::conflict("not_attended", "Feedback is for sessions you attended"));
    }
    Ok(ok(json!({ "ok": true })))
}
