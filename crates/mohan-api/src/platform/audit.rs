//! Adm3d — append-only, hash-chained audit trail.
//! Business mutations write their audit row inside the same transaction (FLOW-01). Denials and
//! reads are written in their own transaction. Content is minimal: references, not clinical text.
use crate::crypto::{sha256, stable_stringify};
use crate::db::{Db, P, RowExt, Tx};
use crate::error::ApiResult;
use crate::p;
use crate::platform::context::Ctx;
use serde::Serialize;
use serde_json::{Value, json};

#[derive(Debug, Clone, Default)]
pub struct Audit {
    pub action: String,
    /// 'success' | 'denied' | 'failure'
    pub outcome: String,
    pub resource_type: Option<String>,
    pub resource_id: Option<String>,
    pub reason: Option<String>,
    pub break_glass_id: Option<String>,
    pub details: Option<Value>,
    pub correlation_id: String,
    pub source: Option<String>,
    /// 'user' | 'service' | 'anonymous'
    pub actor_type: Option<String>,
    pub actor_id: Option<String>,
    pub actor_roles: Vec<String>,
    pub session_id: Option<String>,
    pub org_id: Option<String>,
    pub facility_id: Option<String>,
}

impl Audit {
    pub fn new(action: &str, outcome: &str) -> Self {
        Audit { action: action.into(), outcome: outcome.into(), ..Default::default() }
    }
    pub fn resource(mut self, ty: &str, id: impl Into<String>) -> Self {
        self.resource_type = Some(ty.into());
        self.resource_id = Some(id.into());
        self
    }
    pub fn resource_type(mut self, ty: &str) -> Self {
        self.resource_type = Some(ty.into());
        self
    }
    pub fn reason(mut self, r: Option<impl Into<String>>) -> Self {
        self.reason = r.map(Into::into);
        self
    }
    pub fn details(mut self, d: Value) -> Self {
        self.details = Some(d);
        self
    }
    pub fn break_glass(mut self, id: Option<String>) -> Self {
        self.break_glass_id = id;
        self
    }
    /// Attach the authenticated actor and scope.
    pub fn by(mut self, ctx: &Ctx) -> Self {
        self.correlation_id = ctx.correlation_id.clone();
        self.org_id = Some(ctx.org_id.clone());
        self.facility_id = Some(ctx.facility_id.clone());
        self.actor_type = Some("user".into());
        self.actor_id = Some(ctx.user.id.clone());
        self.actor_roles = ctx.roles.clone();
        self.session_id = Some(ctx.session_id.clone());
        self
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Fields<'a> {
    action: &'a str,
    outcome: &'a str,
    correlation_id: &'a str,
    resource_type: Option<&'a str>,
    resource_id: Option<&'a str>,
    reason: Option<&'a str>,
    break_glass_id: Option<&'a str>,
    actor_type: &'a str,
    actor_id: Option<&'a str>,
    actor_roles: &'a [String],
    session_id: Option<&'a str>,
    org_id: Option<&'a str>,
    facility_id: Option<&'a str>,
    source: &'a str,
    details: &'a Value,
}

fn canonical(prev_hash: &str, occurred_at: &str, fields: &Value) -> String {
    let mut o = fields.clone();
    o["prevHash"] = json!(prev_hash);
    o["occurredAt"] = json!(occurred_at);
    stable_stringify(&o)
}

/// ISO-8601 UTC with millisecond precision (`...sss Z`) — the canonical form used in the hash.
pub fn iso_ms(t: chrono::DateTime<chrono::Utc>) -> String {
    t.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
}

pub fn iso_ms_from(s: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(s).map(|t| iso_ms(t.with_timezone(&chrono::Utc))).unwrap_or_else(|_| s.to_string())
}

pub async fn append_audit(q: &Tx<'_>, e: &Audit) -> ApiResult<()> {
    // Row lock on the chain head serializes writers so the chain has no forks.
    let head = q.one("SELECT last_hash FROM audit_chain_head WHERE id = 1 FOR UPDATE", &[]).await?;
    let prev_hash = head.s("last_hash");
    let occurred_at = iso_ms(chrono::Utc::now());
    let empty = json!({});
    let f = Fields {
        action: &e.action,
        outcome: &e.outcome,
        correlation_id: &e.correlation_id,
        resource_type: e.resource_type.as_deref(),
        resource_id: e.resource_id.as_deref(),
        reason: e.reason.as_deref(),
        break_glass_id: e.break_glass_id.as_deref(),
        actor_type: e.actor_type.as_deref().unwrap_or("anonymous"),
        actor_id: e.actor_id.as_deref(),
        actor_roles: &e.actor_roles,
        session_id: e.session_id.as_deref(),
        org_id: e.org_id.as_deref(),
        facility_id: e.facility_id.as_deref(),
        source: e.source.as_deref().unwrap_or("api"),
        details: e.details.as_ref().unwrap_or(&empty),
    };
    let fv = serde_json::to_value(&f).expect("audit fields");
    let hash = sha256(&canonical(&prev_hash, &occurred_at, &fv));
    let ins = q
        .one(
            "INSERT INTO audit_event (occurred_at, org_id, facility_id, actor_type, actor_id, actor_roles, session_id, action,
               resource_type, resource_id, outcome, reason, break_glass_id, correlation_id, source, details, prev_hash, hash)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18) RETURNING id",
            &p![
                occurred_at.as_str(),
                f.org_id,
                f.facility_id,
                f.actor_type,
                f.actor_id,
                P::arr(f.actor_roles),
                f.session_id,
                f.action,
                f.resource_type,
                f.resource_id,
                f.outcome,
                f.reason,
                f.break_glass_id,
                f.correlation_id,
                f.source,
                P::json(f.details),
                prev_hash.as_str(),
                hash.as_str()
            ],
        )
        .await?;
    q.exec("UPDATE audit_chain_head SET last_id = $1, last_hash = $2 WHERE id = 1", &p![ins.s("id"), hash]).await?;
    Ok(())
}

/// Write an audit row in its own transaction (denials, reads).
pub async fn audit_standalone(db: &Db, e: &Audit) -> ApiResult<()> {
    let mut c = db.conn().await?;
    let q = c.begin().await?;
    append_audit(&q, e).await?;
    q.commit().await
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChainVerification {
    pub ok: bool,
    pub checked: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_broken_id: Option<String>,
    pub head_matches: bool,
}

/// Recompute the hash chain. Detects edits made by anyone able to bypass the append-only triggers.
pub async fn verify_audit_chain(db: &Db) -> ApiResult<ChainVerification> {
    let rows = db.rows("SELECT * FROM audit_event ORDER BY id", &[]).await?;
    let mut prev = "GENESIS".to_string();
    for r in &rows {
        let get = |k: &str| r.get(k).cloned().unwrap_or(Value::Null);
        let f = json!({
            "action": get("action"), "outcome": get("outcome"), "correlationId": get("correlation_id"),
            "resourceType": get("resource_type"), "resourceId": get("resource_id"), "reason": get("reason"),
            "breakGlassId": get("break_glass_id"), "actorType": get("actor_type"), "actorId": get("actor_id"),
            "actorRoles": get("actor_roles"), "sessionId": get("session_id"), "orgId": get("org_id"),
            "facilityId": get("facility_id"), "source": get("source"), "details": get("details"),
        });
        let occurred_at = iso_ms_from(&r.s("occurred_at"));
        if r.s("prev_hash") != prev || sha256(&canonical(&prev, &occurred_at, &f)) != r.s("hash") {
            return Ok(ChainVerification { ok: false, checked: rows.len(), first_broken_id: Some(r.s("id")), head_matches: false });
        }
        prev = r.s("hash");
    }
    let head = db.one("SELECT last_hash FROM audit_chain_head WHERE id = 1", &[]).await?;
    let matches = head.s("last_hash") == prev;
    Ok(ChainVerification { ok: matches, checked: rows.len(), first_broken_id: None, head_matches: matches })
}
