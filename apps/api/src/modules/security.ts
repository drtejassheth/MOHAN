// Adm3a (break-glass) + Adm3d (audit read/verify) + Med2a chart placeholder used to exercise access policy.
import { BREAK_GLASS_ELIGIBLE, BreakGlassRequest, BreakGlassReview, EVENT_TYPES } from '@mohan/shared';
import type { FastifyInstance } from 'fastify';
import { ApiError, badRequest, notFound } from '../lib/errors.js';
import { appendAudit, auditFromCtx, auditStandalone, verifyAuditChain } from '../platform/audit.js';
import { requirePermission } from '../platform/authz.js';
import { emit } from '../platform/outbox.js';
import type { Deps } from '../app.js';

export function registerSecurityRoutes(app: FastifyInstance, { db }: Deps) {
  // ---- Break-glass request (Adm3a) ----
  app.post('/v1/break-glass', async (req, reply) => {
    const ctx = req.ctx!;
    await requirePermission(db, ctx, 'Adm3a:breakglass.request', { type: 'break_glass' });
    const parsed = BreakGlassRequest.safeParse(req.body);
    if (!parsed.success) throw badRequest('Invalid break-glass request', parsed.error.issues);
    const { reason, patientRef, minutes } = parsed.data;
    const grant = await db.tx(async q => {
      const g = (await q.query<any>(
        `INSERT INTO break_glass_grant (user_id, facility_id, session_id, patient_ref, reason, permissions, expires_at)
         VALUES ($1,$2,$3,$4,$5,$6, now() + ($7 || ' minutes')::interval)
         RETURNING id, patient_ref AS "patientRef", permissions, granted_at AS "grantedAt", expires_at AS "expiresAt"`,
        [ctx.user.id, ctx.facilityId, ctx.sessionId, patientRef, reason, [...BREAK_GLASS_ELIGIBLE], String(minutes)])).rows[0];
      await emit(q, ctx, {
        type: EVENT_TYPES.BreakGlassActivated, aggregateType: 'break_glass', aggregateId: g.id, aggregateVersion: 1,
        originCode: 'Adm3a', targetCode: 'Adm3d', payload: { grantId: g.id },
      });
      await appendAudit(q, auditFromCtx(ctx, {
        action: 'breakglass.activate', outcome: 'success', resourceType: 'patient', resourceId: patientRef,
        reason, breakGlassId: g.id, details: { minutes, permissions: g.permissions },
      }));
      return g;
    });
    return reply.code(201).send(grant);
  });

  app.get('/v1/break-glass/reviews', async req => {
    const ctx = req.ctx!;
    await requirePermission(db, ctx, 'Adm3a:breakglass.review', { type: 'break_glass' });
    const rows = (await db.query(
      `SELECT g.id, u.display_name AS "user", g.patient_ref AS "patientRef", g.reason, g.granted_at AS "grantedAt",
              g.expires_at AS "expiresAt", g.review_outcome AS "reviewOutcome", g.reviewed_at AS "reviewedAt",
              (SELECT count(*)::int FROM audit_event a WHERE a.break_glass_id = g.id) AS "auditedActions"
         FROM break_glass_grant g JOIN app_user u ON u.id = g.user_id
        WHERE g.facility_id = $1 ORDER BY (g.review_outcome IS NULL) DESC, g.granted_at DESC LIMIT 200`, [ctx.facilityId])).rows;
    return { grants: rows };
  });

  app.post<{ Params: { id: string } }>('/v1/break-glass/:id/review', async req => {
    const ctx = req.ctx!;
    await requirePermission(db, ctx, 'Adm3a:breakglass.review', { type: 'break_glass', id: req.params.id });
    const parsed = BreakGlassReview.safeParse(req.body);
    if (!parsed.success) throw badRequest('Invalid review', parsed.error.issues);
    return db.tx(async q => {
      const g = (await q.query<any>('SELECT id, user_id, review_outcome FROM break_glass_grant WHERE id = $1 AND facility_id = $2 FOR UPDATE',
        [req.params.id, ctx.facilityId])).rows[0];
      if (!g) throw notFound('Break-glass grant');
      if (g.user_id === ctx.user.id) throw new ApiError(403, 'self_review', 'You cannot review your own break-glass access');
      if (g.review_outcome) throw new ApiError(409, 'already_reviewed', 'Already reviewed');
      await q.query('UPDATE break_glass_grant SET review_outcome = $2, review_note = $3, reviewed_by = $4, reviewed_at = now() WHERE id = $1',
        [g.id, parsed.data.outcome, parsed.data.note, ctx.user.id]);
      await appendAudit(q, auditFromCtx(ctx, { action: 'breakglass.review', outcome: 'success', resourceType: 'break_glass', resourceId: g.id,
        details: { outcome: parsed.data.outcome } }));
      return { id: g.id, reviewOutcome: parsed.data.outcome };
    });
  });

  // ---- Med2a chart (Phase 2 placeholder). Real chart content arrives with the Phase 2 clinical workspace. ----
  app.get<{ Params: { patientRef: string } }>('/v1/chart/:patientRef', async req => {
    const ctx = req.ctx!;
    const patientRef = req.params.patientRef;
    const d = await requirePermission(db, ctx, 'Med2a:chart.read', { type: 'patient', patientRef });
    await auditStandalone(db, auditFromCtx(ctx, {
      action: 'chart.read', outcome: 'success', resourceType: 'patient', resourceId: patientRef,
      breakGlassId: d.viaBreakGlass?.id, reason: d.viaBreakGlass ? 'break-glass' : undefined,
    }));
    return {
      patientRef,
      viaBreakGlass: Boolean(d.viaBreakGlass),
      breakGlassExpiresAt: d.viaBreakGlass?.expiresAt ?? null,
      status: 'not_implemented',
      note: 'Clinical chart (Med2a) is delivered in Phase 2. This endpoint exists to verify access policy and audit.',
    };
  });

  // ---- Audit (Adm3d) ----
  app.get<{ Querystring: { limit?: string; resourceId?: string; actorId?: string } }>('/v1/audit', async req => {
    const ctx = req.ctx!;
    await requirePermission(db, ctx, 'Adm3d:audit.read', { type: 'audit' });
    const limit = Math.min(Math.max(Number(req.query.limit) || 100, 1), 500);
    const params: unknown[] = [ctx.facilityId, limit];
    const where = ['(a.facility_id = $1 OR a.facility_id IS NULL)'];
    if (req.query.resourceId) { params.push(req.query.resourceId); where.push(`a.resource_id = $${params.length}`); }
    if (req.query.actorId) { params.push(req.query.actorId); where.push(`a.actor_id = $${params.length}`); }
    const rows = (await db.query(
      `SELECT a.id::text, a.occurred_at AS "occurredAt", a.actor_type AS "actorType", a.actor_id AS "actorId",
              u.display_name AS "actorName", a.actor_roles AS "actorRoles", a.action, a.resource_type AS "resourceType",
              a.resource_id AS "resourceId", a.outcome, a.reason, a.break_glass_id AS "breakGlassId",
              a.correlation_id AS "correlationId", a.details
         FROM audit_event a LEFT JOIN app_user u ON u.id::text = a.actor_id
        WHERE ${where.join(' AND ')} ORDER BY a.id DESC LIMIT $2`, params)).rows;
    // Reading the audit log is itself audited.
    await auditStandalone(db, auditFromCtx(ctx, { action: 'audit.read', outcome: 'success', resourceType: 'audit', details: { limit } }));
    return { events: rows };
  });

  app.get('/v1/audit/verify', async req => {
    const ctx = req.ctx!;
    await requirePermission(db, ctx, 'Adm3d:audit.read', { type: 'audit' });
    return verifyAuditChain(db);
  });
}
