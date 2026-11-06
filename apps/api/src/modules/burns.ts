// Med1c — burn assessment, fluid estimate → clinician authorization → nursing administration, sepsis screen.
// Distinguishes: reference estimate (burn_fluid_plan 'estimate'), authorized order ('authorized'),
// administration record (fluid_administration) and measured response (urine output — Phase 3 observations).
import {
  BURN_FLAGS, BURN_SEPSIS_CRITERIA, FLUID_PROTOCOLS, LB_AGE_BANDS, burnCareLevel, burnFluids, burnSepsisScreen, computeTbsa,
  type FluidProtocolCode, type TbsaResult,
} from '@mohan/shared';
import type { FastifyInstance } from 'fastify';
import { z } from 'zod';
import type { Deps } from '../app.js';
import { ApiError, badRequest, conflict, notFound } from '../lib/errors.js';
import { appendAudit, auditFromCtx } from '../platform/audit.js';
import { requirePermission } from '../platform/authz.js';
import { emit } from '../platform/outbox.js';
import { assertOpen, contentStatus, isUuid, loadEpisode } from './ed-common.js';

const depth = z.enum(['superficial', 'superficial_partial', 'deep_partial', 'full_thickness']);
const Assessment = z.object({
  injuryAt: z.string().nullable().optional(),
  mechanism: z.enum(['flame', 'scald', 'contact', 'chemical', 'electrical', 'lightning', 'radiation', 'other']),
  ageYears: z.number().min(0).max(129).nullable().optional(),
  weightKg: z.number().min(0.5).max(350).nullable().optional(),
  method: z.enum(['rule_of_nines', 'lund_browder']),
  ageBand: z.enum(LB_AGE_BANDS).optional(),
  regions: z.array(z.object({ regionId: z.string().max(30), fraction: z.number(), depth }).strict()).max(60),
  palms: z.object({ count: z.number().min(0).max(100), depth }).strict().nullable().optional(),
  flags: z.array(z.string().max(40)).max(20).default([]),
  regularDressing: z.boolean(),
}).strict();

const FluidEstimate = z.object({
  assessmentId: z.string().uuid(),
  protocol: z.enum(FLUID_PROTOCOLS.map(p => p.code) as [FluidProtocolCode, ...FluidProtocolCode[]]),
  population: z.enum(['adult', 'paediatric']),
  weightKg: z.number().min(0.5).max(350).optional(),
  adultMaintenance: z.enum(['dns_2500_per_day', 'dns_50_per_kg_day']).optional(),
}).strict();

const Administration = z.object({
  kind: z.enum(['resuscitation', 'maintenance', 'bolus', 'other']),
  fluid: z.string().trim().min(2).max(60),
  volumeMl: z.number().int().min(1).max(10000),
  startedAt: z.string(),
  endedAt: z.string().nullable().optional(),
}).strict();

const ESTIMATE_MAX_AGE_MIN = 60;

export function registerBurnRoutes(app: FastifyInstance, { db }: Deps) {
  app.get('/v1/burns/reference', async req => {
    await requirePermission(db, req.ctx!, 'Med1a:board.view', { type: 'burn_reference' });
    return { flags: BURN_FLAGS, sepsisCriteria: BURN_SEPSIS_CRITERIA, fluidProtocols: FLUID_PROTOCOLS };
  });

  app.post<{ Params: { id: string } }>('/v1/ed/episodes/:id/burns', async (req, reply) => {
    const ctx = req.ctx!;
    await requirePermission(db, ctx, 'Med1c:burn.assess', { type: 'ed_episode', id: req.params.id });
    const p = Assessment.safeParse(req.body);
    if (!p.success) throw badRequest('Invalid burn assessment', p.error.issues);
    const b = p.data;
    const known = new Set<string>(BURN_FLAGS.map(f => f.id));
    const bad = b.flags.find(f => !known.has(f));
    if (bad) throw badRequest(`Unknown burn flag ${bad}`);
    if (b.injuryAt && Date.parse(b.injuryAt) > Date.now() + 5 * 60_000) throw badRequest('Time of burn cannot be in the future');
    const tbsa = computeTbsa({ method: b.method, ageBand: b.ageBand, regions: b.regions, palms: b.palms ?? null });
    if (tbsa.errors.length) throw new ApiError(422, 'tbsa_invalid', tbsa.errors.join('; '), { errors: tbsa.errors });
    const flags = [...new Set([...b.flags, ...(b.mechanism === 'chemical' ? ['chemical'] : []), ...(['electrical', 'lightning'].includes(b.mechanism) ? ['electrical'] : [])])];
    const care = burnCareLevel({ ageYears: b.ageYears ?? null, tbsa, flags, regularDressingAvailable: b.regularDressing });

    const out = await db.tx(async q => {
      const ep = await loadEpisode(q, ctx, req.params.id);
      assertOpen(ep);
      const row = (await q.query<{ id: string }>(
        `INSERT INTO burn_assessment (episode_id, injury_at, mechanism, age_years, weight_kg, method, age_band, regions, palms, tbsa, tbsa_detail,
           flags, regular_dressing, care_level, care_reasons, protocols, recorded_by)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17) RETURNING id`,
        [ep.id, b.injuryAt ?? null, b.mechanism, b.ageYears ?? null, b.weightKg ?? null, b.method, b.ageBand ?? null, JSON.stringify(b.regions),
         b.palms ? JSON.stringify(b.palms) : null, tbsa.tbsa, JSON.stringify(tbsa), flags, b.regularDressing, care.level, care.reasons,
         JSON.stringify({ tbsa: 'calc.burn-tbsa@1.0.0', care: 'rule.burn-care-level@1.0.0' }), ctx.user.id])).rows[0]!;
      // A new assessment makes earlier, not-yet-authorized estimates stale.
      await q.query(`UPDATE burn_fluid_plan SET status = 'superseded' WHERE episode_id = $1 AND status = 'estimate'`, [ep.id]);
      await emit(q, ctx, { type: 'BurnAssessmentRecorded', aggregateType: 'burn_assessment', aggregateId: row.id, aggregateVersion: 1, originCode: 'Med1c',
        payload: { episodeId: ep.id, assessmentId: row.id, careLevel: care.level } });
      await appendAudit(q, auditFromCtx(ctx, { action: 'burn.assess', outcome: 'success', resourceType: 'ed_episode', resourceId: ep.id, details: { tbsa: tbsa.tbsa, careLevel: care.level } }));
      return { id: row.id, tbsa, care, contentStatus: { tbsa: await contentStatus(q, 'calc.burn-tbsa', '1.0.0'), care: await contentStatus(q, 'rule.burn-care-level', '1.0.0') } };
    });
    return reply.code(201).send(out);
  });

  app.post<{ Params: { id: string } }>('/v1/ed/episodes/:id/burns/fluid-estimate', async (req, reply) => {
    const ctx = req.ctx!;
    await requirePermission(db, ctx, 'Med1c:burn.assess', { type: 'ed_episode', id: req.params.id });
    const p = FluidEstimate.safeParse(req.body);
    if (!p.success) throw badRequest('Invalid fluid estimate request', p.error.issues);
    const b = p.data;
    const def = FLUID_PROTOCOLS.find(x => x.code === b.protocol)!;
    const out = await db.tx(async q => {
      const ep = await loadEpisode(q, ctx, req.params.id);
      assertOpen(ep);
      const a = (await q.query<any>(`SELECT id, injury_at, weight_kg, tbsa_detail, mechanism, flags FROM burn_assessment WHERE id = $1 AND episode_id = $2`, [b.assessmentId, ep.id])).rows[0];
      if (!a) throw notFound('Burn assessment');
      const latest = (await q.query<{ id: string }>(`SELECT id FROM burn_assessment WHERE episode_id = $1 ORDER BY recorded_at DESC LIMIT 1`, [ep.id])).rows[0]!;
      if (latest.id !== a.id) throw conflict('assessment_superseded', 'A newer burn assessment exists — calculate from the latest assessment');
      const weightKg = b.weightKg ?? (a.weight_kg != null ? Number(a.weight_kg) : NaN);
      const injuryAt = a.injury_at ? new Date(a.injury_at).toISOString() : null;
      const prior = injuryAt
        ? Number((await q.query<{ s: string }>(`SELECT COALESCE(sum(volume_ml),0) AS s FROM fluid_administration WHERE episode_id = $1 AND voided_at IS NULL
             AND kind IN ('resuscitation','bolus') AND started_at >= $2`, [ep.id, injuryAt])).rows[0]!.s)
        : 0;
      const calculatedAt = new Date().toISOString();
      const inputs = { protocol: b.protocol, population: b.population, weightKg, tbsa: a.tbsa_detail as TbsaResult, injuryAt, calculatedAt,
        priorResuscitationMl: prior, electrical: (a.flags as string[]).includes('electrical'), adultMaintenance: b.adultMaintenance };
      const result = burnFluids(inputs);
      if (result.errors.length) throw new ApiError(422, 'calculation_invalid', result.errors.join('; '), { errors: result.errors });
      const plan = (await q.query<{ id: string }>(
        `INSERT INTO burn_fluid_plan (episode_id, assessment_id, protocol_code, protocol_version, inputs, result, created_by)
         VALUES ($1,$2,$3,$4,$5,$6,$7) RETURNING id`,
        [ep.id, a.id, def.code, def.version, JSON.stringify(inputs), JSON.stringify(result), ctx.user.id])).rows[0]!;
      await appendAudit(q, auditFromCtx(ctx, { action: 'burn.fluid_estimate', outcome: 'success', resourceType: 'burn_fluid_plan', resourceId: plan.id, details: { protocol: def.code } }));
      return { id: plan.id, status: 'estimate', inputs, result, contentStatus: await contentStatus(q, def.code, def.version) };
    });
    return reply.code(201).send(out);
  });

  app.post<{ Params: { planId: string } }>('/v1/burns/fluid-plans/:planId/authorize', async req => {
    const ctx = req.ctx!;
    await requirePermission(db, ctx, 'Med1c:fluid.authorize', { type: 'burn_fluid_plan', id: req.params.planId });
    const p = z.object({ note: z.string().trim().max(500).optional() }).strict().safeParse(req.body ?? {});
    if (!p.success) throw badRequest('Invalid authorization', p.error.issues);
    if (!isUuid(req.params.planId)) throw notFound('Fluid plan');
    return db.tx(async q => {
      const plan = (await q.query<any>(
        `SELECT f.*, e.facility_id, e.status AS episode_status FROM burn_fluid_plan f JOIN ed_episode e ON e.id = f.episode_id
          WHERE f.id = $1 AND e.facility_id = $2 FOR UPDATE OF f`, [req.params.planId, ctx.facilityId])).rows[0];
      if (!plan) throw notFound('Fluid plan');
      if (plan.episode_status === 'departed') throw new ApiError(409, 'episode_closed', 'Episode has ended');
      if (plan.status !== 'estimate') throw conflict('not_an_estimate', `Plan is ${plan.status}; only a current estimate can be authorized`);
      const status = await contentStatus(q, plan.protocol_code, plan.protocol_version);
      if (status !== 'approved') {
        throw new ApiError(409, 'protocol_not_approved', `${plan.protocol_code}@${plan.protocol_version} is ${status}. A clinical-governance approver must approve it (Edu3d) before it can become an order.`);
      }
      const ageMin = (Date.now() - new Date(plan.created_at).getTime()) / 60_000;
      if (ageMin > ESTIMATE_MAX_AGE_MIN) throw conflict('estimate_stale', `Estimate is ${Math.round(ageMin)} min old — recalculate with current time and fluids given`);
      if (!plan.result.indicated && !p.data.note) throw badRequest('Formula threshold not met — a clinical note is required to authorize');
      await q.query(`UPDATE burn_fluid_plan SET status = 'superseded' WHERE episode_id = $1 AND status = 'authorized'`, [plan.episode_id]);
      await q.query(`UPDATE burn_fluid_plan SET status = 'authorized', authorized_by = $2, authorized_at = now(), authorization_note = $3 WHERE id = $1`,
        [plan.id, ctx.user.id, p.data.note ?? null]);
      await emit(q, ctx, { type: 'ClinicalOrderAuthorized', aggregateType: 'burn_fluid_plan', aggregateId: plan.id, aggregateVersion: 2, originCode: 'Med1c',
        payload: { orderType: 'burn_fluid_plan', planId: plan.id, episodeId: plan.episode_id } });
      await appendAudit(q, auditFromCtx(ctx, { action: 'burn.fluid_authorize', outcome: 'success', resourceType: 'burn_fluid_plan', resourceId: plan.id,
        reason: p.data.note, details: { protocol: `${plan.protocol_code}@${plan.protocol_version}` } }));
      return { id: plan.id, status: 'authorized' };
    });
  });

  app.post<{ Params: { id: string } }>('/v1/ed/episodes/:id/fluids', async (req, reply) => {
    const ctx = req.ctx!;
    await requirePermission(db, ctx, 'Med1c:fluid.record', { type: 'ed_episode', id: req.params.id });
    const p = Administration.safeParse(req.body);
    if (!p.success) throw badRequest('Invalid fluid record', p.error.issues);
    const b = p.data;
    const started = Date.parse(b.startedAt);
    if (!Number.isFinite(started) || started > Date.now() + 5 * 60_000) throw badRequest('Start time is invalid or in the future');
    if (b.endedAt && Date.parse(b.endedAt) < started) throw badRequest('End time is before start time');
    const out = await db.tx(async q => {
      const ep = await loadEpisode(q, ctx, req.params.id);
      assertOpen(ep);
      const r = (await q.query<{ id: string }>(
        `INSERT INTO fluid_administration (episode_id, kind, fluid, volume_ml, started_at, ended_at, recorded_by) VALUES ($1,$2,$3,$4,$5,$6,$7) RETURNING id`,
        [ep.id, b.kind, b.fluid, b.volumeMl, new Date(started).toISOString(), b.endedAt ?? null, ctx.user.id])).rows[0]!;
      await appendAudit(q, auditFromCtx(ctx, { action: 'fluid.record', outcome: 'success', resourceType: 'ed_episode', resourceId: ep.id, details: { volumeMl: b.volumeMl, kind: b.kind } }));
      return { id: r.id };
    });
    return reply.code(201).send(out);
  });

  app.post<{ Params: { id: string } }>('/v1/fluids/:id/void', async req => {
    const ctx = req.ctx!;
    await requirePermission(db, ctx, 'Med1c:fluid.record', { type: 'fluid_administration', id: req.params.id });
    const p = z.object({ reason: z.string().trim().min(5).max(300) }).strict().safeParse(req.body);
    if (!p.success) throw badRequest('Reason required', p.error.issues);
    if (!isUuid(req.params.id)) throw notFound('Fluid record');
    return db.tx(async q => {
      const r = (await q.query<{ id: string; voided_at: Date | null }>(`SELECT f.id, f.voided_at FROM fluid_administration f JOIN ed_episode e ON e.id = f.episode_id
          WHERE f.id = $1 AND e.facility_id = $2 FOR UPDATE OF f`, [req.params.id, ctx.facilityId])).rows[0];
      if (!r) throw notFound('Fluid record');
      if (r.voided_at) throw conflict('already_voided', 'Already voided');
      await q.query('UPDATE fluid_administration SET voided_at = now(), voided_by = $2, void_reason = $3 WHERE id = $1', [r.id, ctx.user.id, p.data.reason]);
      await appendAudit(q, auditFromCtx(ctx, { action: 'fluid.void', outcome: 'success', resourceType: 'fluid_administration', resourceId: r.id, reason: p.data.reason }));
      return { id: r.id, voided: true };
    });
  });

  app.post<{ Params: { id: string } }>('/v1/ed/episodes/:id/burns/sepsis', async (req, reply) => {
    const ctx = req.ctx!;
    await requirePermission(db, ctx, 'Med1c:burn.assess', { type: 'ed_episode', id: req.params.id });
    const p = z.object({ criteria: z.array(z.string().max(20)).max(10) }).strict().safeParse(req.body);
    if (!p.success) throw badRequest('Invalid sepsis screen', p.error.issues);
    const out = await db.tx(async q => {
      const ep = await loadEpisode(q, ctx, req.params.id);
      assertOpen(ep);
      const inj = (await q.query<{ injury_at: Date | null }>(`SELECT injury_at FROM burn_assessment WHERE episode_id = $1 ORDER BY recorded_at DESC LIMIT 1`, [ep.id])).rows[0];
      const days = inj?.injury_at ? (Date.now() - new Date(inj.injury_at).getTime()) / 86_400_000 : null;
      const r = burnSepsisScreen(p.data.criteria, days);
      await q.query(`INSERT INTO burn_sepsis_screen (episode_id, criteria, counted, suspected, notes, recorded_by) VALUES ($1,$2,$3,$4,$5,$6)`,
        [ep.id, p.data.criteria, r.count, r.suspected, r.notes, ctx.user.id]);
      await appendAudit(q, auditFromCtx(ctx, { action: 'burn.sepsis_screen', outcome: 'success', resourceType: 'ed_episode', resourceId: ep.id, details: { suspected: r.suspected } }));
      return r;
    });
    return reply.code(201).send(out);
  });
}
