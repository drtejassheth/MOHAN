//! Registers: the hospital's logbooks. One set of calls serves every register described in
//! `mohan_core::registers`: list, add, open, change, and what is due soon.
//!
//! Who may use a register: the people of its section (the section's own "view" and "work" rights), and whoever
//! holds the register's extra permission (doctors and nurses for the papers they write about a patient; any
//! member of staff for reporting an incident).
use crate::app::{AppState, Body_, Cx, St, created, ok, take};
use crate::db::RowExt;
use crate::error::{ApiError, ApiResult};
use crate::modules::chart::patient_row;
use crate::modules::ed_common::*;
use crate::p;
use crate::platform::audit::{Audit, append_audit, audit_standalone};
use crate::platform::context::Ctx;
use axum::extract::{Extension, Path, Query, State};
use axum::response::Response;
use axum::{Router, routing::get};
use mohan_core::permissions::{QueueAccess, queue_permission};
use mohan_core::registers::{Link, REGISTERS, Register, find};
use serde::Deserialize;
use serde_json::{Value, json};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/v1/registers", get(list_registers))
        .route("/v1/registers/due", get(due))
        .route("/v1/registers/{code}", get(entries).post(add))
        .route("/v1/register-entries/{id}", get(read).post(change))
        .route("/v1/patients/{id}/papers", get(patient_papers))
}

fn can_view(ctx: &Ctx, r: &Register) -> bool {
    ctx.has(&queue_permission(r.section, QueueAccess::View)) || ctx.has(&queue_permission(r.section, QueueAccess::Work)) || r.also.is_some_and(|p| ctx.has(p))
}

fn can_work(ctx: &Ctx, r: &Register) -> bool {
    ctx.has(&queue_permission(r.section, QueueAccess::Work)) || r.also.is_some_and(|p| ctx.has(p))
}

async fn register(st: &AppState, ctx: &Ctx, code: &str, work: bool) -> ApiResult<&'static Register> {
    let r = find(code).ok_or_else(|| ApiError::not_found("Register"))?;
    if if work { can_work(ctx, r) } else { can_view(ctx, r) } {
        return Ok(r);
    }
    audit_standalone(&st.db, &Audit::new("authz.check", "denied").by(ctx).resource("register", code).details(json!({ "work": work }))).await?;
    Err(ApiError::forbidden(format!("This register belongs to {}", r.section)))
}

const ENTRY_COLS: &str = "e.id, e.register, e.entry_no AS \"number\", e.title, e.status, e.closed, e.data, e.due_on::text AS \"dueOn\", e.version,
    e.created_at AS \"createdAt\", e.updated_at AS \"updatedAt\", cu.display_name AS \"createdBy\",
    e.patient_id AS \"patientId\", pt.uhid AS \"patientUhid\"";

fn entry_sql(filter: &str) -> String {
    format!(
        "SELECT {ENTRY_COLS}, CASE WHEN pt.id IS NULL THEN NULL ELSE {} END AS \"patientName\"
           FROM register_entry e JOIN app_user cu ON cu.id = e.created_by LEFT JOIN patient pt ON pt.id = e.patient_id
          WHERE e.facility_id = $1 AND {filter}",
        PATIENT_LABEL.replace("p.", "pt.")
    )
}

#[derive(Deserialize)]
struct SectionQ {
    section: Option<String>,
}

/// The registers this person may see (optionally of one section), each with how many entries are open and due.
async fn list_registers(State(st): St, Extension(ctx): Cx, Query(q): Query<SectionQ>) -> ApiResult<Response> {
    let counts = st
        .db
        .rows(
            "SELECT register, count(*) FILTER (WHERE NOT closed)::int AS open,
                    count(*) FILTER (WHERE NOT closed AND due_on IS NOT NULL AND due_on <= current_date + 14)::int AS due,
                    count(*) FILTER (WHERE NOT closed AND due_on IS NOT NULL AND due_on < current_date)::int AS overdue
               FROM register_entry WHERE facility_id = $1 GROUP BY register",
            &p![&ctx.facility_id],
        )
        .await?;
    let out: Vec<Value> = REGISTERS
        .iter()
        .filter(|r| q.section.as_deref().is_none_or(|s| s == r.section) && can_view(&ctx, r))
        .map(|r| {
            let mut d = r.describe();
            let c = counts.iter().find(|c| c.s("register") == r.code);
            d["open"] = json!(c.map(|c| c.i("open")).unwrap_or(0));
            d["dueSoon"] = json!(c.map(|c| c.i("due")).unwrap_or(0));
            d["overdue"] = json!(c.map(|c| c.i("overdue")).unwrap_or(0));
            d["canWork"] = json!(can_work(&ctx, r));
            d
        })
        .collect();
    Ok(ok(json!({ "registers": out })))
}

/// Everything due within two weeks or already overdue, across the registers this person may see.
async fn due(State(st): St, Extension(ctx): Cx) -> ApiResult<Response> {
    let codes: Vec<&str> = REGISTERS.iter().filter(|r| !r.due.is_empty() && can_view(&ctx, r)).map(|r| r.code).collect();
    if codes.is_empty() {
        return Ok(ok(json!({ "due": [] })));
    }
    let rows = st
        .db
        .rows(
            &format!("{} ORDER BY e.due_on, e.title LIMIT 100", entry_sql("NOT e.closed AND e.due_on IS NOT NULL AND e.due_on <= current_date + 14 AND e.register = ANY($2::text[])")),
            &p![&ctx.facility_id, crate::db::P::arr(&codes)],
        )
        .await?;
    let out: Vec<Value> = rows
        .into_iter()
        .map(|mut e| {
            let r = find(&e.s("register"));
            e["registerName"] = json!(r.map(|r| r.name));
            e["section"] = json!(r.map(|r| r.section));
            e
        })
        .collect();
    Ok(ok(json!({ "due": out })))
}

#[derive(Deserialize)]
struct ListQ {
    /// open (default), closed or all.
    show: Option<String>,
    q: Option<String>,
}

async fn entries(State(st): St, Extension(ctx): Cx, Path(code): Path<String>, Query(q): Query<ListQ>) -> ApiResult<Response> {
    let r = register(&st, &ctx, &code, false).await?;
    let show = match q.show.as_deref() {
        Some("closed") => "AND e.closed",
        Some("all") => "",
        _ => "AND NOT e.closed",
    };
    let term = q.q.as_deref().map(str::trim).filter(|t| !t.is_empty()).map(|t| format!("%{}%", t.to_lowercase().replace('%', "").replace('_', " ")));
    let rows = st
        .db
        .rows(
            &format!(
                "{} {show} AND ($3::text IS NULL OR lower(e.title) LIKE $3 OR lower(coalesce(e.entry_no,'')) LIKE $3 OR lower(e.data::text) LIKE $3 OR lower(coalesce(pt.uhid,'')) LIKE $3
                    OR lower(coalesce(pt.given_name,'') || ' ' || coalesce(pt.family_name,'')) LIKE $3)
                 ORDER BY e.closed, e.due_on NULLS LAST, e.updated_at DESC LIMIT 300",
                entry_sql("e.register = $2")
            ),
            &p![&ctx.facility_id, r.code, term],
        )
        .await?;
    Ok(ok(json!({ "register": r.describe(), "entries": rows, "canWork": can_work(&ctx, r) })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct EntryIn {
    data: Value,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    patient_id: Option<String>,
    #[serde(default)]
    note: Option<String>,
}

fn check_status(r: &Register, status: Option<&str>) -> ApiResult<String> {
    match status {
        None => Ok(r.statuses[0].to_string()),
        Some(s) if r.statuses.contains(&s) => Ok(s.to_string()),
        Some(_) => Err(ApiError::bad_request(format!("Status must be one of: {}", r.statuses.join(", ")))),
    }
}

fn check_note(note: &Option<String>) -> ApiResult<Option<String>> {
    let n = note.as_deref().map(str::trim).filter(|n| !n.is_empty()).map(String::from);
    if n.as_ref().is_some_and(|n| n.chars().count() > 1000) {
        return Err(ApiError::bad_request("The note is too long (1000 characters at most)"));
    }
    Ok(n)
}

async fn add(State(st): St, Extension(ctx): Cx, Path(code): Path<String>, body: Result<Body_<EntryIn>, ApiError>) -> ApiResult<Response> {
    let r = register(&st, &ctx, &code, true).await?;
    let b = take(body, "Invalid entry")?;
    let data = r.clean(&b.data).map_err(|errs| ApiError::bad_request("Check the entry").with(json!(errs)))?;
    let status = check_status(r, b.status.as_deref())?;
    let note = check_note(&b.note)?;
    let patient = match (r.patient, b.patient_id.as_deref().filter(|p| !p.is_empty())) {
        (Link::No, Some(_)) => return Err(ApiError::bad_request("This register is not about patients")),
        (Link::Required, None) => return Err(ApiError::bad_request("Choose the patient")),
        (_, Some(pid)) => Some(patient_row(&st.db, &ctx, pid).await?.s("id")),
        (_, None) => None,
    };
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let number = match r.prefix {
        Some(pre) => {
            let now = chrono::Utc::now().format("%Y-%m").to_string();
            Some(format!("{pre}-{}{}-{:05}", &now[2..4], &now[5..7], next_seq(&q, &ctx.facility_id, &format!("register:{}", r.code)).await?))
        }
        None => None,
    };
    let id = q
        .one(
            "INSERT INTO register_entry (facility_id, register, entry_no, title, status, closed, data, due_on, patient_id, created_by, updated_by)
             VALUES ($1,$2,$3,$4,$5,$6,$7::jsonb,$8::date,$9,$10,$10) RETURNING id",
            &p![&ctx.facility_id, r.code, number.as_deref(), r.title(&data), &status, r.is_closed(&status), crate::db::P::json(&data), r.due_on(&data), patient.as_deref(), &ctx.user.id],
        )
        .await?
        .s("id");
    q.exec("INSERT INTO register_event (entry_id, by_user, kind, note) VALUES ($1,$2,'created',$3)", &p![&id, &ctx.user.id, note.as_deref()]).await?;
    append_audit(&q, &Audit::new("register.add", "success").by(&ctx).resource("register_entry", &id).details(json!({ "register": r.code, "number": number, "patientId": patient }))).await?;
    q.commit().await?;
    Ok(created(one(&st, &ctx, &id).await?))
}

/// The entry with its history and, for registers that print, what the printed page needs.
async fn one(st: &AppState, ctx: &Ctx, id: &str) -> ApiResult<Value> {
    if !is_uuid(id) {
        return Err(ApiError::not_found("Entry"));
    }
    let mut e = st.db.opt(&entry_sql("e.id = $2"), &p![&ctx.facility_id, id]).await?.ok_or_else(|| ApiError::not_found("Entry"))?;
    let r = find(&e.s("register")).ok_or_else(|| ApiError::not_found("Register"))?;
    if !can_view(ctx, r) {
        return Err(ApiError::forbidden(format!("This register belongs to {}", r.section)));
    }
    e["history"] = json!(
        st.db
            .rows(
                "SELECT v.at, v.kind, v.note, u.display_name AS \"by\" FROM register_event v JOIN app_user u ON u.id = v.by_user WHERE v.entry_id = $1 ORDER BY v.at, v.id",
                &p![id]
            )
            .await?
    );
    e["canWork"] = json!(can_work(ctx, r));
    e["registerDef"] = r.describe();
    if let Some(print) = r.print {
        let mut hospital = crate::modules::hospital::letterhead(&st.db, ctx).await?;
        hospital["demo"] = json!(crate::modules::hospital::is_demo(&st.db, ctx).await?);
        let patient = match e.os("patientId") {
            Some(pid) => crate::modules::hospital::patient_print(&st.db, &pid).await?,
            None => Value::Null,
        };
        let wording = match print.by {
            Some(by) => {
                let kind = e["data"][by].as_str().unwrap_or("");
                print.texts.iter().find(|(k, _)| *k == kind).map(|(_, t)| *t)
            }
            None => print.texts.first().map(|(_, t)| *t),
        };
        let title = print.by.and_then(|by| e["data"][by].as_str()).unwrap_or(print.title);
        e["print"] = json!({ "hospital": hospital, "patient": patient, "title": title, "wording": wording, "sign": print.sign });
    }
    Ok(e)
}

async fn read(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    Ok(ok(one(&st, &ctx, &id).await?))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ChangeIn {
    #[serde(default)]
    data: Option<Value>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    note: Option<String>,
    /// The version the change was made from; a different one means someone else changed the entry meanwhile.
    #[serde(default)]
    version: Option<i64>,
}

async fn change(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<ChangeIn>, ApiError>) -> ApiResult<Response> {
    let b = take(body, "Invalid change")?;
    if !is_uuid(&id) {
        return Err(ApiError::not_found("Entry"));
    }
    let cur = st
        .db
        .opt("SELECT register, status, data, version FROM register_entry WHERE id = $1 AND facility_id = $2", &p![&id, &ctx.facility_id])
        .await?
        .ok_or_else(|| ApiError::not_found("Entry"))?;
    let r = register(&st, &ctx, &cur.s("register"), true).await?;
    if b.version.is_some_and(|v| v != cur.i("version")) {
        return Err(ApiError::conflict("changed_meanwhile", "Someone else changed this entry. Open it again and repeat your change."));
    }
    let note = check_note(&b.note)?;
    let data = match &b.data {
        Some(d) => Some(r.clean(d).map_err(|errs| ApiError::bad_request("Check the entry").with(json!(errs)))?),
        None => None,
    };
    let status = match b.status.as_deref() {
        Some(s) => check_status(r, Some(s))?,
        None => cur.s("status"),
    };
    if data.is_none() && status == cur.s("status") && note.is_none() {
        return Err(ApiError::bad_request("Nothing to change"));
    }
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let kind = if status != cur.s("status") { "status" } else if data.as_ref().is_some_and(|d| Value::Object(d.clone()) != cur["data"]) { "changed" } else { "note" };
    let n = match &data {
        Some(d) => {
            q.exec(
                "UPDATE register_entry SET data = $3::jsonb, title = $4, due_on = $5::date, status = $6, closed = $7, updated_by = $8, updated_at = now(), version = version + 1
                  WHERE id = $1 AND version = $2",
                &p![&id, cur.i("version"), crate::db::P::json(d), r.title(d), r.due_on(d), &status, r.is_closed(&status), &ctx.user.id],
            )
            .await?
        }
        None => {
            q.exec(
                "UPDATE register_entry SET status = $3, closed = $4, updated_by = $5, updated_at = now(), version = version + 1 WHERE id = $1 AND version = $2",
                &p![&id, cur.i("version"), &status, r.is_closed(&status), &ctx.user.id],
            )
            .await?
        }
    };
    if n == 0 {
        return Err(ApiError::conflict("changed_meanwhile", "Someone else changed this entry. Open it again and repeat your change."));
    }
    let said = match (kind, note.as_deref()) {
        ("status", Some(n)) => format!("{} → {status}. {n}", cur.s("status")),
        ("status", None) => format!("{} → {status}", cur.s("status")),
        (_, Some(n)) => n.to_string(),
        _ => String::new(),
    };
    q.exec("INSERT INTO register_event (entry_id, by_user, kind, note) VALUES ($1,$2,$3,$4)", &p![&id, &ctx.user.id, kind, if said.is_empty() { None } else { Some(said.as_str()) }]).await?;
    append_audit(&q, &Audit::new("register.change", "success").by(&ctx).resource("register_entry", &id).details(json!({ "register": r.code, "kind": kind, "status": status }))).await?;
    q.commit().await?;
    Ok(ok(one(&st, &ctx, &id).await?))
}

/// The papers kept about one patient (certificates, consents, claims, diet orders…): the entries this person may
/// see, and the registers in which they may add one.
async fn patient_papers(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    let pid = patient_row(&st.db, &ctx, &id).await?.s("id");
    let seen: Vec<&'static Register> = REGISTERS.iter().filter(|r| r.patient != Link::No && can_view(&ctx, r)).collect();
    let codes: Vec<&str> = seen.iter().map(|r| r.code).collect();
    let rows = if codes.is_empty() {
        vec![]
    } else {
        st.db
            .rows(
                &format!("{} ORDER BY e.created_at DESC LIMIT 200", entry_sql("e.patient_id = $2 AND e.register = ANY($3::text[])")),
                &p![&ctx.facility_id, &pid, crate::db::P::arr(&codes)],
            )
            .await?
    };
    let entries: Vec<Value> = rows
        .into_iter()
        .map(|mut e| {
            let r = find(&e.s("register"));
            e["registerName"] = json!(r.map(|r| r.name));
            e["prints"] = json!(r.is_some_and(|r| r.print.is_some()));
            e
        })
        .collect();
    let can_add: Vec<Value> = seen.iter().filter(|r| can_work(&ctx, r)).map(|r| r.describe()).collect();
    Ok(ok(json!({ "entries": entries, "registers": can_add })))
}
