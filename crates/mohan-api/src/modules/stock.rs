//! Adm4b / Adm4c / Adm4d — stock by batch and expiry (features modelled on OpenMRS stock management):
//! receive, count (stock-take), issue to a section, write off expired stock, reorder list and ledger.
//! Every issue — including pharmacy dispensing — takes the earliest-expiring batch first (FEFO).
use crate::app::{AppState, Body_, Cx, St, created, ok, take};
use crate::db::{RowExt, Tx};
use crate::error::{ApiError, ApiResult};
use crate::modules::ed_common::*;
use crate::p;
use crate::platform::audit::{Audit, append_audit};
use crate::platform::authz::{require_permission, res, res_id};
use crate::platform::context::Ctx;
use axum::extract::Path;
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Extension, Router, extract::State};
use serde::Deserialize;
use serde_json::{Value, json};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/v1/stock", get(on_hand))
        .route("/v1/stock/reorder", get(reorder))
        .route("/v1/stock/receive", post(receive))
        .route("/v1/stock/adjust", post(adjust))
        .route("/v1/stock/issue", post(issue))
        .route("/v1/stock/expire", post(expire))
        .route("/v1/stock/items/{id}/ledger", get(ledger))
        .route("/v1/stock/items/{id}/price", post(set_price))
}

async fn can_view(st: &AppState, ctx: &Ctx) -> ApiResult<()> {
    if ctx.has("Adm4c:stock.manage") || ctx.has("Adm4d:dispense") {
        return Ok(());
    }
    require_permission(&st.db, ctx, "Adm4a:item.read", res("stock")).await.map(|_| ())
}

fn today() -> String {
    (chrono::Utc::now() + chrono::Duration::minutes(330)).date_naive().to_string()
}

/// Take `qty` of an item from stock, earliest expiry first, skipping expired batches. Returns the batches used.
#[allow(clippy::too_many_arguments)]
pub async fn take_fefo(q: &Tx<'_>, ctx: &Ctx, item_id: &str, qty: f64, kind: &str, unit_code: Option<&str>, order_id: Option<&str>, reason: Option<&str>) -> ApiResult<Vec<Value>> {
    let batches = q
        .rows(
            "SELECT id, batch_no, qty::float AS qty, expiry_date FROM stock_batch
              WHERE facility_id = $1 AND item_id = $2 AND qty > 0 AND (expiry_date IS NULL OR expiry_date >= $3::date)
              ORDER BY expiry_date NULLS LAST, received_at FOR UPDATE",
            &p![&ctx.facility_id, item_id, today()],
        )
        .await?;
    let available: f64 = batches.iter().map(|b| b.f("qty").unwrap_or(0.0)).sum();
    if available + 1e-9 < qty {
        return Err(ApiError::conflict("insufficient_stock", format!("Only {available} in stock (unexpired)")).with(json!({ "available": available })));
    }
    let mut left = qty;
    let mut used = vec![];
    for b in batches {
        if left <= 1e-9 {
            break;
        }
        let have = b.f("qty").unwrap_or(0.0);
        let take = have.min(left);
        q.exec("UPDATE stock_batch SET qty = qty - $2 WHERE id = $1", &p![b.s("id"), take]).await?;
        q.exec(
            "INSERT INTO stock_txn (facility_id, item_id, batch_id, kind, qty, unit_code, order_id, reason, actor_id) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)",
            &p![&ctx.facility_id, item_id, b.s("id"), kind, -take, unit_code, order_id, reason, &ctx.user.id],
        )
        .await?;
        used.push(json!({ "batchNo": b.s("batch_no"), "qty": take, "expiryDate": b.os("expiry_date") }));
        left -= take;
    }
    Ok(used)
}

async fn on_hand(State(st): St, Extension(ctx): Cx) -> ApiResult<Response> {
    can_view(&st, &ctx).await?;
    let t = today();
    let items = st
        .db
        .rows(
            r#"SELECT i.id, i.code, i.name, i.item_type AS "itemType", i.base_unit AS "baseUnit", i.strength, i.form, i.price_paise AS "pricePaise",
                      i.reorder_level::float AS "reorderLevel",
                      COALESCE((SELECT sum(b.qty) FROM stock_batch b WHERE b.item_id = i.id AND (b.expiry_date IS NULL OR b.expiry_date >= $2::date)), 0)::float AS "onHand",
                      COALESCE((SELECT sum(b.qty) FROM stock_batch b WHERE b.item_id = i.id AND b.expiry_date < $2::date), 0)::float AS expired,
                      (SELECT min(b.expiry_date) FROM stock_batch b WHERE b.item_id = i.id AND b.qty > 0 AND b.expiry_date >= $2::date) AS "nextExpiry",
                      COALESCE((SELECT json_agg(json_build_object('id', b.id, 'batchNo', b.batch_no, 'expiryDate', b.expiry_date, 'qty', b.qty::float) ORDER BY b.expiry_date NULLS LAST)
                                  FROM stock_batch b WHERE b.item_id = i.id AND b.qty > 0), '[]'::json) AS batches
                 FROM item i WHERE i.facility_id = $1 AND i.status = 'active' ORDER BY i.name"#,
            &p![&ctx.facility_id, &t],
        )
        .await?;
    let soon = (chrono::NaiveDate::parse_from_str(&t, "%Y-%m-%d").unwrap() + chrono::Duration::days(90)).to_string();
    let items: Vec<Value> = items
        .into_iter()
        .map(|mut i| {
            let low = i.f("reorderLevel").is_some_and(|r| i.f("onHand").unwrap_or(0.0) <= r);
            let expiring = i.os("nextExpiry").is_some_and(|e| e <= soon);
            i["low"] = json!(low);
            i["expiringSoon"] = json!(expiring);
            i
        })
        .collect();
    Ok(ok(json!({ "items": items, "today": t })))
}

async fn reorder(State(st): St, Extension(ctx): Cx) -> ApiResult<Response> {
    can_view(&st, &ctx).await?;
    let rows = st
        .db
        .rows(
            r#"SELECT * FROM (
                 SELECT i.id, i.code, i.name, i.base_unit AS "baseUnit", i.reorder_level::float AS "reorderLevel",
                        COALESCE((SELECT sum(b.qty) FROM stock_batch b WHERE b.item_id = i.id AND (b.expiry_date IS NULL OR b.expiry_date >= $2::date)), 0)::float AS "onHand",
                        COALESCE((SELECT -sum(x.qty) FROM stock_txn x WHERE x.item_id = i.id AND x.kind IN ('issue','dispense') AND x.at > now() - interval '30 days'), 0)::float AS "used30d"
                   FROM item i WHERE i.facility_id = $1 AND i.status = 'active' AND i.reorder_level IS NOT NULL) s
               WHERE "onHand" <= "reorderLevel" ORDER BY name"#,
            &p![&ctx.facility_id, today()],
        )
        .await?;
    // Suggest enough for a month's use plus the reorder level, at least twice the level.
    let rows: Vec<Value> = rows
        .into_iter()
        .map(|mut r| {
            let level = r.f("reorderLevel").unwrap_or(0.0);
            let want = (level * 2.0).max(level + r.f("used30d").unwrap_or(0.0)) - r.f("onHand").unwrap_or(0.0);
            r["suggested"] = json!(want.max(0.0).ceil());
            r
        })
        .collect();
    Ok(ok(json!({ "items": rows })))
}

async fn item_here(q: &Tx<'_>, ctx: &Ctx, id: &str) -> ApiResult<Value> {
    if !is_uuid(id) {
        return Err(ApiError::not_found("Item"));
    }
    q.opt("SELECT id, name, base_unit FROM item WHERE id = $1 AND facility_id = $2", &p![id, &ctx.facility_id]).await?.ok_or_else(|| ApiError::not_found("Item"))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReceiveIn {
    item_id: String,
    batch_no: String,
    #[serde(default)]
    expiry_date: Option<String>,
    qty: f64,
    #[serde(default)]
    unit_cost: Option<f64>,
    #[serde(default)]
    supplier: Option<String>,
}

async fn receive(State(st): St, Extension(ctx): Cx, body: Result<Body_<ReceiveIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm4c:stock.manage", res("stock")).await?;
    let b = take(body, "Invalid receipt")?;
    let mut errs = vec![];
    let batch = b.batch_no.trim().to_uppercase();
    check_len(&mut errs, "batchNo", &batch, 1, 40);
    check_num(&mut errs, "qty", Some(b.qty), 0.01, 1_000_000.0);
    check_num(&mut errs, "unitCost", b.unit_cost, 0.0, 10_000_000.0);
    let expiry = crate::modules::chart::parse_date(&mut errs, "expiryDate", &b.expiry_date);
    let supplier = crate::modules::chart::opt_text(&mut errs, "supplier", &b.supplier, 120);
    if expiry.as_deref().is_some_and(|e| e < today().as_str()) {
        errs.push("expiryDate: this batch has already expired".into());
    }
    finish_checks("Invalid receipt", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    item_here(&q, &ctx, &b.item_id).await?;
    let existing = q.opt("SELECT id, expiry_date FROM stock_batch WHERE facility_id = $1 AND item_id = $2 AND batch_no = $3 FOR UPDATE", &p![&ctx.facility_id, &b.item_id, &batch]).await?;
    let bid = match existing {
        Some(e) => {
            if expiry.is_some() && e.os("expiry_date") != expiry {
                return Err(ApiError::conflict("batch_expiry_mismatch", "This batch number is already in stock with a different expiry date"));
            }
            q.exec("UPDATE stock_batch SET qty = qty + $2 WHERE id = $1", &p![e.s("id"), b.qty]).await?;
            e.s("id")
        }
        None => q
            .one(
                "INSERT INTO stock_batch (facility_id, item_id, batch_no, expiry_date, qty, unit_cost_paise) VALUES ($1,$2,$3,$4,$5,$6) RETURNING id",
                &p![&ctx.facility_id, &b.item_id, &batch, expiry, b.qty, b.unit_cost.map(|c| (c * 100.0).round() as i64)],
            )
            .await?
            .s("id"),
    };
    q.exec(
        "INSERT INTO stock_txn (facility_id, item_id, batch_id, kind, qty, supplier, actor_id) VALUES ($1,$2,$3,'receipt',$4,$5,$6)",
        &p![&ctx.facility_id, &b.item_id, &bid, b.qty, supplier, &ctx.user.id],
    )
    .await?;
    append_audit(&q, &Audit::new("stock.receive", "success").by(&ctx).resource("item", &b.item_id).details(json!({ "qty": b.qty, "batchNo": batch }))).await?;
    q.commit().await?;
    Ok(created(json!({ "batchId": bid })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AdjustIn {
    batch_id: String,
    counted_qty: f64,
    reason: String,
}

async fn adjust(State(st): St, Extension(ctx): Cx, body: Result<Body_<AdjustIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm4c:stock.manage", res("stock")).await?;
    let b = take(body, "Invalid count")?;
    let mut errs = vec![];
    check_num(&mut errs, "countedQty", Some(b.counted_qty), 0.0, 1_000_000.0);
    check_len(&mut errs, "reason", &b.reason, 3, 200);
    finish_checks("Invalid count", errs)?;
    if !is_uuid(&b.batch_id) {
        return Err(ApiError::not_found("Batch"));
    }
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let batch = q
        .opt("SELECT id, item_id, qty::float AS qty FROM stock_batch WHERE id = $1 AND facility_id = $2 FOR UPDATE", &p![&b.batch_id, &ctx.facility_id])
        .await?
        .ok_or_else(|| ApiError::not_found("Batch"))?;
    let diff = b.counted_qty - batch.f("qty").unwrap_or(0.0);
    if diff.abs() < 1e-9 {
        return Ok(ok(json!({ "difference": 0 })));
    }
    q.exec("UPDATE stock_batch SET qty = $2 WHERE id = $1", &p![&b.batch_id, b.counted_qty]).await?;
    q.exec(
        "INSERT INTO stock_txn (facility_id, item_id, batch_id, kind, qty, reason, actor_id) VALUES ($1,$2,$3,'adjust',$4,$5,$6)",
        &p![&ctx.facility_id, batch.s("item_id"), &b.batch_id, diff, b.reason.trim(), &ctx.user.id],
    )
    .await?;
    append_audit(&q, &Audit::new("stock.adjust", "success").by(&ctx).resource("stock_batch", &b.batch_id).details(json!({ "difference": diff }))).await?;
    q.commit().await?;
    Ok(ok(json!({ "difference": diff })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct IssueIn {
    item_id: String,
    qty: f64,
    unit_code: String,
}

async fn issue(State(st): St, Extension(ctx): Cx, body: Result<Body_<IssueIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm4c:stock.manage", res("stock")).await?;
    let b = take(body, "Invalid issue")?;
    let mut errs = vec![];
    check_num(&mut errs, "qty", Some(b.qty), 0.01, 1_000_000.0);
    if !mohan_core::is_subdivision_code(&b.unit_code) {
        errs.push("unitCode: not a section".into());
    }
    finish_checks("Invalid issue", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    item_here(&q, &ctx, &b.item_id).await?;
    let used = take_fefo(&q, &ctx, &b.item_id, b.qty, "issue", Some(&b.unit_code), None, None).await?;
    append_audit(&q, &Audit::new("stock.issue", "success").by(&ctx).resource("item", &b.item_id).details(json!({ "qty": b.qty, "to": b.unit_code }))).await?;
    q.commit().await?;
    Ok(created(json!({ "batches": used })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ExpireIn {
    batch_id: String,
}

async fn expire(State(st): St, Extension(ctx): Cx, body: Result<Body_<ExpireIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm4c:stock.manage", res("stock")).await?;
    let b = take(body, "Invalid request")?;
    if !is_uuid(&b.batch_id) {
        return Err(ApiError::not_found("Batch"));
    }
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let batch = q
        .opt("SELECT id, item_id, qty::float AS qty FROM stock_batch WHERE id = $1 AND facility_id = $2 FOR UPDATE", &p![&b.batch_id, &ctx.facility_id])
        .await?
        .ok_or_else(|| ApiError::not_found("Batch"))?;
    let qty = batch.f("qty").unwrap_or(0.0);
    if qty <= 0.0 {
        return Err(ApiError::conflict("batch_empty", "Nothing left in this batch"));
    }
    q.exec("UPDATE stock_batch SET qty = 0 WHERE id = $1", &p![&b.batch_id]).await?;
    q.exec(
        "INSERT INTO stock_txn (facility_id, item_id, batch_id, kind, qty, reason, actor_id) VALUES ($1,$2,$3,'expired',$4,'written off',$5)",
        &p![&ctx.facility_id, batch.s("item_id"), &b.batch_id, -qty, &ctx.user.id],
    )
    .await?;
    append_audit(&q, &Audit::new("stock.expire", "success").by(&ctx).resource("stock_batch", &b.batch_id)).await?;
    q.commit().await?;
    Ok(ok(json!({ "writtenOff": qty })))
}

async fn ledger(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    can_view(&st, &ctx).await?;
    if !is_uuid(&id) {
        return Err(ApiError::not_found("Item"));
    }
    let rows = st
        .db
        .rows(
            r#"SELECT x.id, x.kind, x.qty::float AS qty, x.unit_code AS "unitCode", x.supplier, x.reason, x.at, b.batch_no AS "batchNo",
                      u.display_name AS "by", o.order_no AS "orderNo"
                 FROM stock_txn x JOIN stock_batch b ON b.id = x.batch_id JOIN app_user u ON u.id = x.actor_id LEFT JOIN clinical_order o ON o.id = x.order_id
                WHERE x.item_id = $1 AND x.facility_id = $2 ORDER BY x.at DESC, x.id DESC LIMIT 200"#,
            &p![&id, &ctx.facility_id],
        )
        .await?;
    Ok(ok(json!({ "entries": rows })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PriceIn {
    price: f64,
    #[serde(default)]
    strength: Option<String>,
    #[serde(default)]
    form: Option<String>,
    #[serde(default)]
    reorder_level: Option<f64>,
}

async fn set_price(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<PriceIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm4c:stock.manage", res_id("item", &id)).await?;
    let b = take(body, "Invalid price")?;
    let mut errs = vec![];
    check_num(&mut errs, "price", Some(b.price), 0.0, 10_000_000.0);
    check_num(&mut errs, "reorderLevel", b.reorder_level, 0.0, 1_000_000.0);
    let strength = crate::modules::chart::opt_text(&mut errs, "strength", &b.strength, 40);
    let form = crate::modules::chart::opt_text(&mut errs, "form", &b.form, 40);
    finish_checks("Invalid price", errs)?;
    if !is_uuid(&id) {
        return Err(ApiError::not_found("Item"));
    }
    let n = st
        .db
        .exec(
            "UPDATE item SET price_paise = $3, strength = COALESCE($4, strength), form = COALESCE($5, form), reorder_level = COALESCE($6, reorder_level)
              WHERE id = $1 AND facility_id = $2",
            &p![&id, &ctx.facility_id, (b.price * 100.0).round() as i64, strength, form, b.reorder_level],
        )
        .await?;
    if n == 0 {
        return Err(ApiError::not_found("Item"));
    }
    Ok(ok(json!({ "ok": true })))
}
