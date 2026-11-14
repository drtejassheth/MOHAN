//! Adm4a — item master. Demonstrates the Phase 1 write pattern:
//! authorize -> idempotency claim -> business row -> outbox event -> audit row, all in one transaction.
use crate::app::{AppState, Body_, Cx, St, ok, valid, with_replay};
use crate::db::RowExt;
use crate::error::{ApiError, ApiResult};
use crate::p;
use crate::platform::audit::{Audit, append_audit};
use crate::platform::authz::{require_permission, res, res_id};
use crate::platform::idempotency::{Claimed, begin_idempotent, finish, require_idempotency_key};
use crate::platform::outbox::{Emit, emit};
use axum::extract::Path;
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::get;
use axum::{Extension, Router, extract::State};
use mohan_core::events::types;
use mohan_core::schemas::ItemCreate;
use serde_json::json;

const COLS: &str = r#"id, code, name, item_type AS "itemType", base_unit AS "baseUnit", storage,
  reorder_level::text AS "reorderLevel", status, version, created_at AS "createdAt""#;

pub fn routes() -> Router<AppState> {
    Router::new().route("/v1/items", get(list).post(create)).route("/v1/items/{id}", get(one))
}

async fn list(State(st): St, Extension(ctx): Cx) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm4a:item.read", res("item")).await?;
    let rows = st.db.rows(&format!("SELECT {COLS} FROM item WHERE facility_id = $1 ORDER BY code LIMIT 500"), &p![&ctx.facility_id]).await?;
    Ok(ok(json!({ "items": rows })))
}

async fn one(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm4a:item.read", res_id("item", &id)).await?;
    if !crate::modules::ed_common::is_uuid(&id) {
        return Err(ApiError::not_found("Item"));
    }
    // Facility scope is part of the WHERE clause: another facility's item is indistinguishable from a missing one.
    let row = st.db.opt(&format!("SELECT {COLS} FROM item WHERE id = $1 AND facility_id = $2"), &p![&id, &ctx.facility_id]).await?;
    row.map(ok).ok_or_else(|| ApiError::not_found("Item"))
}

async fn create(State(st): St, Extension(ctx): Cx, headers: HeaderMap, Body_(body): Body_<ItemCreate>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm4a:item.create", res("item")).await?;
    let key = require_idempotency_key(&headers)?;
    let input = valid(body).map_err(|e| ApiError::bad_request("Invalid item").with(e.details.unwrap_or_default()))?;
    let req = serde_json::to_value(&input).unwrap();
    let r: ApiResult<Response> = async {
        let mut conn = st.db.conn().await?;
        let (q, claimed) = begin_idempotent(&mut conn, &ctx, &key, "item.create", &req).await?;
        let claim = match claimed {
            Claimed::Replay { status, body } => return Ok(with_replay(status, body, true)),
            Claimed::New(c) => c,
        };
        let item = q
            .one(
                &format!(
                    "INSERT INTO item (facility_id, code, name, item_type, base_unit, storage, reorder_level, created_by)
                     VALUES ($1,$2,$3,$4,$5,$6,$7,$8) RETURNING {COLS}"
                ),
                &p![&ctx.facility_id, &input.code, &input.name, &input.item_type, &input.base_unit, input.storage.clone(), input.reorder_level.clone(), &ctx.user.id],
            )
            .await?;
        let id = item.s("id");
        emit(&q, &ctx, Emit {
            kind: types::ITEM_CREATED, aggregate_type: "item", aggregate_id: &id, aggregate_version: 1, origin_code: "Adm4a", target_code: None,
            payload: json!({ "itemId": id, "code": item.s("code"), "itemType": item.s("itemType") }),
        })
        .await?;
        append_audit(&q, &Audit::new("item.create", "success").by(&ctx).resource("item", &id)).await?;
        finish(&q, &ctx, &claim, 201, &item).await?;
        q.commit().await?;
        Ok(with_replay(201, item, false))
    }
    .await;
    r.map_err(|e| {
        if e.is_unique_violation() {
            ApiError::conflict("duplicate_item_code", format!("Item code {} already exists at this facility", input.code))
        } else {
            e
        }
    })
}
