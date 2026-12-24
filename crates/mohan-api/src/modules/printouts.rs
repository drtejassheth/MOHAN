//! Everything a printed page needs in one call: the hospital's letterhead, the patient and the document itself,
//! so a report can be printed from wherever the work is done (the patient's page, the laboratory, imaging).
use crate::app::{AppState, Cx, St, ok};
use crate::db::RowExt;
use crate::error::{ApiError, ApiResult};
use crate::modules::chart::chart_read;
use crate::modules::ed_common::is_uuid;
use crate::modules::hospital::{letterhead, patient_print};
use crate::modules::orders::{ORDER_COLS, ORDER_JOINS, with_results};
use crate::p;
use axum::extract::{Extension, Path, State};
use axum::response::Response;
use axum::{Router, routing::get};
use serde_json::json;

pub fn routes() -> Router<AppState> {
    Router::new().route("/v1/print/order/{id}", get(order))
}

/// A laboratory report or a scan report. The section that did the work may print it; anyone else needs the chart.
async fn order(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    if !is_uuid(&id) {
        return Err(ApiError::not_found("Order"));
    }
    let o = st
        .db
        .opt(
            &format!(r#"SELECT {ORDER_COLS}, o.patient_id AS "patientId" FROM clinical_order o {ORDER_JOINS} WHERE o.id = $1 AND o.facility_id = $2"#),
            &p![&id, &ctx.facility_id],
        )
        .await?
        .ok_or_else(|| ApiError::not_found("Order"))?;
    let patient_id = o.s("patientId");
    let own_desk = match o.s("kind").as_str() {
        "lab" => ctx.has("Med4a:lab.work"),
        "imaging" => ctx.has("Med4b:imaging.work"),
        _ => ctx.has("Adm4d:dispense"),
    };
    if !own_desk {
        chart_read(&st.db, &ctx, &patient_id).await?;
    }
    let order = with_results(&st.db, vec![o]).await?.remove(0);
    let mut hospital = letterhead(&st.db, &ctx).await?;
    hospital["demo"] = json!(crate::modules::hospital::is_demo(&st.db, &ctx).await?);
    Ok(ok(json!({ "hospital": hospital, "patient": patient_print(&st.db, &patient_id).await?, "order": order })))
}
