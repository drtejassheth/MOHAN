// FLOW-01 — transactional outbox + idempotent inbox.
// emit() is called inside the business transaction, so an event exists iff the change committed.
// The relay delivers at-least-once; each consumer records (consumer, event_id) in inbox_record in the
// same transaction as its side effect, so redelivery is a no-op.
import { randomUUID } from 'node:crypto';
import type { EventEnvelope } from '@mohan/shared';
import type { Db, Queryable } from '../db/db.js';
import type { RequestContext } from './context.js';

export interface EmitInput {
  type: string;
  schemaVersion?: number;
  aggregateType: string;
  aggregateId: string;
  aggregateVersion: number;
  originCode: string;
  targetCode?: string | null;
  payload: Record<string, unknown>;
  causationId?: string | null;
  occurredAt?: string;
}

export async function emit(q: Queryable, ctx: RequestContext, e: EmitInput): Promise<string> {
  const eventId = randomUUID();
  await q.query(
    `INSERT INTO outbox_event (event_id, type, schema_version, occurred_at, org_id, facility_id, aggregate_type,
       aggregate_id, aggregate_version, actor_ref, correlation_id, causation_id, origin_code, target_code, payload)
     VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15)`,
    [eventId, e.type, e.schemaVersion ?? 1, e.occurredAt ?? new Date().toISOString(), ctx.orgId, ctx.facilityId,
     e.aggregateType, e.aggregateId, e.aggregateVersion, `user:${ctx.user.id}`, ctx.correlationId,
     e.causationId ?? null, e.originCode, e.targetCode ?? null, JSON.stringify(e.payload)],
  );
  return eventId;
}

export interface Consumer {
  name: string;
  types: string[];
  handle(q: Queryable, evt: EventEnvelope): Promise<void>;
}

function toEnvelope(r: any): EventEnvelope {
  return {
    eventId: r.event_id, type: r.type, schemaVersion: r.schema_version,
    occurredAt: new Date(r.occurred_at).toISOString(), recordedAt: new Date(r.recorded_at).toISOString(),
    orgId: r.org_id, facilityId: r.facility_id, aggregateType: r.aggregate_type, aggregateId: r.aggregate_id,
    aggregateVersion: r.aggregate_version, actorRef: r.actor_ref, correlationId: r.correlation_id,
    causationId: r.causation_id, originCode: r.origin_code, targetCode: r.target_code, payload: r.payload,
  };
}

export interface RelayOptions { maxAttempts?: number; batchSize?: number; baseBackoffMs?: number }

export class OutboxRelay {
  private timer: NodeJS.Timeout | null = null;
  private running = false;
  readonly maxAttempts: number;
  private readonly batchSize: number;
  private readonly baseBackoffMs: number;

  constructor(private readonly db: Db, private readonly consumers: Consumer[], opts: RelayOptions = {}) {
    this.maxAttempts = opts.maxAttempts ?? 8;
    this.batchSize = opts.batchSize ?? 50;
    this.baseBackoffMs = opts.baseBackoffMs ?? 1000;
  }

  /**
   * Deliver due events. Repeats batches while progress is made (bounded), so events released by an
   * earlier delivery for the same aggregate go out in the same run. Single relay per deployment (documented).
   */
  async runOnce(): Promise<{ published: number; failed: number; deadLettered: number }> {
    if (this.running) return { published: 0, failed: 0, deadLettered: 0 };
    this.running = true;
    let published = 0, failed = 0, deadLettered = 0;
    try {
     for (let pass = 0; pass < 10; pass++) {
      const publishedBefore = published;
      // Per-aggregate ordering: skip an event while an earlier one for the same aggregate is still pending.
      const due = (await this.db.query<any>(
        `SELECT * FROM outbox_event e
          WHERE e.published_at IS NULL AND e.dead_lettered_at IS NULL AND e.next_attempt_at <= now()
            AND NOT EXISTS (SELECT 1 FROM outbox_event p
                             WHERE p.aggregate_type = e.aggregate_type AND p.aggregate_id = e.aggregate_id
                               AND p.seq < e.seq AND p.published_at IS NULL AND p.dead_lettered_at IS NULL)
          ORDER BY e.seq LIMIT $1`, [this.batchSize])).rows;
      for (const row of due) {
        const evt = toEnvelope(row);
        let error: string | null = null;
        for (const c of this.consumers.filter(c => c.types.includes(evt.type))) {
          try {
            await this.db.tx(async q => {
              const claimed = await q.query(
                'INSERT INTO inbox_record (consumer, event_id) VALUES ($1, $2) ON CONFLICT DO NOTHING RETURNING event_id',
                [c.name, evt.eventId]);
              if (claimed.rows.length === 0) return; // already processed by this consumer
              await c.handle(q, evt);
            });
          } catch (e) {
            error = `${c.name}: ${(e as Error).message}`.slice(0, 1000);
          }
        }
        if (!error) {
          await this.db.query('UPDATE outbox_event SET published_at = now(), last_error = NULL WHERE event_id = $1', [evt.eventId]);
          published++;
        } else {
          const attempts = row.attempts + 1;
          const dead = attempts >= this.maxAttempts;
          const backoff = Math.min(this.baseBackoffMs * 2 ** (attempts - 1), 5 * 60_000);
          await this.db.query(
            `UPDATE outbox_event SET attempts = $2, last_error = $3,
               next_attempt_at = now() + ($4 || ' milliseconds')::interval,
               dead_lettered_at = CASE WHEN $5 THEN now() ELSE NULL END
             WHERE event_id = $1`, [evt.eventId, attempts, error, String(backoff), dead]);
          if (dead) deadLettered++; else failed++;
        }
      }
      if (due.length === 0 || published === publishedBefore) break;
     }
    } finally {
      this.running = false;
    }
    return { published, failed, deadLettered };
  }

  start(intervalMs = 1000): void {
    if (this.timer) return;
    this.timer = setInterval(() => { this.runOnce().catch(err => console.error('[outbox] relay error', err)); }, intervalMs);
    this.timer.unref();
  }

  stop(): void {
    if (this.timer) clearInterval(this.timer);
    this.timer = null;
  }
}

export async function outboxStatus(q: Queryable) {
  const r = (await q.query<any>(
    `SELECT count(*) FILTER (WHERE published_at IS NULL AND dead_lettered_at IS NULL)::int AS pending,
            count(*) FILTER (WHERE dead_lettered_at IS NOT NULL)::int AS dead_lettered,
            count(*) FILTER (WHERE published_at IS NULL AND dead_lettered_at IS NULL AND attempts > 0)::int AS retrying,
            COALESCE(EXTRACT(EPOCH FROM now() - min(recorded_at) FILTER (WHERE published_at IS NULL AND dead_lettered_at IS NULL)), 0)::float AS oldest_pending_seconds
       FROM outbox_event`)).rows[0];
  return { pending: r.pending, retrying: r.retrying, deadLettered: r.dead_lettered, oldestPendingSeconds: Math.round(r.oldest_pending_seconds) };
}
