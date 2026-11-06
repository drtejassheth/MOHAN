// Edu3d — clinical protocol registry: read and approve/retire versions.
import { CHECKLISTS, CONTENT, SOURCE_DOCS } from '@mohan/shared';
import type { FastifyInstance } from 'fastify';
import { z } from 'zod';
import type { Deps } from '../app.js';
import { badRequest, conflict, notFound } from '../lib/errors.js';
import { appendAudit, auditFromCtx } from '../platform/audit.js';
import { requirePermission } from '../platform/authz.js';
import { emit } from '../platform/outbox.js';

// The Indian STG and the Nepal STP disagree on burn fluid coefficients; only one family may be approved.
const STG_FLUID = ['calc.burn-fluid.stg-in.modified-brooke', 'calc.burn-fluid.stg-in.modified-parkland', 'calc.burn-fluid.stg-in.paediatric'];
const NP_FLUID = ['calc.burn-fluid.np-stp.atls10'];

export function registerContentRoutes(app: FastifyInstance, { db }: Deps) {
  app.get('/v1/content', async req => {
    const ctx = req.ctx!;
    await requirePermission(db, ctx, 'Edu3d:content.read', { type: 'clinical_content' });
    const rows = (await db.query<any>(`SELECT c.code, c.version, c.status, c.approved_at AS "approvedAt", u.display_name AS "approvedBy",
        c.approval_note AS "approvalNote", c.review_due AS "reviewDue", c.effective_from AS "effectiveFrom"
      FROM clinical_content_version c LEFT JOIN app_user u ON u.id = c.approved_by`)).rows;
    const state = new Map(rows.map(r => [`${r.code}@${r.version}`, r]));
    const defs = [
      ...CONTENT,
      ...CHECKLISTS.filter(c => !CONTENT.some(d => d.code === c.code)).map(c => ({ code: c.code, version: c.version, title: c.title, ownerCode: c.ownerCode, kind: 'checklist', output: 'reference', population: '', sources: [], summary: `${c.sections.reduce((n, s) => n + s.items.length, 0)} documented items` })),
    ];
    return {
      sources: SOURCE_DOCS,
      items: defs.map(d => ({ ...d, ...(state.get(`${d.code}@${d.version}`) ?? { status: 'unregistered' }) })),
    };
  });

  app.post<{ Params: { code: string; version: string } }>('/v1/content/:code/:version/approve', async req => {
    const ctx = req.ctx!;
    await requirePermission(db, ctx, 'Edu3d:content.approve', { type: 'clinical_content', id: `${req.params.code}@${req.params.version}` });
    const p = z.object({ note: z.string().trim().min(10).max(1000), reviewDue: z.string().regex(/^\d{4}-\d{2}-\d{2}$/) }).strict().safeParse(req.body);
    if (!p.success) throw badRequest('Approval note (min 10 chars) and review date are required', p.error.issues);
    if (Date.parse(p.data.reviewDue) <= Date.now()) throw badRequest('Review date must be in the future');
    const { code, version } = req.params;
    return db.tx(async q => {
      const row = (await q.query<{ status: string }>('SELECT status FROM clinical_content_version WHERE code = $1 AND version = $2 FOR UPDATE', [code, version])).rows[0];
      if (!row) throw notFound('Content version');
      if (row.status !== 'in_review') throw conflict('not_in_review', `Only versions in review can be approved (this one is ${row.status})`);
      const clash = STG_FLUID.includes(code) ? NP_FLUID : NP_FLUID.includes(code) ? STG_FLUID : [];
      if (clash.length) {
        const approved = (await q.query<{ code: string }>(`SELECT code FROM clinical_content_version WHERE code = ANY($1) AND status = 'approved'`, [clash])).rows;
        if (approved.length) throw conflict('conflicting_protocol_approved', `Conflicting burn-fluid protocol already approved: ${approved.map(a => a.code).join(', ')}. Retire it first.`);
      }
      await q.query(`UPDATE clinical_content_version SET status = 'approved', approved_by = $3, approved_at = now(), approval_note = $4, review_due = $5, effective_from = now()
                     WHERE code = $1 AND version = $2`, [code, version, ctx.user.id, p.data.note, p.data.reviewDue]);
      await emit(q, ctx, { type: 'ClinicalContentApproved', aggregateType: 'clinical_content', aggregateId: `${code}@${version}`, aggregateVersion: 1, originCode: 'Edu3d', payload: { code, version } });
      await appendAudit(q, auditFromCtx(ctx, { action: 'content.approve', outcome: 'success', resourceType: 'clinical_content', resourceId: `${code}@${version}`, reason: p.data.note }));
      return { code, version, status: 'approved' };
    });
  });

  app.post<{ Params: { code: string; version: string } }>('/v1/content/:code/:version/retire', async req => {
    const ctx = req.ctx!;
    await requirePermission(db, ctx, 'Edu3d:content.approve', { type: 'clinical_content', id: `${req.params.code}@${req.params.version}` });
    const p = z.object({ note: z.string().trim().min(10).max(1000) }).strict().safeParse(req.body);
    if (!p.success) throw badRequest('Retirement note required', p.error.issues);
    const { code, version } = req.params;
    return db.tx(async q => {
      const r = await q.query(`UPDATE clinical_content_version SET status = 'retired', approval_note = $3 WHERE code = $1 AND version = $2 AND status IN ('in_review','approved') RETURNING code`, [code, version, p.data.note]);
      if (!r.rows.length) throw notFound('Active content version');
      await appendAudit(q, auditFromCtx(ctx, { action: 'content.retire', outcome: 'success', resourceType: 'clinical_content', resourceId: `${code}@${version}`, reason: p.data.note }));
      return { code, version, status: 'retired' };
    });
  });
}
