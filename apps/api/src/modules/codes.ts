// Med1d — resuscitation (code) runner. One accountable scribe writes events; others view or take over
// with a reason. Events carry client-generated IDs (idempotent retries), a monotonic offset from code
// start, the derived wall-clock time, and entry mode (live vs back-entry with reason). Nothing is deleted:
// corrections void an event with a reason.
import { ARREST_DRUGS, ARREST_PROTOCOL, CODE_EVENT_KINDS, H_AND_T, RHYTHMS, arrestState } from '@mohan/shared';
import type { FastifyInstance } from 'fastify';
import { z } from 'zod';
import type { Deps } from '../app.js';
import type { Queryable } from '../db/db.js';
import { ApiError, badRequest, conflict, notFound } from '../lib/errors.js';
import { appendAudit, auditFromCtx } from '../platform/audit.js';
import { requirePermission } from '../platform/authz.js';
import type { RequestContext } from '../platform/context.js';
import { emit } from '../platform/outbox.js';
import { insertTask } from './tasks.js';
import { isUuid, loadEpisode } from './ed-common.js';

const PAEDS_PROTOCOL = { code: 'algo.pls.paediatric-arrest', version: '0.0.0' };

const EventIn = z.object({
  id: z.string().uuid(),
  kind: z.enum(CODE_EVENT_KINDS),
  tOffsetMs: z.number().int().min(0).max(24 * 3_600_000),
  data: z.record(z.string(), z.unknown()).default({}),
  entryMode: z.enum(['live', 'back_entry']).default('live'),
  entryNote: z.string().trim().min(3).max(300).optional(),
}).strict();

function validateEventData(e: z.infer<typeof EventIn>): string | null {
  const d = e.data;
  const str = (k: string, max = 120) => typeof d[k] === 'string' && (d[k] as string).trim().length > 0 && (d[k] as string).length <= max;
  switch (e.kind) {
    case 'rhythm_check': return RHYTHMS.some(r => r.id === d.rhythm) ? null : 'rhythm must be one of ' + RHYTHMS.map(r => r.id).join(', ');
    case 'shock': return typeof d.energyJ === 'number' && d.energyJ > 0 && d.energyJ <= 400 ? null : 'energyJ (1–400) required';
    case 'drug': return ARREST_DRUGS.some(x => x.id === d.drug) && str('dose', 60) ? null : 'drug and dose (text with units) required';
    case 'etco2': return typeof d.mmHg === 'number' && d.mmHg >= 0 && d.mmHg <= 150 ? null : 'mmHg (0–150) required';
    case 'airway': return str('device', 60) && typeof d.advanced === 'boolean' ? null : 'device and advanced (true/false) required';
    case 'access': return d.route === 'IV' || d.route === 'IO' ? null : 'route IV or IO required';
    case 'reversible_cause': return H_AND_T.includes(d.cause as any) ? null : 'cause must be one of the H\'s & T\'s';
    case 'note': return str('text', 500) ? null : 'text required';
    default: return null;
  }
}

async function loadSession(q: Queryable, ctx: RequestContext, id: string, lock = false) {
  if (!isUuid(id)) throw notFound('Code');
  const s = (await q.query<any>(`SELECT * FROM code_session WHERE id = $1 AND facility_id = $2 ${lock ? 'FOR UPDATE' : ''}`, [id, ctx.facilityId])).rows[0];
  if (!s) throw notFound('Code');
  return s;
}

export function registerCodeRoutes(app: FastifyInstance, { db }: Deps) {
  app.get('/v1/codes', async req => {
    const ctx = req.ctx!;
    await requirePermission(db, ctx, 'Med1d:code.run', { type: 'code_session' });
    const rows = (await db.query(
      `SELECT c.id, c.status, c.outcome, c.population, c.location, c.started_at AS "startedAt", c.ended_at AS "endedAt", c.episode_id AS "episodeId",
              p.uhid, COALESCE(p.given_name || COALESCE(' ' || p.family_name, ''), p.alias) AS "patientLabel", s.display_name AS scribe
         FROM code_session c JOIN patient p ON p.id = c.patient_id JOIN app_user s ON s.id = c.scribe_id
        WHERE c.facility_id = $1 AND (c.status = 'active' OR c.started_at > now() - interval '7 days') ORDER BY c.status, c.started_at DESC LIMIT 50`,
      [ctx.facilityId])).rows;
    return { codes: rows };
  });

  app.post('/v1/codes', async (req, reply) => {
    const ctx = req.ctx!;
    await requirePermission(db, ctx, 'Med1d:code.run', { type: 'code_session' });
    const p = z.object({
      episodeId: z.string().uuid(), population: z.enum(['adult', 'paediatric']), location: z.string().trim().min(2).max(80),
      startedAt: z.string().optional(),
    }).strict().safeParse(req.body);
    if (!p.success) throw badRequest('Invalid code start', p.error.issues);
    const b = p.data;
    const startedAt = b.startedAt ? new Date(Date.parse(b.startedAt)) : new Date();
    if (!Number.isFinite(startedAt.getTime()) || startedAt.getTime() > Date.now() + 60_000 || startedAt.getTime() < Date.now() - 6 * 3_600_000) {
      throw badRequest('Code start time must be within the last 6 hours');
    }
    const out = await db.tx(async q => {
      const ep = await loadEpisode(q, ctx, b.episodeId, true);
      if (ep.status === 'departed') throw new ApiError(409, 'episode_closed', 'Episode has ended');
      const proto = b.population === 'adult' ? ARREST_PROTOCOL : PAEDS_PROTOCOL;
      let s;
      try {
        s = (await q.query<{ id: string }>(
          `INSERT INTO code_session (facility_id, patient_id, episode_id, population, location, started_at, started_by, scribe_id, protocol_code, protocol_version)
           VALUES ($1,$2,$3,$4,$5,$6,$7,$7,$8,$9) RETURNING id`,
          [ctx.facilityId, ep.patient_id, ep.id, b.population, b.location, startedAt.toISOString(), ctx.user.id, proto.code, proto.version])).rows[0]!;
      } catch (e) {
        if ((e as { code?: string }).code === '23505') throw conflict('code_already_active', 'A code is already active for this patient — join it instead');
        throw e;
      }
      if (ep.status === 'waiting' || ep.status === 'triaged') {
        await q.query(`UPDATE ed_episode SET status = 'in_treatment', area = 'resus', version = version + 1 WHERE id = $1`, [ep.id]);
        await q.query('INSERT INTO ed_movement (episode_id, field, from_value, to_value, reason, actor_id) VALUES ($1,$2,$3,$4,$5,$6), ($1,$7,$8,$9,$5,$6)',
          [ep.id, 'status', ep.status, 'in_treatment', 'Code started', ctx.user.id, 'area', ep.area, 'resus']);
      } else if (ep.area !== 'resus') {
        await q.query(`UPDATE ed_episode SET area = 'resus', version = version + 1 WHERE id = $1`, [ep.id]);
        await q.query('INSERT INTO ed_movement (episode_id, field, from_value, to_value, reason, actor_id) VALUES ($1,$2,$3,$4,$5,$6)', [ep.id, 'area', ep.area, 'resus', 'Code started', ctx.user.id]);
      }
      await emit(q, ctx, { type: 'CodeStarted', aggregateType: 'code_session', aggregateId: s.id, aggregateVersion: 1, originCode: 'Med1d', payload: { codeId: s.id, population: b.population } });
      await appendAudit(q, auditFromCtx(ctx, { action: 'code.start', outcome: 'success', resourceType: 'code_session', resourceId: s.id, details: { episodeId: ep.id } }));
      return { id: s.id, startedAt: startedAt.toISOString() };
    });
    return reply.code(201).send(out);
  });

  app.get<{ Params: { id: string } }>('/v1/codes/:id', async req => {
    const ctx = req.ctx!;
    await requirePermission(db, ctx, 'Med1d:code.run', { type: 'code_session', id: req.params.id });
    const s = await loadSession(db, ctx, req.params.id);
    const patient = (await db.query(`SELECT p.uhid, COALESCE(p.given_name || COALESCE(' ' || p.family_name, ''), p.alias) AS label, p.sex_admin AS sex,
        p.age_estimate_years::float AS "ageYears", p.is_provisional AS provisional FROM patient p WHERE p.id = $1`, [s.patient_id])).rows[0];
    const events = (await db.query(`SELECT e.id, e.kind, e.data, e.t_offset_ms::float AS "tOffsetMs", e.occurred_at AS "occurredAt", e.entry_mode AS "entryMode",
        e.entry_note AS "entryNote", e.recorded_at AS "recordedAt", u.display_name AS "recordedBy", e.voided_at AS "voidedAt", e.void_reason AS "voidReason"
      FROM code_event e JOIN app_user u ON u.id = e.recorded_by WHERE e.session_id = $1 ORDER BY e.t_offset_ms, e.recorded_at`, [s.id])).rows;
    const scribe = (await db.query(`SELECT id, display_name AS name FROM app_user WHERE id = $1`, [s.scribe_id])).rows[0];
    const scribeChanges = (await db.query(`SELECT f.display_name AS "from", t.display_name AS "to", c.reason, c.at FROM code_scribe_change c
      JOIN app_user f ON f.id = c.from_user JOIN app_user t ON t.id = c.to_user WHERE c.session_id = $1 ORDER BY c.id`, [s.id])).rows;
    const debrief = (await db.query(`SELECT went_well AS "wentWell", to_improve AS "toImprove", actions, recorded_at AS "recordedAt" FROM code_debrief WHERE session_id = $1`, [s.id])).rows[0] ?? null;
    const contentStatus = (await db.query<{ status: string }>(`SELECT status FROM clinical_content_version WHERE code = $1 AND version = $2`, [s.protocol_code, s.protocol_version])).rows[0]?.status;
    const elapsedMs = (s.status === 'ended' ? new Date(s.ended_at).getTime() : Date.now()) - new Date(s.started_at).getTime();
    const state = arrestState(events.filter((e: any) => !e.voidedAt).map((e: any) => ({ kind: e.kind, tMs: e.tOffsetMs, data: e.data })), elapsedMs, s.population);
    return {
      session: { id: s.id, status: s.status, outcome: s.outcome, population: s.population, location: s.location, startedAt: s.started_at, endedAt: s.ended_at,
        episodeId: s.episode_id, team: s.team, version: s.version, protocol: `${s.protocol_code}@${s.protocol_version}`, contentStatus },
      patient, scribe, scribeChanges, events, debrief, serverState: state, serverTime: new Date().toISOString(), youAreScribe: s.scribe_id === ctx.user.id,
    };
  });

  app.post<{ Params: { id: string } }>('/v1/codes/:id/events', async req => {
    const ctx = req.ctx!;
    await requirePermission(db, ctx, 'Med1d:code.run', { type: 'code_session', id: req.params.id });
    const p = z.object({ events: z.array(EventIn).min(1).max(100) }).strict().safeParse(req.body);
    if (!p.success) throw badRequest('Invalid events', p.error.issues);
    for (const e of p.data.events) {
      const err = validateEventData(e);
      if (err) throw badRequest(`${e.kind}: ${err}`);
      if (e.entryMode === 'back_entry' && !e.entryNote) throw badRequest('Back-entered events need a note explaining the late entry');
    }
    return db.tx(async q => {
      const s = await loadSession(q, ctx, req.params.id, true);
      if (s.scribe_id !== ctx.user.id) throw conflict('not_scribe', 'Only the current scribe can document events — take over as scribe (with a reason) first');
      const accepted: string[] = [], duplicates: string[] = [];
      for (const e of p.data.events) {
        if (s.status === 'ended' && e.entryMode !== 'back_entry') throw conflict('code_ended', 'Code has ended — use back-entry with a reason for late documentation');
        const occurredAt = new Date(new Date(s.started_at).getTime() + e.tOffsetMs).toISOString();
        const ins = await q.query(
          `INSERT INTO code_event (id, session_id, kind, data, t_offset_ms, occurred_at, entry_mode, entry_note, recorded_by)
           VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9) ON CONFLICT (id) DO NOTHING RETURNING id`,
          [e.id, s.id, e.kind, JSON.stringify(e.data), e.tOffsetMs, occurredAt, e.entryMode, e.entryNote ?? null, ctx.user.id]);
        if (ins.rows.length) { accepted.push(e.id); continue; }
        const prev = (await q.query<{ session_id: string; kind: string; t_offset_ms: string }>('SELECT session_id, kind, t_offset_ms FROM code_event WHERE id = $1', [e.id])).rows[0]!;
        if (prev.session_id !== s.id || prev.kind !== e.kind || Number(prev.t_offset_ms) !== e.tOffsetMs) {
          throw conflict('event_id_reused', `Event id ${e.id} already used for a different event`);
        }
        duplicates.push(e.id);
      }
      if (accepted.length) {
        await appendAudit(q, auditFromCtx(ctx, { action: 'code.events', outcome: 'success', resourceType: 'code_session', resourceId: s.id, details: { accepted: accepted.length } }));
      }
      return { accepted, duplicates };
    });
  });

  app.post<{ Params: { id: string; eventId: string } }>('/v1/codes/:id/events/:eventId/void', async req => {
    const ctx = req.ctx!;
    await requirePermission(db, ctx, 'Med1d:code.run', { type: 'code_session', id: req.params.id });
    const p = z.object({ reason: z.string().trim().min(5).max(300) }).strict().safeParse(req.body);
    if (!p.success) throw badRequest('Reason required', p.error.issues);
    return db.tx(async q => {
      const s = await loadSession(q, ctx, req.params.id, true);
      if (s.scribe_id !== ctx.user.id) throw conflict('not_scribe', 'Only the current scribe can correct events');
      if (!isUuid(req.params.eventId)) throw notFound('Event');
      const r = await q.query(`UPDATE code_event SET voided_at = now(), voided_by = $3, void_reason = $4 WHERE id = $1 AND session_id = $2 AND voided_at IS NULL RETURNING id`,
        [req.params.eventId, s.id, ctx.user.id, p.data.reason]);
      if (!r.rows.length) throw notFound('Event (or already voided)');
      await appendAudit(q, auditFromCtx(ctx, { action: 'code.event_void', outcome: 'success', resourceType: 'code_session', resourceId: s.id, reason: p.data.reason, details: { eventId: req.params.eventId } }));
      return { voided: req.params.eventId };
    });
  });

  app.post<{ Params: { id: string } }>('/v1/codes/:id/scribe', async req => {
    const ctx = req.ctx!;
    await requirePermission(db, ctx, 'Med1d:code.run', { type: 'code_session', id: req.params.id });
    const p = z.object({ reason: z.string().trim().min(5).max(300) }).strict().safeParse(req.body);
    if (!p.success) throw badRequest('Reason required', p.error.issues);
    return db.tx(async q => {
      const s = await loadSession(q, ctx, req.params.id, true);
      if (s.scribe_id === ctx.user.id) throw conflict('already_scribe', 'You are already the scribe');
      await q.query('UPDATE code_session SET scribe_id = $2, version = version + 1 WHERE id = $1', [s.id, ctx.user.id]);
      await q.query('INSERT INTO code_scribe_change (session_id, from_user, to_user, reason) VALUES ($1,$2,$3,$4)', [s.id, s.scribe_id, ctx.user.id, p.data.reason]);
      await appendAudit(q, auditFromCtx(ctx, { action: 'code.scribe_takeover', outcome: 'success', resourceType: 'code_session', resourceId: s.id, reason: p.data.reason }));
      return { scribe: ctx.user.id };
    });
  });

  app.post<{ Params: { id: string } }>('/v1/codes/:id/team', async req => {
    const ctx = req.ctx!;
    await requirePermission(db, ctx, 'Med1d:code.run', { type: 'code_session', id: req.params.id });
    const p = z.object({ team: z.record(z.enum(['leader', 'compressions', 'airway', 'monitor_defib', 'iv_meds', 'timer_recorder']), z.string().trim().max(80)) }).strict().safeParse(req.body);
    if (!p.success) throw badRequest('Invalid team', p.error.issues);
    return db.tx(async q => {
      const s = await loadSession(q, ctx, req.params.id, true);
      if (s.scribe_id !== ctx.user.id) throw conflict('not_scribe', 'Only the scribe can update team roles');
      await q.query('UPDATE code_session SET team = $2, version = version + 1 WHERE id = $1', [s.id, JSON.stringify(p.data.team)]);
      return { team: p.data.team };
    });
  });

  app.post<{ Params: { id: string } }>('/v1/codes/:id/end', async req => {
    const ctx = req.ctx!;
    await requirePermission(db, ctx, 'Med1d:code.run', { type: 'code_session', id: req.params.id });
    const p = z.object({ outcome: z.enum(['rosc_sustained', 'death', 'transferred_ongoing', 'stopped_other']), expectedVersion: z.number().int().positive(), note: z.string().trim().max(500).optional() }).strict().safeParse(req.body);
    if (!p.success) throw badRequest('Invalid end', p.error.issues);
    return db.tx(async q => {
      const s = await loadSession(q, ctx, req.params.id, true);
      if (s.status === 'ended') throw conflict('code_ended', 'Code already ended');
      if (s.version !== p.data.expectedVersion) throw conflict('version_conflict', 'Code was updated — reload', { currentVersion: s.version });
      if (s.scribe_id !== ctx.user.id) throw conflict('not_scribe', 'Only the scribe can end the code');
      await q.query(`UPDATE code_session SET status = 'ended', outcome = $2, ended_at = now(), ended_by = $3, version = version + 1 WHERE id = $1`, [s.id, p.data.outcome, ctx.user.id]);
      await insertTask(q, ctx, { originCode: 'Med1d', targetCode: 'Edu2d', priority: 'routine', title: `Resuscitation debrief due — code ${s.id.slice(0, 8)} (${p.data.outcome})`, subject: { type: 'code_session', id: s.id } });
      await emit(q, ctx, { type: 'CodeEnded', aggregateType: 'code_session', aggregateId: s.id, aggregateVersion: s.version + 1, originCode: 'Med1d', payload: { outcome: p.data.outcome } });
      await appendAudit(q, auditFromCtx(ctx, { action: 'code.end', outcome: 'success', resourceType: 'code_session', resourceId: s.id, reason: p.data.note, details: { outcome: p.data.outcome } }));
      return { status: 'ended', outcome: p.data.outcome };
    });
  });

  app.post<{ Params: { id: string } }>('/v1/codes/:id/debrief', async (req, reply) => {
    const ctx = req.ctx!;
    await requirePermission(db, ctx, 'Med1d:code.run', { type: 'code_session', id: req.params.id });
    const p = z.object({ wentWell: z.string().trim().max(2000), toImprove: z.string().trim().max(2000), actions: z.string().trim().max(2000) }).strict().safeParse(req.body);
    if (!p.success) throw badRequest('Invalid debrief', p.error.issues);
    await db.tx(async q => {
      const s = await loadSession(q, ctx, req.params.id);
      if (s.status !== 'ended') throw conflict('code_active', 'Debrief after the code has ended');
      await q.query(`INSERT INTO code_debrief (session_id, went_well, to_improve, actions, recorded_by) VALUES ($1,$2,$3,$4,$5)
                     ON CONFLICT (session_id) DO UPDATE SET went_well = EXCLUDED.went_well, to_improve = EXCLUDED.to_improve, actions = EXCLUDED.actions, recorded_by = EXCLUDED.recorded_by, recorded_at = now()`,
        [s.id, p.data.wentWell, p.data.toImprove, p.data.actions, ctx.user.id]);
      await appendAudit(q, auditFromCtx(ctx, { action: 'code.debrief', outcome: 'success', resourceType: 'code_session', resourceId: s.id }));
    });
    return reply.code(201).send({ ok: true });
  });
}
