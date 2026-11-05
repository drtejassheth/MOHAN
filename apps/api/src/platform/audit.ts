// Adm3d — append-only, hash-chained audit trail.
// Business mutations write their audit row inside the same transaction (FLOW-01). Denials and
// reads are written in their own transaction. Content is minimal: references, not clinical text.
import type { Db, Queryable } from '../db/db.js';
import { sha256, stableStringify } from '../lib/crypto.js';
import type { RequestContext } from './context.js';

export interface AuditInput {
  action: string;
  outcome: 'success' | 'denied' | 'failure';
  resourceType?: string;
  resourceId?: string;
  reason?: string;
  breakGlassId?: string;
  details?: Record<string, unknown>;
  correlationId: string;
  source?: string;
  actor?: { type: 'user' | 'service' | 'anonymous'; id?: string; roles?: string[]; sessionId?: string };
  orgId?: string;
  facilityId?: string;
}

function canonical(prevHash: string, occurredAt: string, a: Required<Pick<AuditInput, 'action' | 'outcome' | 'correlationId'>> & Record<string, unknown>): string {
  return stableStringify({ prevHash, occurredAt, ...a });
}

function fieldsOf(e: AuditInput) {
  return {
    action: e.action,
    outcome: e.outcome,
    correlationId: e.correlationId,
    resourceType: e.resourceType ?? null,
    resourceId: e.resourceId ?? null,
    reason: e.reason ?? null,
    breakGlassId: e.breakGlassId ?? null,
    actorType: e.actor?.type ?? 'anonymous',
    actorId: e.actor?.id ?? null,
    actorRoles: e.actor?.roles ?? [],
    sessionId: e.actor?.sessionId ?? null,
    orgId: e.orgId ?? null,
    facilityId: e.facilityId ?? null,
    source: e.source ?? 'api',
    details: e.details ?? {},
  };
}

export async function appendAudit(q: Queryable, e: AuditInput): Promise<void> {
  // Row lock on the chain head serializes writers so the chain has no forks.
  const head = await q.query<{ last_hash: string }>('SELECT last_hash FROM audit_chain_head WHERE id = 1 FOR UPDATE');
  const prevHash = head.rows[0]!.last_hash;
  const occurredAt = new Date().toISOString();
  const f = fieldsOf(e);
  const hash = sha256(canonical(prevHash, occurredAt, f));
  const ins = await q.query<{ id: string }>(
    `INSERT INTO audit_event (occurred_at, org_id, facility_id, actor_type, actor_id, actor_roles, session_id, action,
       resource_type, resource_id, outcome, reason, break_glass_id, correlation_id, source, details, prev_hash, hash)
     VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18) RETURNING id`,
    [occurredAt, f.orgId, f.facilityId, f.actorType, f.actorId, f.actorRoles, f.sessionId, f.action,
     f.resourceType, f.resourceId, f.outcome, f.reason, f.breakGlassId, f.correlationId, f.source, JSON.stringify(f.details), prevHash, hash],
  );
  await q.query('UPDATE audit_chain_head SET last_id = $1, last_hash = $2 WHERE id = 1', [ins.rows[0]!.id, hash]);
}

export function auditFromCtx(ctx: RequestContext, e: Omit<AuditInput, 'actor' | 'correlationId' | 'orgId' | 'facilityId'>): AuditInput {
  return {
    ...e,
    correlationId: ctx.correlationId,
    orgId: ctx.orgId,
    facilityId: ctx.facilityId,
    actor: { type: 'user', id: ctx.user.id, roles: ctx.roles, sessionId: ctx.sessionId },
  };
}

/** Write an audit row in its own transaction (denials, reads). */
export async function auditStandalone(db: Db, e: AuditInput): Promise<void> {
  await db.tx(q => appendAudit(q, e));
}

export interface ChainVerification { ok: boolean; checked: number; firstBrokenId?: string; headMatches: boolean }

/** Recompute the hash chain. Detects edits made by anyone able to bypass the append-only triggers. */
export async function verifyAuditChain(q: Queryable): Promise<ChainVerification> {
  const rows = (await q.query<any>('SELECT * FROM audit_event ORDER BY id')).rows;
  let prev = 'GENESIS';
  for (const r of rows) {
    const f = {
      action: r.action, outcome: r.outcome, correlationId: r.correlation_id,
      resourceType: r.resource_type, resourceId: r.resource_id, reason: r.reason, breakGlassId: r.break_glass_id,
      actorType: r.actor_type, actorId: r.actor_id, actorRoles: r.actor_roles, sessionId: r.session_id,
      orgId: r.org_id, facilityId: r.facility_id, source: r.source, details: r.details,
    };
    const occurredAt = new Date(r.occurred_at).toISOString();
    if (r.prev_hash !== prev || sha256(canonical(prev, occurredAt, f)) !== r.hash) {
      return { ok: false, checked: rows.length, firstBrokenId: String(r.id), headMatches: false };
    }
    prev = r.hash;
  }
  const head = (await q.query<{ last_hash: string }>('SELECT last_hash FROM audit_chain_head WHERE id = 1')).rows[0]!;
  return { ok: head.last_hash === prev, checked: rows.length, headMatches: head.last_hash === prev };
}
