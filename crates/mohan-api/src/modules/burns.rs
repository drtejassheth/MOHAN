//! Med1c — burn assessment, fluid estimate → clinician authorization → nursing administration, sepsis screen.
//! Distinguishes: reference estimate (burn_fluid_plan 'estimate'), authorized order ('authorized'),
//! administration record (fluid_administration) and measured response (urine output — Phase 3 observations).
use crate::app::{AppState, Body_, Cx, St, created, ok, take};
use crate::db::{P, RowExt};
use crate::error::{ApiError, ApiResult};
use crate::modules::ed_common::*;
use crate::p;
use crate::platform::audit::{Audit, append_audit, iso_ms_from};
use crate::platform::authz::{require_permission, res, res_id};
use crate::platform::outbox::{Emit, emit};
use axum::extract::Path;
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Extension, Router, extract::State};
use mohan_core::clinical::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const ESTIMATE_MAX_AGE_MIN: f64 = 60.0;
const DEPTH_IDS: &[&str] = &["superficial", "superficial_partial", "deep_partial", "full_thickness"];

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/v1/burns/reference", get(reference))
        .route("/v1/ed/episodes/{id}/burns", post(assess))
        .route("/v1/ed/episodes/{id}/burns/fluid-estimate", post(fluid_estimate))
        .route("/v1/burns/fluid-plans/{plan_id}/authorize", post(authorize))
        .route("/v1/ed/episodes/{id}/fluids", post(record_fluid))
        .route("/v1/fluids/{id}/void", post(void_fluid))
        .route("/v1/ed/episodes/{id}/burns/sepsis", post(sepsis))
}

async fn reference(State(st): St, Extension(ctx): Cx) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med1a:board.view", res("burn_reference")).await?;
    let pairs = |xs: &[(&str, &str)]| xs.iter().map(|(id, label)| json!({ "id": id, "label": label })).collect::<Vec<_>>();
    let protocols: Vec<Value> =
        FLUID_PROTOCOLS.iter().map(|p| json!({ "code": p.code, "version": p.version, "population": p.population, "label": p.label })).collect();
    Ok(ok(json!({
        "flags": pairs(BURN_FLAGS), "sepsisCriteria": pairs(BURN_SEPSIS_CRITERIA), "fluidProtocols": protocols,
        "depths": pairs(DEPTHS), "ageBands": LB_AGE_BANDS, "ruleOfNines": rule_of_nines(),
        "lundBrowder": LB_AGE_BANDS.iter().map(|b| (b.to_string(), json!(lund_browder_regions(b)))).collect::<serde_json::Map<_, _>>(),
    })))
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RegionIn {
    region_id: String,
    fraction: f64,
    depth: String,
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
struct PalmsIn {
    count: f64,
    depth: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Assessment {
    #[serde(default)]
    injury_at: Option<String>,
    mechanism: String,
    #[serde(default)]
    age_years: Option<f64>,
    #[serde(default)]
    weight_kg: Option<f64>,
    method: String,
    #[serde(default)]
    age_band: Option<String>,
    regions: Vec<RegionIn>,
    #[serde(default)]
    palms: Option<PalmsIn>,
    #[serde(default)]
    flags: Vec<String>,
    regular_dressing: bool,
}

async fn assess(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<Assessment>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med1c:burn.assess", res_id("ed_episode", &id)).await?;
    let b = take(body, "Invalid burn assessment")?;
    let mut errs = vec![];
    check_enum(&mut errs, "mechanism", &b.mechanism, &["flame", "scald", "contact", "chemical", "electrical", "lightning", "radiation", "other"]);
    check_num(&mut errs, "ageYears", b.age_years, 0.0, 129.0);
    check_num(&mut errs, "weightKg", b.weight_kg, 0.5, 350.0);
    check_enum(&mut errs, "method", &b.method, &["rule_of_nines", "lund_browder"]);
    if let Some(band) = &b.age_band {
        check_enum(&mut errs, "ageBand", band, LB_AGE_BANDS);
    }
    if b.regions.len() > 60 {
        errs.push("regions: at most 60".into());
    }
    for r in &b.regions {
        check_enum(&mut errs, "regions.depth", &r.depth, DEPTH_IDS);
        check_len(&mut errs, "regions.regionId", &r.region_id, 0, 30);
    }
    if let Some(p_) = &b.palms {
        check_num(&mut errs, "palms.count", Some(p_.count), 0.0, 100.0);
        check_enum(&mut errs, "palms.depth", &p_.depth, DEPTH_IDS);
    }
    if b.flags.len() > 20 {
        errs.push("flags: at most 20".into());
    }
    finish_checks("Invalid burn assessment", errs)?;
    if let Some(bad) = b.flags.iter().find(|f| !BURN_FLAGS.iter().any(|(id, _)| id == f)) {
        return Err(ApiError::bad_request(format!("Unknown burn flag {bad}")));
    }
    if let Some(inj) = &b.injury_at {
        match parse_time(inj) {
            None => return Err(ApiError::bad_request("Time of burn is not a valid time")),
            Some(t) if t > chrono::Utc::now() + chrono::Duration::minutes(5) => return Err(ApiError::bad_request("Time of burn cannot be in the future")),
            _ => {}
        }
    }
    let tbsa = compute_tbsa(&TbsaInput {
        method: b.method.clone(),
        age_band: b.age_band.clone(),
        regions: b.regions.iter().map(|r| RegionEntry { region_id: r.region_id.clone(), fraction: r.fraction, depth: r.depth.clone() }).collect(),
        palms: b.palms.as_ref().map(|p_| Palms { count: p_.count, depth: p_.depth.clone() }),
    });
    if !tbsa.errors.is_empty() {
        return Err(ApiError::unprocessable("tbsa_invalid", tbsa.errors.join("; ")).with(json!({ "errors": tbsa.errors })));
    }
    let mut flags: Vec<String> = vec![];
    let mut extra = b.flags.clone();
    if b.mechanism == "chemical" {
        extra.push("chemical".into());
    }
    if b.mechanism == "electrical" || b.mechanism == "lightning" {
        extra.push("electrical".into());
    }
    for f in extra {
        if !flags.contains(&f) {
            flags.push(f);
        }
    }
    let care = burn_care_level(&CareLevelInput { age_years: b.age_years, tbsa: tbsa.clone(), flags: flags.clone(), regular_dressing_available: b.regular_dressing });

    let mut conn = st.db.conn().await?;
    let q = conn.begin().await?;
    let ep = load_episode(&q, &ctx, &id, false).await?;
    assert_open(&ep)?;
    let ep_id = ep.s("id");
    let injury_at = b.injury_at.as_deref().and_then(parse_time).map(crate::platform::audit::iso_ms);
    let row = q
        .one(
            "INSERT INTO burn_assessment (episode_id, injury_at, mechanism, age_years, weight_kg, method, age_band, regions, palms, tbsa, tbsa_detail,
               flags, regular_dressing, care_level, care_reasons, protocols, recorded_by)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17) RETURNING id",
            &[
                P::from(&ep_id), P::opt(injury_at), (&b.mechanism).into(), P::opt(b.age_years), P::opt(b.weight_kg), (&b.method).into(),
                P::opt(b.age_band.clone()), P::json(&b.regions), b.palms.as_ref().map(P::json).unwrap_or(P::Null), tbsa.tbsa.into(),
                P::json(&tbsa), P::arr(&flags), b.regular_dressing.into(), (&care.level).into(), P::arr(&care.reasons),
                P::json(&json!({ "tbsa": "calc.burn-tbsa@1.0.0", "care": "rule.burn-care-level@1.0.0" })), (&ctx.user.id).into(),
            ],
        )
        .await?;
    let aid = row.s("id");
    // A new assessment makes earlier, not-yet-authorized estimates stale.
    q.exec("UPDATE burn_fluid_plan SET status = 'superseded' WHERE episode_id = $1 AND status = 'estimate'", &p![&ep_id]).await?;
    emit(&q, &ctx, Emit {
        kind: "BurnAssessmentRecorded", aggregate_type: "burn_assessment", aggregate_id: &aid, aggregate_version: 1, origin_code: "Med1c",
        target_code: None, payload: json!({ "episodeId": ep_id, "assessmentId": aid, "careLevel": care.level }),
    })
    .await?;
    append_audit(&q, &Audit::new("burn.assess", "success").by(&ctx).resource("ed_episode", &ep_id)
        .details(json!({ "tbsa": tbsa.tbsa, "careLevel": care.level }))).await?;
    let cs = json!({
        "tbsa": content_status(&q, "calc.burn-tbsa", "1.0.0").await?,
        "care": content_status(&q, "rule.burn-care-level", "1.0.0").await?,
    });
    q.commit().await?;
    Ok(created(json!({ "id": aid, "tbsa": tbsa, "care": care, "contentStatus": cs })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct FluidEstimate {
    assessment_id: String,
    protocol: String,
    population: String,
    #[serde(default)]
    weight_kg: Option<f64>,
    #[serde(default)]
    adult_maintenance: Option<String>,
}

async fn fluid_estimate(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<FluidEstimate>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med1c:burn.assess", res_id("ed_episode", &id)).await?;
    let b = take(body, "Invalid fluid estimate request")?;
    let mut errs = vec![];
    if !is_uuid(&b.assessment_id) {
        errs.push("assessmentId: must be a UUID".into());
    }
    let codes: Vec<&str> = FLUID_PROTOCOLS.iter().map(|p| p.code).collect();
    check_enum(&mut errs, "protocol", &b.protocol, &codes);
    check_enum(&mut errs, "population", &b.population, &["adult", "paediatric"]);
    check_num(&mut errs, "weightKg", b.weight_kg, 0.5, 350.0);
    if let Some(m) = &b.adult_maintenance {
        check_enum(&mut errs, "adultMaintenance", m, &["dns_2500_per_day", "dns_50_per_kg_day"]);
    }
    finish_checks("Invalid fluid estimate request", errs)?;
    let def = FLUID_PROTOCOLS.iter().find(|p| p.code == b.protocol).unwrap();

    let mut conn = st.db.conn().await?;
    let q = conn.begin().await?;
    let ep = load_episode(&q, &ctx, &id, false).await?;
    assert_open(&ep)?;
    let ep_id = ep.s("id");
    let a = q
        .opt(
            "SELECT id, injury_at, weight_kg::float AS weight_kg, tbsa_detail, mechanism, flags FROM burn_assessment WHERE id = $1 AND episode_id = $2",
            &p![&b.assessment_id, &ep_id],
        )
        .await?
        .ok_or_else(|| ApiError::not_found("Burn assessment"))?;
    let latest = q.one("SELECT id FROM burn_assessment WHERE episode_id = $1 ORDER BY recorded_at DESC LIMIT 1", &p![&ep_id]).await?;
    if latest.s("id") != a.s("id") {
        return Err(ApiError::conflict("assessment_superseded", "A newer burn assessment exists — calculate from the latest assessment"));
    }
    let weight_kg = b.weight_kg.or(a.f("weight_kg")).unwrap_or(f64::NAN);
    let injury_at = a.os("injury_at").map(|s| iso_ms_from(&s));
    let prior = match &injury_at {
        Some(t) => q
            .one(
                "SELECT COALESCE(sum(volume_ml),0)::float AS s FROM fluid_administration WHERE episode_id = $1 AND voided_at IS NULL
                   AND kind IN ('resuscitation','bolus') AND started_at >= $2",
                &p![&ep_id, t],
            )
            .await?
            .f("s")
            .unwrap_or(0.0),
        None => 0.0,
    };
    let tbsa: TbsaResult = serde_json::from_value(a["tbsa_detail"].clone()).map_err(|e| ApiError::internal(format!("tbsa_detail: {e}")))?;
    let electrical = a["flags"].as_array().is_some_and(|f| f.iter().any(|x| x == "electrical"));
    let inputs = FluidInput {
        protocol: b.protocol.clone(),
        population: b.population.clone(),
        weight_kg,
        tbsa,
        injury_at,
        calculated_at: now_iso(),
        prior_resuscitation_ml: prior,
        electrical,
        adult_maintenance: b.adult_maintenance.clone(),
    };
    let result = burn_fluids(&inputs);
    if !result.errors.is_empty() {
        return Err(ApiError::unprocessable("calculation_invalid", result.errors.join("; ")).with(json!({ "errors": result.errors })));
    }
    // NaN never reaches JSON: a missing weight is rejected by the calculation above.
    let plan = q
        .one(
            "INSERT INTO burn_fluid_plan (episode_id, assessment_id, protocol_code, protocol_version, inputs, result, created_by)
             VALUES ($1,$2,$3,$4,$5,$6,$7) RETURNING id",
            &[P::from(&ep_id), a.s("id").into(), def.code.into(), def.version.into(), P::json(&inputs), P::json(&result), (&ctx.user.id).into()],
        )
        .await?;
    let pid = plan.s("id");
    append_audit(&q, &Audit::new("burn.fluid_estimate", "success").by(&ctx).resource("burn_fluid_plan", &pid).details(json!({ "protocol": def.code })))
        .await?;
    let cs = content_status(&q, def.code, def.version).await?;
    q.commit().await?;
    Ok(created(json!({ "id": pid, "status": "estimate", "inputs": inputs, "result": result, "contentStatus": cs })))
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct AuthorizeBody {
    #[serde(default)]
    note: Option<String>,
}

async fn authorize(State(st): St, Extension(ctx): Cx, Path(plan_id): Path<String>, body: Result<Body_<AuthorizeBody>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med1c:fluid.authorize", res_id("burn_fluid_plan", &plan_id)).await?;
    let b = take(body, "Invalid authorization")?;
    let note = trim_opt(&b.note).filter(|n| !n.is_empty());
    if note.as_ref().is_some_and(|n| n.chars().count() > 500) {
        return Err(ApiError::bad_request("Invalid authorization"));
    }
    if !is_uuid(&plan_id) {
        return Err(ApiError::not_found("Fluid plan"));
    }
    let mut conn = st.db.conn().await?;
    let q = conn.begin().await?;
    let plan = q
        .opt(
            "SELECT f.*, EXTRACT(EPOCH FROM now() - f.created_at)::float / 60 AS age_min, e.facility_id, e.status AS episode_status
               FROM burn_fluid_plan f JOIN ed_episode e ON e.id = f.episode_id
              WHERE f.id = $1 AND e.facility_id = $2 FOR UPDATE OF f",
            &p![&plan_id, &ctx.facility_id],
        )
        .await?
        .ok_or_else(|| ApiError::not_found("Fluid plan"))?;
    if plan.s("episode_status") == "departed" {
        return Err(ApiError::conflict("episode_closed", "Episode has ended"));
    }
    if plan.s("status") != "estimate" {
        return Err(ApiError::conflict("not_an_estimate", format!("Plan is {}; only a current estimate can be authorized", plan.s("status"))));
    }
    let (pc, pv) = (plan.s("protocol_code"), plan.s("protocol_version"));
    let status = content_status(&q, &pc, &pv).await?;
    if status != "approved" {
        return Err(ApiError::conflict(
            "protocol_not_approved",
            format!("{pc}@{pv} is {status}. A clinical-governance approver must approve it (Edu3d) before it can become an order."),
        ));
    }
    let age_min = plan.f("age_min").unwrap_or(0.0);
    if age_min > ESTIMATE_MAX_AGE_MIN {
        return Err(ApiError::conflict(
            "estimate_stale",
            format!("Estimate is {} min old — recalculate with current time and fluids given", age_min.round()),
        ));
    }
    if !plan["result"]["indicated"].as_bool().unwrap_or(false) && note.is_none() {
        return Err(ApiError::bad_request("Formula threshold not met — a clinical note is required to authorize"));
    }
    let pid = plan.s("id");
    let ep_id = plan.s("episode_id");
    q.exec("UPDATE burn_fluid_plan SET status = 'superseded' WHERE episode_id = $1 AND status = 'authorized'", &p![&ep_id]).await?;
    q.exec(
        "UPDATE burn_fluid_plan SET status = 'authorized', authorized_by = $2, authorized_at = now(), authorization_note = $3 WHERE id = $1",
        &p![&pid, &ctx.user.id, note.clone()],
    )
    .await?;
    emit(&q, &ctx, Emit {
        kind: "ClinicalOrderAuthorized", aggregate_type: "burn_fluid_plan", aggregate_id: &pid, aggregate_version: 2, origin_code: "Med1c",
        target_code: None, payload: json!({ "orderType": "burn_fluid_plan", "planId": pid, "episodeId": ep_id }),
    })
    .await?;
    append_audit(&q, &Audit::new("burn.fluid_authorize", "success").by(&ctx).resource("burn_fluid_plan", &pid).reason(note)
        .details(json!({ "protocol": format!("{pc}@{pv}") }))).await?;
    q.commit().await?;
    Ok(ok(json!({ "id": pid, "status": "authorized" })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Administration {
    kind: String,
    fluid: String,
    volume_ml: f64,
    started_at: String,
    #[serde(default)]
    ended_at: Option<String>,
}

async fn record_fluid(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<Administration>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med1c:fluid.record", res_id("ed_episode", &id)).await?;
    let mut b = take(body, "Invalid fluid record")?;
    b.fluid = b.fluid.trim().to_string();
    let mut errs = vec![];
    check_enum(&mut errs, "kind", &b.kind, &["resuscitation", "maintenance", "bolus", "other"]);
    check_len(&mut errs, "fluid", &b.fluid, 2, 60);
    if b.volume_ml.fract() != 0.0 || !(1.0..=10000.0).contains(&b.volume_ml) {
        errs.push("volumeMl: integer 1–10000".into());
    }
    finish_checks("Invalid fluid record", errs)?;
    let started = parse_time(&b.started_at).filter(|t| *t <= chrono::Utc::now() + chrono::Duration::minutes(5));
    let Some(started) = started else { return Err(ApiError::bad_request("Start time is invalid or in the future")) };
    let ended = match &b.ended_at {
        Some(e) => Some(parse_time(e).ok_or_else(|| ApiError::bad_request("End time is invalid"))?),
        None => None,
    };
    if ended.is_some_and(|e| e < started) {
        return Err(ApiError::bad_request("End time is before start time"));
    }
    let mut conn = st.db.conn().await?;
    let q = conn.begin().await?;
    let ep = load_episode(&q, &ctx, &id, false).await?;
    assert_open(&ep)?;
    let ep_id = ep.s("id");
    let r = q
        .one(
            "INSERT INTO fluid_administration (episode_id, kind, fluid, volume_ml, started_at, ended_at, recorded_by) VALUES ($1,$2,$3,$4,$5,$6,$7) RETURNING id",
            &p![&ep_id, &b.kind, &b.fluid, b.volume_ml as i64, crate::platform::audit::iso_ms(started), ended.map(crate::platform::audit::iso_ms), &ctx.user.id],
        )
        .await?;
    append_audit(&q, &Audit::new("fluid.record", "success").by(&ctx).resource("ed_episode", &ep_id)
        .details(json!({ "volumeMl": b.volume_ml as i64, "kind": b.kind }))).await?;
    q.commit().await?;
    Ok(created(json!({ "id": r.s("id") })))
}

async fn void_fluid(
    State(st): St,
    Extension(ctx): Cx,
    Path(id): Path<String>,
    body: Result<Body_<crate::modules::ed::ReasonBody>, ApiError>,
) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med1c:fluid.record", res_id("fluid_administration", &id)).await?;
    let reason = crate::modules::ed::reason_of(body, "Reason required", 5, 300)?;
    if !is_uuid(&id) {
        return Err(ApiError::not_found("Fluid record"));
    }
    let mut conn = st.db.conn().await?;
    let q = conn.begin().await?;
    let r = q
        .opt(
            "SELECT f.id, f.voided_at FROM fluid_administration f JOIN ed_episode e ON e.id = f.episode_id
              WHERE f.id = $1 AND e.facility_id = $2 FOR UPDATE OF f",
            &p![&id, &ctx.facility_id],
        )
        .await?
        .ok_or_else(|| ApiError::not_found("Fluid record"))?;
    if r.os("voided_at").is_some() {
        return Err(ApiError::conflict("already_voided", "Already voided"));
    }
    let fid = r.s("id");
    q.exec("UPDATE fluid_administration SET voided_at = now(), voided_by = $2, void_reason = $3 WHERE id = $1", &p![&fid, &ctx.user.id, &reason]).await?;
    append_audit(&q, &Audit::new("fluid.void", "success").by(&ctx).resource("fluid_administration", &fid).reason(Some(reason))).await?;
    q.commit().await?;
    Ok(ok(json!({ "id": fid, "voided": true })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SepsisBody {
    criteria: Vec<String>,
}

async fn sepsis(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<SepsisBody>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med1c:burn.assess", res_id("ed_episode", &id)).await?;
    let b = take(body, "Invalid sepsis screen")?;
    if b.criteria.len() > 10 || b.criteria.iter().any(|c| c.chars().count() > 20) {
        return Err(ApiError::bad_request("Invalid sepsis screen"));
    }
    let mut conn = st.db.conn().await?;
    let q = conn.begin().await?;
    let ep = load_episode(&q, &ctx, &id, false).await?;
    assert_open(&ep)?;
    let ep_id = ep.s("id");
    let inj = q
        .opt(
            "SELECT EXTRACT(EPOCH FROM now() - injury_at)::float / 86400 AS days FROM burn_assessment WHERE episode_id = $1 ORDER BY recorded_at DESC LIMIT 1",
            &p![&ep_id],
        )
        .await?;
    let days = inj.and_then(|r| r.f("days"));
    let r = burn_sepsis_screen(&b.criteria, days);
    q.exec(
        "INSERT INTO burn_sepsis_screen (episode_id, criteria, counted, suspected, notes, recorded_by) VALUES ($1,$2,$3,$4,$5,$6)",
        &[P::from(&ep_id), P::arr(&b.criteria), r.count.into(), r.suspected.into(), P::arr(&r.notes), (&ctx.user.id).into()],
    )
    .await?;
    append_audit(&q, &Audit::new("burn.sepsis_screen", "success").by(&ctx).resource("ed_episode", &ep_id).details(json!({ "suspected": r.suspected })))
        .await?;
    q.commit().await?;
    Ok(created(r))
}
