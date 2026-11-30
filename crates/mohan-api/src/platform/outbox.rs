//! FLOW-01 — transactional outbox + idempotent inbox.
//! `emit()` is called inside the business transaction, so an event exists iff the change committed.
//! The relay delivers at-least-once; each consumer records (consumer, event_id) in inbox_record in the
//! same transaction as its side effect, so redelivery is a no-op.
use crate::db::{Db, P, RowExt, Tx};
use crate::error::ApiResult;
use crate::p;
use crate::platform::audit::iso_ms_from;
use crate::platform::context::Ctx;
use mohan_core::events::EventEnvelope;
use serde::Serialize;
use serde_json::Value;
use std::future::Future;
use std::pin::Pin;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub struct Emit<'a> {
    pub kind: &'a str,
    pub aggregate_type: &'a str,
    pub aggregate_id: &'a str,
    pub aggregate_version: i64,
    pub origin_code: &'a str,
    pub target_code: Option<&'a str>,
    pub payload: Value,
}

pub async fn emit(q: &Tx<'_>, ctx: &Ctx, e: Emit<'_>) -> ApiResult<String> {
    let event_id = uuid::Uuid::new_v4().to_string();
    q.exec(
        "INSERT INTO outbox_event (event_id, type, schema_version, occurred_at, org_id, facility_id, aggregate_type,
           aggregate_id, aggregate_version, actor_ref, correlation_id, causation_id, origin_code, target_code, payload)
         VALUES ($1,$2,1,now(),$3,$4,$5,$6,$7,$8,$9,NULL,$10,$11,$12)",
        &[
            P::from(&event_id),
            e.kind.into(),
            (&ctx.org_id).into(),
            (&ctx.facility_id).into(),
            e.aggregate_type.into(),
            e.aggregate_id.into(),
            e.aggregate_version.into(),
            format!("user:{}", ctx.user.id).into(),
            (&ctx.correlation_id).into(),
            e.origin_code.into(),
            P::opt(e.target_code),
            P::json(&e.payload),
        ],
    )
    .await?;
    Ok(event_id)
}

pub type HandlerFuture<'a> = Pin<Box<dyn Future<Output = ApiResult<()>> + Send + 'a>>;

/// A consumer reacts to events inside the inbox transaction.
pub struct Consumer {
    pub name: &'static str,
    pub types: &'static [&'static str],
    pub handle: for<'a> fn(&'a Tx<'a>, &'a EventEnvelope) -> HandlerFuture<'a>,
}

fn to_envelope(r: &Value) -> EventEnvelope {
    EventEnvelope {
        event_id: r.s("event_id"),
        kind: r.s("type"),
        schema_version: r.i("schema_version") as i32,
        occurred_at: iso_ms_from(&r.s("occurred_at")),
        recorded_at: iso_ms_from(&r.s("recorded_at")),
        org_id: r.s("org_id"),
        facility_id: r.s("facility_id"),
        aggregate_type: r.s("aggregate_type"),
        aggregate_id: r.s("aggregate_id"),
        aggregate_version: r.i("aggregate_version"),
        actor_ref: r.s("actor_ref"),
        correlation_id: r.s("correlation_id"),
        causation_id: r.os("causation_id"),
        origin_code: r.s("origin_code"),
        target_code: r.os("target_code"),
        payload: r["payload"].clone(),
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayStats {
    pub published: u32,
    pub failed: u32,
    pub dead_lettered: u32,
}

pub struct OutboxRelay {
    db: Db,
    consumers: Vec<Consumer>,
    pub max_attempts: i64,
    batch_size: i64,
    base_backoff_ms: i64,
    running: AtomicBool,
}

impl OutboxRelay {
    pub fn new(db: Db, consumers: Vec<Consumer>) -> Self {
        Self::with_options(db, consumers, 8, 50, 1000)
    }

    pub fn with_options(db: Db, consumers: Vec<Consumer>, max_attempts: i64, batch_size: i64, base_backoff_ms: i64) -> Self {
        OutboxRelay { db, consumers, max_attempts, batch_size, base_backoff_ms, running: AtomicBool::new(false) }
    }

    /// Deliver due events. Repeats batches while progress is made (bounded), so events released by an
    /// earlier delivery for the same aggregate go out in the same run. Single relay per deployment (documented).
    pub async fn run_once(&self) -> ApiResult<RelayStats> {
        if self.running.swap(true, Ordering::SeqCst) {
            return Ok(RelayStats::default());
        }
        let r = self.run_inner().await;
        self.running.store(false, Ordering::SeqCst);
        r
    }

    async fn run_inner(&self) -> ApiResult<RelayStats> {
        let mut st = RelayStats::default();
        for _pass in 0..10 {
            let before = st.published;
            // Per-aggregate ordering: skip an event while an earlier one for the same aggregate is still pending.
            let due = self
                .db
                .rows(
                    "SELECT * FROM outbox_event e
                      WHERE e.published_at IS NULL AND e.dead_lettered_at IS NULL AND e.next_attempt_at <= now()
                        AND NOT EXISTS (SELECT 1 FROM outbox_event p
                                         WHERE p.aggregate_type = e.aggregate_type AND p.aggregate_id = e.aggregate_id
                                           AND p.seq < e.seq AND p.published_at IS NULL AND p.dead_lettered_at IS NULL)
                      ORDER BY e.seq LIMIT $1",
                    &p![self.batch_size],
                )
                .await?;
            for row in &due {
                let evt = to_envelope(row);
                let mut error: Option<String> = None;
                for c in self.consumers.iter().filter(|c| c.types.contains(&evt.kind.as_str())) {
                    let res: ApiResult<()> = async {
                        let mut conn = self.db.conn().await?;
                        let q = conn.begin().await?;
                        let claimed = q
                            .opt(
                                "INSERT INTO inbox_record (consumer, event_id) VALUES ($1, $2) ON CONFLICT DO NOTHING RETURNING event_id",
                                &p![c.name, &evt.event_id],
                            )
                            .await?;
                        if claimed.is_none() {
                            return Ok(()); // already processed by this consumer
                        }
                        (c.handle)(&q, &evt).await?;
                        q.commit().await
                    }
                    .await;
                    if let Err(e) = res {
                        error = Some(format!("{}: {}", c.name, e.message).chars().take(1000).collect());
                    }
                }
                match error {
                    None => {
                        self.db
                            .exec("UPDATE outbox_event SET published_at = now(), last_error = NULL WHERE event_id = $1", &p![&evt.event_id])
                            .await?;
                        st.published += 1;
                    }
                    Some(err) => {
                        let attempts = row.i("attempts") + 1;
                        let dead = attempts >= self.max_attempts;
                        let backoff = (self.base_backoff_ms.saturating_mul(1i64 << (attempts - 1).clamp(0, 30))).min(5 * 60_000);
                        self.db
                            .exec(
                                "UPDATE outbox_event SET attempts = $2, last_error = $3,
                                   next_attempt_at = now() + ($4 || ' milliseconds')::interval,
                                   dead_lettered_at = CASE WHEN $5 THEN now() ELSE NULL END
                                 WHERE event_id = $1",
                                &p![&evt.event_id, attempts, err, backoff.to_string(), dead],
                            )
                            .await?;
                        if dead {
                            st.dead_lettered += 1;
                        } else {
                            st.failed += 1;
                        }
                    }
                }
            }
            if due.is_empty() || st.published == before {
                break;
            }
        }
        Ok(st)
    }

    /// Run the relay forever on an interval (spawned by the server).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn start(self: Arc<Self>, interval_ms: u64) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(std::time::Duration::from_millis(interval_ms));
            loop {
                tick.tick().await;
                if let Err(e) = self.run_once().await {
                    tracing::error!("[outbox] relay error: {}", e.message);
                }
            }
        })
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OutboxStatus {
    pub pending: i64,
    pub retrying: i64,
    pub dead_lettered: i64,
    pub oldest_pending_seconds: i64,
}

pub async fn outbox_status(db: &Db) -> ApiResult<OutboxStatus> {
    let r = db
        .one(
            "SELECT count(*) FILTER (WHERE published_at IS NULL AND dead_lettered_at IS NULL)::int AS pending,
                    count(*) FILTER (WHERE dead_lettered_at IS NOT NULL)::int AS dead_lettered,
                    count(*) FILTER (WHERE published_at IS NULL AND dead_lettered_at IS NULL AND attempts > 0)::int AS retrying,
                    COALESCE(EXTRACT(EPOCH FROM now() - min(recorded_at) FILTER (WHERE published_at IS NULL AND dead_lettered_at IS NULL)), 0)::float AS oldest_pending_seconds
               FROM outbox_event",
            &[],
        )
        .await?;
    Ok(OutboxStatus {
        pending: r.i("pending"),
        retrying: r.i("retrying"),
        dead_lettered: r.i("dead_lettered"),
        oldest_pending_seconds: r.f("oldest_pending_seconds").unwrap_or(0.0).round() as i64,
    })
}
