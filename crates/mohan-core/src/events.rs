//! Domain event envelope (FLOW-01). Payloads stay minimal; consumers fetch detail via authorized APIs.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventEnvelope {
    pub event_id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub schema_version: i32,
    pub occurred_at: String,
    pub recorded_at: String,
    pub org_id: String,
    pub facility_id: String,
    pub aggregate_type: String,
    pub aggregate_id: String,
    pub aggregate_version: i64,
    /// `user:<id>` or `service:<name>`
    pub actor_ref: String,
    pub correlation_id: String,
    pub causation_id: Option<String>,
    /// Ring subdivision that emitted the event.
    pub origin_code: String,
    /// Ring subdivision responsible, when routed.
    pub target_code: Option<String>,
    pub payload: serde_json::Value,
}

pub mod types {
    pub const ITEM_CREATED: &str = "ItemCreated";
    pub const TASK_CREATED: &str = "TaskCreated";
    pub const TASK_TRANSITIONED: &str = "TaskTransitioned";
    pub const BREAK_GLASS_ACTIVATED: &str = "BreakGlassActivated";
}
