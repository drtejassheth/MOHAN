//! Adm3c — cross-ring task engine (FLOW-01). Tasks are routed by fixed subdivision codes.
//! Creating a task requires working rights in the ORIGIN subdivision; progressing it requires working
//! rights in the TARGET subdivision. Status changes follow the task state machine with optimistic versioning.
use crate::app::{AppState, Body_, Cx, St, ok, valid, with_replay};
use crate::db::{Db, P, RowExt, Tx};
use crate::error::{ApiError, ApiResult};
use crate::p;
use crate::platform::audit::{Audit, append_audit};
use crate::platform::authz::{require_permission, res, res_id};
use crate::platform::context::Ctx;
use crate::platform::idempotency::{Claimed, begin_idempotent, finish, require_idempotency_key};
use crate::platform::outbox::{Consumer, Emit, HandlerFuture, emit};
use axum::extract::{Path, Query};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Extension, Router, extract::State};
use mohan_core::events::{EventEnvelope, types};
use mohan_core::schemas::{TASK_REASON_REQUIRED, TaskCreate, TaskTransition, task_transitions};
use mohan_core::{QueueAccess, is_subdivision_code, queue_permission};
use serde::Deserialize;
use serde_json::{Value, json};

pub const COLS: &str = r#"id, origin_code AS "originCode", target_code AS "targetCode", title, priority, status, version,
  created_by AS "createdBy", created_at AS "createdAt", updated_at AS "updatedAt", correlation_id AS "correlationId""#;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/v1/tasks", get(list).post(create))
        .route("/v1/tasks/{id}/history", get(history))
        .route("/v1/tasks/{id}/transition", post(transition))
        .route("/v1/notifications", get(notifications))
}

/// Subdivisions whose queue this user may view (None = all).
fn viewable_codes(ctx: &Ctx) -> Option<Vec<String>> {
    if ctx.has("Adm3c:task.read_all") {
        return None;
    }
    let mut v: Vec<String> =
        ctx.permissions.iter().filter(|p| p.ends_with(":queue.view")).map(|p| p.split(':').next().unwrap_or("").to_string()).collect();
    v.sort();
    Some(v)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ListQuery {
    target_code: Option<String>,
    status: Option<String>,
}

async fn list(State(st): St, Extension(ctx): Cx, Query(qs): Query<ListQuery>) -> ApiResult<Response> {
    let codes = viewable_codes(&ctx);
    if let Some(tc) = &qs.target_code {
        if !is_subdivision_code(tc) {
            return Err(ApiError::bad_request("Unknown subdivision code"));
        }
        if codes.as_ref().is_some_and(|c| !c.contains(tc)) {
            require_permission(&st.db, &ctx, &queue_permission(tc, QueueAccess::View), res_id("task_queue", tc)).await?;
        }
    }
    let mut where_ = vec!["facility_id = $1".to_string()];
    let mut params: Vec<P> = p![&ctx.facility_id];
    if let Some(c) = &codes {
        params.push(P::arr(c));
        let n = params.len();
        where_.push(format!("(target_code = ANY(${n}) OR origin_code = ANY(${n}))"));
    }
    if let Some(tc) = &qs.target_code {
        params.push(tc.into());
        where_.push(format!("target_code = ${}", params.len()));
    }
    if let Some(s) = &qs.status {
        params.push(s.into());
        where_.push(format!("status = ${}", params.len()));
    }
    let rows = st
        .db
        .rows(&format!("SELECT {COLS} FROM task WHERE {} ORDER BY created_at DESC LIMIT 200", where_.join(" AND ")), &params)
        .await?;
    Ok(ok(json!({ "tasks": rows })))
}

async fn create(State(st): St, Extension(ctx): Cx, headers: HeaderMap, Body_(body): Body_<TaskCreate>) -> ApiResult<Response> {
    let key = require_idempotency_key(&headers)?;
    let t = valid(body).map_err(|e| ApiError::bad_request("Invalid task").with(e.details.unwrap_or_default()))?;
    if !is_subdivision_code(&t.origin_code) || !is_subdivision_code(&t.target_code) {
        return Err(ApiError::bad_request("Unknown subdivision code"));
    }
    require_permission(&st.db, &ctx, "Adm3c:task.create", res("task")).await?;
    require_permission(&st.db, &ctx, &queue_permission(&t.origin_code, QueueAccess::Work), res_id("task_queue", &t.origin_code)).await?;

    let req = serde_json::to_value(&t).unwrap();
    let mut conn = st.db.conn().await?;
    let (q, claimed) = begin_idempotent(&mut conn, &ctx, &key, "task.create", &req).await?;
    let claim = match claimed {
        Claimed::Replay { status, body } => return Ok(with_replay(status, body, true)),
        Claimed::New(c) => c,
    };
    let task = q
        .one(
            &format!(
                "INSERT INTO task (facility_id, origin_code, target_code, title, priority, created_by, correlation_id)
                 VALUES ($1,$2,$3,$4,$5,$6,$7) RETURNING {COLS}"
            ),
            &p![&ctx.facility_id, &t.origin_code, &t.target_code, &t.title, &t.priority, &ctx.user.id, &ctx.correlation_id],
        )
        .await?;
    let id = task.s("id");
    q.exec("INSERT INTO task_transition (task_id, from_state, to_state, actor_id) VALUES ($1, NULL, $2, $3)", &p![&id, "requested", &ctx.user.id])
        .await?;
    emit(&q, &ctx, Emit {
        kind: types::TASK_CREATED, aggregate_type: "task", aggregate_id: &id, aggregate_version: 1,
        origin_code: &t.origin_code, target_code: Some(&t.target_code), payload: json!({ "taskId": id, "priority": t.priority }),
    })
    .await?;
    append_audit(&q, &Audit::new("task.create", "success").by(&ctx).resource("task", &id)
        .details(json!({ "origin": t.origin_code, "target": t.target_code }))).await?;
    finish(&q, &ctx, &claim, 201, &task).await?;
    q.commit().await?;
    Ok(with_replay(201, task, false))
}

async fn load_task(db: &Db, ctx: &Ctx, id: &str) -> ApiResult<Value> {
    if !crate::modules::ed_common::is_uuid(id) {
        return Err(ApiError::not_found("Task"));
    }
    db.opt(&format!("SELECT {COLS} FROM task WHERE id = $1 AND facility_id = $2"), &p![id, &ctx.facility_id])
        .await?
        .ok_or_else(|| ApiError::not_found("Task"))
}

async fn history(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    let task = load_task(&st.db, &ctx, &id).await?;
    if let Some(codes) = viewable_codes(&ctx) {
        let (tc, oc) = (task.s("targetCode"), task.s("originCode"));
        if !codes.contains(&tc) && !codes.contains(&oc) {
            require_permission(&st.db, &ctx, &queue_permission(&tc, QueueAccess::View), res_id("task", &id)).await?;
        }
    }
    let rows = st
        .db
        .rows(
            r#"SELECT tt.from_state AS "from", tt.to_state AS "to", tt.reason, tt.at, u.display_name AS actor
                 FROM task_transition tt JOIN app_user u ON u.id = tt.actor_id WHERE task_id = $1 ORDER BY tt.id"#,
            &p![task.s("id")],
        )
        .await?;
    Ok(ok(json!({ "task": task, "history": rows })))
}

async fn transition(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, Body_(body): Body_<TaskTransition>) -> ApiResult<Response> {
    let b = valid(body).map_err(|e| ApiError::bad_request("Invalid transition").with(e.details.unwrap_or_default()))?;
    let current = load_task(&st.db, &ctx, &id).await?;
    require_permission(&st.db, &ctx, &queue_permission(&current.s("targetCode"), QueueAccess::Work), res_id("task", &id)).await?;

    let mut conn = st.db.conn().await?;
    let q = conn.begin().await?;
    let task = q.one(&format!("SELECT {COLS} FROM task WHERE id = $1 AND facility_id = $2 FOR UPDATE"), &p![current.s("id"), &ctx.facility_id]).await?;
    if task.i("version") != b.expected_version {
        return Err(ApiError::conflict("version_conflict", "Task was changed by someone else; reload and retry")
            .with(json!({ "currentVersion": task.i("version"), "status": task.s("status") })));
    }
    let from = task.s("status");
    let allowed = task_transitions(&from);
    if !allowed.contains(&b.to.as_str()) {
        return Err(ApiError::unprocessable("invalid_transition", format!("Cannot move task from {from} to {}", b.to)).with(json!({ "allowed": allowed })));
    }
    let reason = b.reason.clone().filter(|r| !r.is_empty());
    if TASK_REASON_REQUIRED.contains(&b.to.as_str()) && reason.is_none() {
        return Err(ApiError::bad_request(format!("A reason is required to mark a task {}", b.to)));
    }
    let tid = task.s("id");
    let updated = q.one(&format!("UPDATE task SET status = $2, version = version + 1, updated_at = now() WHERE id = $1 RETURNING {COLS}"), &p![&tid, &b.to]).await?;
    q.exec("INSERT INTO task_transition (task_id, from_state, to_state, actor_id, reason) VALUES ($1,$2,$3,$4,$5)",
        &p![&tid, &from, &b.to, &ctx.user.id, reason.clone()]).await?;
    emit(&q, &ctx, Emit {
        kind: types::TASK_TRANSITIONED, aggregate_type: "task", aggregate_id: &tid, aggregate_version: updated.i("version"),
        origin_code: &task.s("targetCode"), target_code: Some(&task.s("originCode")), payload: json!({ "taskId": tid, "from": from, "to": b.to }),
    })
    .await?;
    append_audit(&q, &Audit::new("task.transition", "success").by(&ctx).resource("task", &tid).reason(reason)
        .details(json!({ "from": from, "to": b.to }))).await?;
    q.commit().await?;
    Ok(ok(updated))
}

async fn notifications(State(st): St, Extension(ctx): Cx) -> ApiResult<Response> {
    let codes = viewable_codes(&ctx);
    let mut params: Vec<P> = p![&ctx.facility_id];
    let mut filter = "";
    if let Some(c) = &codes {
        params.push(P::arr(c));
        filter = "AND target_code = ANY($2)";
    }
    let rows = st
        .db
        .rows(
            &format!(
                r#"SELECT id, target_code AS "targetCode", kind, title, ref_type AS "refType", ref_id AS "refId", created_at AS "createdAt"
                     FROM notification WHERE facility_id = $1 {filter} ORDER BY created_at DESC LIMIT 50"#
            ),
            &params,
        )
        .await?;
    Ok(ok(json!({ "notifications": rows })))
}

pub struct NewTask<'a> {
    pub origin_code: &'a str,
    pub target_code: &'a str,
    pub title: String,
    /// 'routine' | 'urgent' | 'emergency'
    pub priority: &'a str,
    /// ('ed_episode' | 'code_session', id)
    pub subject: Option<(&'a str, &'a str)>,
}

/// Create a cross-ring task inside an existing transaction (used by clinical workflows such as MTP
/// activation or MLC registration). The caller has already authorized the triggering action.
pub async fn insert_task(q: &Tx<'_>, ctx: &Ctx, t: NewTask<'_>) -> ApiResult<String> {
    if !is_subdivision_code(t.origin_code) || !is_subdivision_code(t.target_code) {
        return Err(ApiError::bad_request("Unknown subdivision code"));
    }
    let title: String = t.title.chars().take(200).collect();
    let task = q
        .one(
            "INSERT INTO task (facility_id, origin_code, target_code, title, priority, created_by, correlation_id, subject_type, subject_id)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9) RETURNING id",
            &p![&ctx.facility_id, t.origin_code, t.target_code, title, t.priority, &ctx.user.id, &ctx.correlation_id,
                t.subject.map(|s| s.0), t.subject.map(|s| s.1)],
        )
        .await?;
    let id = task.s("id");
    q.exec("INSERT INTO task_transition (task_id, from_state, to_state, actor_id) VALUES ($1, NULL, $2, $3)", &p![&id, "requested", &ctx.user.id])
        .await?;
    emit(q, ctx, Emit {
        kind: types::TASK_CREATED, aggregate_type: "task", aggregate_id: &id, aggregate_version: 1,
        origin_code: t.origin_code, target_code: Some(t.target_code), payload: json!({ "taskId": id, "priority": t.priority }),
    })
    .await?;
    append_audit(q, &Audit::new("task.create", "success").by(ctx).resource("task", &id)
        .details(json!({ "origin": t.origin_code, "target": t.target_code, "subject": t.subject.map(|s| s.0) }))).await?;
    Ok(id)
}

/// Consumer: turns task events into notifications for the responsible subdivision (minimal content).
pub fn task_notifier() -> Consumer {
    Consumer { name: "Adm3c.taskNotifier", types: &[types::TASK_CREATED, types::TASK_TRANSITIONED], handle: notify }
}

fn notify<'a>(q: &'a Tx<'a>, evt: &'a EventEnvelope) -> HandlerFuture<'a> {
    Box::pin(async move {
        let to = evt.payload.get("to").and_then(|v| v.as_str()).unwrap_or("");
        if evt.kind == types::TASK_TRANSITIONED && !["completed", "failed", "cancelled"].contains(&to) {
            return Ok(());
        }
        let title = if evt.kind == types::TASK_CREATED {
            format!("New {} task from {}", evt.payload.get("priority").and_then(|v| v.as_str()).unwrap_or(""), evt.origin_code)
        } else {
            format!("Task {to} by {}", evt.origin_code)
        };
        q.exec(
            "INSERT INTO notification (facility_id, target_code, kind, title, ref_type, ref_id, source_event_id)
             VALUES ($1,$2,$3,$4,'task',$5,$6) ON CONFLICT (source_event_id, target_code) DO NOTHING",
            &p![&evt.facility_id, evt.target_code.clone(), &evt.kind, title, &evt.aggregate_id, &evt.event_id],
        )
        .await?;
        Ok(())
    })
}
