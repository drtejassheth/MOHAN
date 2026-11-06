// Med1a — ED registration, triage, board, flow, checklists, disposition; Med1b — trauma & MTP.
import {
  CHECKLISTS, RESUSCITATION_RESPONSE, TRAUMA_RED_FLAGS, TRIAGE_AREA, TRIAGE_PROTOCOL, checklistItemIds, findChecklist,
  gcs as computeGcs, shockClass, suggestTriage, validateVitals, type GcsComponent,
} from '@mohan/shared';
import type { FastifyInstance } from 'fastify';
import { z } from 'zod';
import type { Deps } from '../app.js';
import { ApiError, badRequest, conflict } from '../lib/errors.js';
import { appendAudit, auditFromCtx, auditStandalone } from '../platform/audit.js';
import { requirePermission } from '../platform/authz.js';
import { idempotent, requireIdempotencyKey } from '../platform/idempotency.js';
import { emit } from '../platform/outbox.js';
import { insertTask } from './tasks.js';
import { assertOpen, assertVersion, contentStatus, isUuid, loadEpisode, nextSeq, plausibleTime } from './ed-common.js';

const num = (lo: number, hi: number) => z.number().min(lo).max(hi).nullable().optional();

const Register = z.object({
  known: z.boolean(),
  givenName: z.string().trim().min(1).max(80).optional(),
  familyName: z.string().trim().max(80).optional(),
  sexAdmin: z.enum(['male', 'female', 'other', 'unknown']),
  ageYears: z.number().min(0).max(129).nullable().optional(),
  ageIsEstimate: z.boolean().default(true),
  phone: z.string().trim().regex(/^[0-9+ -]{6,20}$/).optional(),
  arrivalAt: z.string().optional(),
  arrivalMode: z.enum(['walk_in', 'ambulance', 'police', 'referred', 'other']),
  presentation: z.enum(['medical', 'trauma', 'burn', 'cardiac_arrest']),
  complaint: z.string().trim().min(2).max(300),
  mlc: z.boolean().default(false),
  massCasualty: z.boolean().default(false),
}).strict();

const Triage = z.object({
  ageYears: z.number().min(0).max(129).nullable().optional(),
  vitals: z.object({ spo2: num(0, 100), sbp: num(0, 350), hr: num(0, 350), rr: num(0, 120), gcs: num(3, 15), temp: num(25, 45) }).strict(),
  redFlags: z.array(z.string().max(40)).max(20).default([]),
  needsObservation: z.boolean().nullable().default(null),
  finalCategory: z.enum(['RED', 'YELLOW', 'GREEN']),
  overrideReason: z.string().trim().min(5).max(500).optional(),
  observedAt: z.string().optional(),
}).strict();

const Move = z.object({
  expectedVersion: z.number().int().positive(),
  area: z.enum(['triage', 'red', 'yellow', 'green', 'resus', 'observation']).optional(),
  toTreatment: z.boolean().optional(),
  assignedDoctorId: z.string().uuid().nullable().optional(),
  reason: z.string().trim().max(300).optional(),
}).strict();

const Disposition = z.object({
  expectedVersion: z.number().int().positive(),
  disposition: z.enum(['admit', 'transfer_out', 'discharge', 'lama', 'absconded', 'death', 'to_ot']),
  note: z.string().trim().min(3).max(1000),
}).strict();

const ChecklistEntry = z.object({
  checklistCode: z.string().max(60), itemId: z.string().max(40),
  state: z.enum(['done', 'not_done', 'not_applicable']), note: z.string().trim().max(300).optional(),
}).strict();

const gcsPart = z.union([z.number().int().min(1).max(6), z.literal('NT')]);
const Trauma = z.object({
  mechanism: z.string().trim().min(3).max(300),
  injuryAt: z.string().nullable().optional(),
  injuryPlace: z.string().trim().max(200).optional(),
  occupational: z.boolean().default(false),
  gcs: z.object({ e: gcsPart, v: gcsPart, m: gcsPart, childUnder4: z.boolean().optional() }).strict(),
  shock: z.object({ estimatedLossPct: num(0, 100), baseDeficit: num(-40, 10), hr: num(0, 350) }).strict(),
  response: z.enum(['rapid', 'transient', 'none']).nullable().optional(),
  pathways: z.array(z.string().max(30)).max(10).default([]),
  notes: z.string().trim().max(2000).optional(),
}).strict();

const Reason = z.object({ reason: z.string().trim().min(5).max(500) }).strict();

const PATIENT_LABEL = `COALESCE(p.given_name || COALESCE(' ' || p.family_name, ''), p.alias)`;

export function registerEdRoutes(app: FastifyInstance, { db }: Deps) {
  // ---------------- Registration ----------------
  app.post('/v1/ed/episodes', async (req, reply) => {
    const ctx = req.ctx!;
    await requirePermission(db, ctx, 'Med1a:episode.register', { type: 'ed_episode' });
    const key = requireIdempotencyKey(req.headers['idempotency-key']);
    const p = Register.safeParse(req.body);
    if (!p.success) throw badRequest('Invalid registration', p.error.issues);
    const b = p.data;
    if (b.known && !b.givenName) throw badRequest('Given name is required for a known patient (use unknown-patient registration otherwise)');
    if (!b.known && (b.givenName || b.familyName)) throw badRequest('Unknown-patient registration must not carry a name');
    const arrivalAt = plausibleTime(b.arrivalAt, 'Arrival time') ?? new Date().toISOString();

    const res = await idempotent(db, ctx, key, 'ed.register', b, async q => {
      const fac = (await q.query<{ code: string }>('SELECT code FROM facility WHERE id = $1', [ctx.facilityId])).rows[0]!;
      const yy = arrivalAt.slice(2, 4);
      const uhid = `${fac.code}-${yy}-${String(await nextSeq(q, ctx.facilityId, 'uhid')).padStart(6, '0')}`;
      const alias = b.known ? null : `Unknown ${b.sexAdmin === 'unknown' ? 'person' : b.sexAdmin} ${String(await nextSeq(q, ctx.facilityId, 'unknown_alias')).padStart(4, '0')}`;
      const patient = (await q.query<{ id: string }>(
        `INSERT INTO patient (org_id, registered_facility_id, uhid, name_known, given_name, family_name, alias, sex_admin,
           age_estimate_years, age_is_estimate, phone, is_provisional, created_by)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,true,$12) RETURNING id`,
        [ctx.orgId, ctx.facilityId, uhid, b.known, b.givenName ?? null, b.familyName ?? null, alias, b.sexAdmin,
         b.ageYears ?? null, b.ageIsEstimate, b.phone ?? null, ctx.user.id])).rows[0]!;
      const episodeNo = `ED-${arrivalAt.slice(2, 4)}${arrivalAt.slice(5, 7)}-${String(await nextSeq(q, ctx.facilityId, 'ed_episode')).padStart(5, '0')}`;
      const ep = (await q.query<{ id: string }>(
        `INSERT INTO ed_episode (facility_id, patient_id, episode_no, arrival_at, arrival_mode, presentation, complaint, mlc, mass_casualty, created_by)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10) RETURNING id`,
        [ctx.facilityId, patient.id, episodeNo, arrivalAt, b.arrivalMode, b.presentation, b.complaint, b.mlc, b.massCasualty, ctx.user.id])).rows[0]!;
      await emit(q, ctx, { type: 'EdEpisodeOpened', aggregateType: 'ed_episode', aggregateId: ep.id, aggregateVersion: 1, originCode: 'Med1a',
        payload: { episodeId: ep.id, presentation: b.presentation } });
      if (b.mlc) await openMlcTask(q, ctx, ep.id, episodeNo);
      await appendAudit(q, auditFromCtx(ctx, { action: 'ed.register', outcome: 'success', resourceType: 'ed_episode', resourceId: ep.id,
        details: { patientId: patient.id, known: b.known } }));
      return { status: 201, body: { episodeId: ep.id, episodeNo, patientId: patient.id, uhid, alias } };
    });
    reply.header('idempotent-replayed', String(res.replayed));
    return reply.code(res.status).send(res.body);
  });

  // ---------------- Board ----------------
  app.get<{ Querystring: { include?: string } }>('/v1/ed/board', async req => {
    const ctx = req.ctx!;
    await requirePermission(db, ctx, 'Med1a:board.view', { type: 'ed_board' });
    const includeRecent = req.query.include === 'recent';
    const rows = (await db.query(
      `SELECT e.id, e.episode_no AS "episodeNo", e.arrival_at AS "arrivalAt", e.arrival_mode AS "arrivalMode", e.presentation, e.complaint,
              e.mlc, e.status, e.area, e.triage_category AS "triageCategory", e.triaged_at AS "triagedAt", e.version,
              e.disposition, e.departed_at AS "departedAt",
              p.uhid, ${PATIENT_LABEL} AS "patientLabel", p.name_known AS "nameKnown", p.is_provisional AS "provisional",
              p.age_estimate_years::float AS "ageYears", p.age_is_estimate AS "ageIsEstimate", p.sex_admin AS "sex",
              d.display_name AS "doctor",
              EXISTS (SELECT 1 FROM mtp_activation m WHERE m.episode_id = e.id AND m.deactivated_at IS NULL) AS "mtpActive",
              (SELECT c.id FROM code_session c WHERE c.episode_id = e.id AND c.status = 'active' LIMIT 1) AS "activeCodeId",
              (SELECT b.care_level FROM burn_assessment b WHERE b.episode_id = e.id ORDER BY b.recorded_at DESC LIMIT 1) AS "burnCareLevel",
              (SELECT count(*)::int FROM task t WHERE t.subject_type = 'ed_episode' AND t.subject_id = e.id AND t.status NOT IN ('completed','cancelled','compensated')) AS "openTasks"
         FROM ed_episode e JOIN patient p ON p.id = e.patient_id LEFT JOIN app_user d ON d.id = e.assigned_doctor_id
        WHERE e.facility_id = $1 AND (e.status <> 'departed' ${includeRecent ? "OR e.departed_at > now() - interval '24 hours'" : ''})
        ORDER BY (e.status = 'departed'), CASE e.triage_category WHEN 'RED' THEN 0 WHEN 'YELLOW' THEN 2 WHEN 'GREEN' THEN 3 ELSE 1 END, e.arrival_at`,
      [ctx.facilityId])).rows;
    return { episodes: rows, serverTime: new Date().toISOString() };
  });

  // ---------------- Episode detail ----------------
  app.get<{ Params: { id: string } }>('/v1/ed/episodes/:id', async req => {
    const ctx = req.ctx!;
    await requirePermission(db, ctx, 'Med1a:board.view', { type: 'ed_episode', id: req.params.id });
    const ep = await loadEpisode(db, ctx, req.params.id);
    const id = ep.id;
    const q1 = <T = any>(sql: string) => db.query<T>(sql, [id]).then(r => r.rows);
    const [episode] = await q1(`SELECT e.id, e.episode_no AS "episodeNo", e.arrival_at AS "arrivalAt", e.arrival_mode AS "arrivalMode",
        e.presentation, e.complaint, e.mlc, e.mass_casualty AS "massCasualty", e.status, e.area, e.triage_category AS "triageCategory",
        e.triaged_at AS "triagedAt", e.assigned_doctor_id AS "assignedDoctorId", d.display_name AS "doctor", e.disposition,
        e.disposition_note AS "dispositionNote", e.disposition_at AS "dispositionAt", e.departed_at AS "departedAt", e.version
      FROM ed_episode e LEFT JOIN app_user d ON d.id = e.assigned_doctor_id WHERE e.id = $1`);
    const [patient] = await q1(`SELECT p.id, p.uhid, ${PATIENT_LABEL} AS label, p.name_known AS "nameKnown", p.given_name AS "givenName",
        p.family_name AS "familyName", p.sex_admin AS sex, p.age_estimate_years::float AS "ageYears", p.age_is_estimate AS "ageIsEstimate",
        p.is_provisional AS provisional FROM patient p JOIN ed_episode e ON e.patient_id = p.id WHERE e.id = $1`);
    const triage = await q1(`SELECT t.id, t.inputs, t.suggested, t.suggestion_status AS "suggestionStatus", t.reasons, t.missing,
        t.final_category AS "finalCategory", t.override_reason AS "overrideReason", t.observed_at AS "observedAt", t.recorded_at AS "recordedAt",
        t.protocol_code AS "protocolCode", t.protocol_version AS "protocolVersion", u.display_name AS "assessedBy"
      FROM triage_assessment t JOIN app_user u ON u.id = t.assessed_by WHERE t.episode_id = $1 ORDER BY t.recorded_at DESC`);
    const movements = await q1(`SELECT m.field, m.from_value AS "from", m.to_value AS "to", m.reason, m.at, u.display_name AS actor
      FROM ed_movement m JOIN app_user u ON u.id = m.actor_id WHERE m.episode_id = $1 ORDER BY m.id`);
    const checklist = await q1(`SELECT DISTINCT ON (c.checklist_code, c.item_id) c.checklist_code AS "checklistCode", c.item_id AS "itemId",
        c.state, c.note, c.recorded_at AS "recordedAt", u.display_name AS "recordedBy"
      FROM checklist_entry c JOIN app_user u ON u.id = c.recorded_by WHERE c.episode_id = $1 ORDER BY c.checklist_code, c.item_id, c.id DESC`);
    const trauma = await q1(`SELECT t.id, t.mechanism, t.injury_at AS "injuryAt", t.injury_place AS "injuryPlace", t.occupational,
        t.gcs_e AS "gcsE", t.gcs_v AS "gcsV", t.gcs_m AS "gcsM", t.gcs_total AS "gcsTotal", t.shock_inputs AS "shockInputs",
        t.shock_class AS "shockClass", t.response, t.pathways, t.notes, t.recorded_at AS "recordedAt", u.display_name AS "recordedBy"
      FROM trauma_assessment t JOIN app_user u ON u.id = t.recorded_by WHERE t.episode_id = $1 ORDER BY t.recorded_at DESC`);
    const mtp = await q1(`SELECT m.id, m.reason, m.shock_class AS "shockClass", m.activated_at AS "activatedAt", a.display_name AS "activatedBy",
        m.deactivated_at AS "deactivatedAt", m.deactivation_reason AS "deactivationReason", m.task_id AS "taskId"
      FROM mtp_activation m JOIN app_user a ON a.id = m.activated_by WHERE m.episode_id = $1 ORDER BY m.activated_at DESC`);
    const burns = await q1(`SELECT b.id, b.injury_at AS "injuryAt", b.mechanism, b.age_years::float AS "ageYears", b.weight_kg::float AS "weightKg",
        b.method, b.age_band AS "ageBand", b.regions, b.palms, b.tbsa::float AS tbsa, b.tbsa_detail AS "tbsaDetail", b.flags,
        b.regular_dressing AS "regularDressing", b.care_level AS "careLevel", b.care_reasons AS "careReasons", b.recorded_at AS "recordedAt",
        u.display_name AS "recordedBy" FROM burn_assessment b JOIN app_user u ON u.id = b.recorded_by WHERE b.episode_id = $1 ORDER BY b.recorded_at DESC`);
    const fluidPlans = await q1(`SELECT f.id, f.assessment_id AS "assessmentId", f.protocol_code AS "protocolCode", f.protocol_version AS "protocolVersion",
        f.inputs, f.result, f.status, f.created_at AS "createdAt", c.display_name AS "createdBy", f.authorized_at AS "authorizedAt",
        a.display_name AS "authorizedBy", f.authorization_note AS "authorizationNote"
      FROM burn_fluid_plan f JOIN app_user c ON c.id = f.created_by LEFT JOIN app_user a ON a.id = f.authorized_by
      WHERE f.episode_id = $1 ORDER BY f.created_at DESC`);
    const fluids = await q1(`SELECT f.id, f.kind, f.fluid, f.volume_ml AS "volumeMl", f.started_at AS "startedAt", f.ended_at AS "endedAt",
        u.display_name AS "recordedBy", f.recorded_at AS "recordedAt", f.voided_at AS "voidedAt", f.void_reason AS "voidReason"
      FROM fluid_administration f JOIN app_user u ON u.id = f.recorded_by WHERE f.episode_id = $1 ORDER BY f.started_at`);
    const sepsis = await q1(`SELECT s.criteria, s.counted, s.suspected, s.notes, s.recorded_at AS "recordedAt", u.display_name AS "recordedBy"
      FROM burn_sepsis_screen s JOIN app_user u ON u.id = s.recorded_by WHERE s.episode_id = $1 ORDER BY s.recorded_at DESC`);
    const codes = await q1(`SELECT c.id, c.status, c.outcome, c.started_at AS "startedAt", c.ended_at AS "endedAt", c.location
      FROM code_session c WHERE c.episode_id = $1 ORDER BY c.started_at DESC`);
    const tasks = await q1(`SELECT t.id, t.origin_code AS "originCode", t.target_code AS "targetCode", t.title, t.priority, t.status,
        t.updated_at AS "updatedAt" FROM task t WHERE t.subject_type = 'ed_episode' AND t.subject_id = $1 ORDER BY t.created_at`);
    const content = (await db.query(`SELECT code, version, status FROM clinical_content_version`)).rows;
    await auditStandalone(db, auditFromCtx(ctx, { action: 'ed_episode.read', outcome: 'success', resourceType: 'ed_episode', resourceId: id }));
    return { episode, patient, triage, movements, checklist, trauma, mtp, burns, fluidPlans, fluids, sepsis, codes, tasks, content };
  });

  // ---------------- Triage ----------------
  app.post<{ Params: { id: string } }>('/v1/ed/episodes/:id/triage', async (req, reply) => {
    const ctx = req.ctx!;
    await requirePermission(db, ctx, 'Med1a:triage.record', { type: 'ed_episode', id: req.params.id });
    const p = Triage.safeParse(req.body);
    if (!p.success) throw badRequest('Invalid triage', p.error.issues);
    const b = p.data;
    const vErr = validateVitals(b.vitals);
    if (vErr.length) throw badRequest(vErr.join('; '));
    const known = new Set<string>(TRAUMA_RED_FLAGS.map(f => f.id));
    const unknownFlag = b.redFlags.find(f => !known.has(f));
    if (unknownFlag) throw badRequest(`Unknown red flag ${unknownFlag}`);
    const observedAt = plausibleTime(b.observedAt, 'Observation time') ?? new Date().toISOString();

    const out = await db.tx(async q => {
      const ep = await loadEpisode(q, ctx, req.params.id, true);
      assertOpen(ep);
      const presentation = ep.presentation === 'medical' || ep.presentation === 'cardiac_arrest' ? 'medical' : 'trauma';
      const age = b.ageYears ?? (ep.age_estimate_years != null ? Number(ep.age_estimate_years) : null);
      const s = suggestTriage({ presentation, ageYears: age, vitals: b.vitals, redFlags: b.redFlags, needsObservation: b.needsObservation });
      if (s.suggested && s.suggested !== b.finalCategory && !b.overrideReason) {
        throw new ApiError(422, 'override_reason_required', `Protocol suggests ${s.suggested}; a reason is required to assign ${b.finalCategory}`, { suggestion: s });
      }
      const t = (await q.query<{ id: string }>(
        `INSERT INTO triage_assessment (episode_id, protocol_code, protocol_version, inputs, suggested, suggestion_status, reasons, missing,
           final_category, override_reason, assessed_by, observed_at)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12) RETURNING id`,
        [ep.id, TRIAGE_PROTOCOL.code, TRIAGE_PROTOCOL.version, JSON.stringify({ ...b, presentation, ageYears: age }), s.suggested, s.status,
         s.reasons, s.missing, b.finalCategory, b.overrideReason ?? null, ctx.user.id, observedAt])).rows[0]!;
      const changes: [string, string | null, string][] = [];
      let status = ep.status;
      if (ep.status === 'waiting') { status = 'triaged'; changes.push(['status', 'waiting', 'triaged']); }
      let area = ep.area;
      const targetArea = TRIAGE_AREA[b.finalCategory];
      if (ep.area === 'triage' || ['red', 'yellow', 'green'].includes(ep.area)) {
        if (ep.area !== targetArea && ep.area !== 'resus') { changes.push(['area', ep.area, targetArea]); area = targetArea; }
      }
      await q.query(`UPDATE ed_episode SET triage_category = $2, triaged_at = COALESCE(triaged_at, $3), status = $4, area = $5, version = version + 1 WHERE id = $1`,
        [ep.id, b.finalCategory, observedAt, status, area]);
      for (const [field, from, to] of changes) {
        await q.query('INSERT INTO ed_movement (episode_id, field, from_value, to_value, reason, actor_id) VALUES ($1,$2,$3,$4,$5,$6)',
          [ep.id, field, from, to, `Triage ${b.finalCategory}`, ctx.user.id]);
      }
      if (ep.triage_category && ep.triage_category !== b.finalCategory) {
        await emit(q, ctx, { type: 'TriageCategoryChanged', aggregateType: 'ed_episode', aggregateId: ep.id, aggregateVersion: ep.version + 1,
          originCode: 'Med1a', payload: { from: ep.triage_category, to: b.finalCategory } });
      }
      await appendAudit(q, auditFromCtx(ctx, { action: 'ed.triage', outcome: 'success', resourceType: 'ed_episode', resourceId: ep.id,
        reason: b.overrideReason, details: { suggested: s.suggested, final: b.finalCategory } }));
      return { id: t.id, suggestion: s, finalCategory: b.finalCategory, contentStatus: await contentStatus(q, TRIAGE_PROTOCOL.code, TRIAGE_PROTOCOL.version) };
    });
    return reply.code(201).send(out);
  });

  /** Preview a triage suggestion without recording it (for live UI feedback). */
  app.post('/v1/ed/triage/preview', async req => {
    const ctx = req.ctx!;
    await requirePermission(db, ctx, 'Med1a:triage.record', { type: 'ed_triage' });
    const P = z.object({ presentation: z.enum(['medical', 'trauma']), ageYears: z.number().nullable().optional(), vitals: Triage.shape.vitals,
      redFlags: z.array(z.string().max(40)).max(20), needsObservation: z.boolean().nullable() }).strict();
    const p = P.safeParse(req.body);
    if (!p.success) throw badRequest('Invalid triage preview', p.error.issues);
    return suggestTriage(p.data);
  });

  // ---------------- Flow ----------------
  app.post<{ Params: { id: string } }>('/v1/ed/episodes/:id/move', async req => {
    const ctx = req.ctx!;
    await requirePermission(db, ctx, 'Med1a:episode.update', { type: 'ed_episode', id: req.params.id });
    const p = Move.safeParse(req.body);
    if (!p.success) throw badRequest('Invalid move', p.error.issues);
    const b = p.data;
    return db.tx(async q => {
      const ep = await loadEpisode(q, ctx, req.params.id, true);
      assertOpen(ep);
      assertVersion(ep, b.expectedVersion);
      const changes: [string, string | null, string | null][] = [];
      const cur = (await q.query<{ assigned_doctor_id: string | null }>('SELECT assigned_doctor_id FROM ed_episode WHERE id = $1', [ep.id])).rows[0]!;
      let area = ep.area, status = ep.status, doctor = cur.assigned_doctor_id;
      if (b.area && b.area !== ep.area) { changes.push(['area', ep.area, b.area]); area = b.area; }
      if (b.toTreatment) {
        if (!['waiting', 'triaged'].includes(ep.status)) throw new ApiError(422, 'invalid_transition', `Cannot start treatment from ${ep.status}`);
        if (ep.status === 'waiting' && !ep.triage_category && ep.presentation !== 'cardiac_arrest') {
          // Resuscitation never waits for triage paperwork, but the skip is recorded.
          if (!b.reason) throw badRequest('Reason required to start treatment before triage');
        }
        changes.push(['status', ep.status, 'in_treatment']); status = 'in_treatment';
      }
      if (b.assignedDoctorId !== undefined && b.assignedDoctorId !== doctor) {
        if (b.assignedDoctorId) {
          const ok = (await q.query(`SELECT 1 FROM user_role ur JOIN role_permission rp ON rp.role_code = ur.role_code
              WHERE ur.user_id = $1 AND ur.facility_id = $2 AND rp.permission_code = 'Med1a:disposition.record'`, [b.assignedDoctorId, ctx.facilityId])).rows.length;
          if (!ok) throw badRequest('Assigned clinician must hold ED doctor privileges at this facility');
        }
        changes.push(['doctor', doctor, b.assignedDoctorId]); doctor = b.assignedDoctorId;
      }
      if (!changes.length) throw badRequest('Nothing to change');
      await q.query('UPDATE ed_episode SET area = $2, status = $3, assigned_doctor_id = $4, version = version + 1 WHERE id = $1', [ep.id, area, status, doctor]);
      for (const [field, from, to] of changes) {
        await q.query('INSERT INTO ed_movement (episode_id, field, from_value, to_value, reason, actor_id) VALUES ($1,$2,$3,$4,$5,$6)',
          [ep.id, field, from, to, b.reason ?? null, ctx.user.id]);
      }
      await appendAudit(q, auditFromCtx(ctx, { action: 'ed.move', outcome: 'success', resourceType: 'ed_episode', resourceId: ep.id,
        reason: b.reason, details: Object.fromEntries(changes.map(([f, , t]) => [f, t])) }));
      return { version: ep.version + 1, area, status, assignedDoctorId: doctor };
    });
  });

  app.get('/v1/ed/clinicians', async req => {
    const ctx = req.ctx!;
    await requirePermission(db, ctx, 'Med1a:board.view', { type: 'ed_board' });
    const rows = (await db.query(`SELECT DISTINCT u.id, u.display_name AS name FROM app_user u JOIN user_role ur ON ur.user_id = u.id
        JOIN role_permission rp ON rp.role_code = ur.role_code
       WHERE ur.facility_id = $1 AND rp.permission_code = 'Med1a:disposition.record' AND u.status = 'active' ORDER BY name`, [ctx.facilityId])).rows;
    return { clinicians: rows };
  });

  app.post<{ Params: { id: string } }>('/v1/ed/episodes/:id/disposition', async req => {
    const ctx = req.ctx!;
    await requirePermission(db, ctx, 'Med1a:disposition.record', { type: 'ed_episode', id: req.params.id });
    const p = Disposition.safeParse(req.body);
    if (!p.success) throw badRequest('Invalid disposition', p.error.issues);
    const b = p.data;
    return db.tx(async q => {
      const ep = await loadEpisode(q, ctx, req.params.id, true);
      assertOpen(ep);
      assertVersion(ep, b.expectedVersion);
      if (ep.status === 'disposition_decided') throw conflict('already_decided', 'Disposition already recorded — revise via a new decision after review');
      const activeCode = (await q.query(`SELECT 1 FROM code_session WHERE episode_id = $1 AND status = 'active'`, [ep.id])).rows.length;
      if (activeCode && b.disposition !== 'death') throw conflict('code_active', 'End the active code before recording disposition');
      await q.query(`UPDATE ed_episode SET disposition = $2, disposition_note = $3, disposition_at = now(), status = 'disposition_decided', version = version + 1 WHERE id = $1`,
        [ep.id, b.disposition, b.note]);
      await q.query('INSERT INTO ed_movement (episode_id, field, from_value, to_value, reason, actor_id) VALUES ($1,$2,$3,$4,$5,$6)',
        [ep.id, 'disposition', null, b.disposition, b.note, ctx.user.id]);
      const subject = { type: 'ed_episode' as const, id: ep.id };
      if (b.disposition === 'admit') await insertTask(q, ctx, { originCode: 'Med1a', targetCode: 'Adm1a', priority: ep.triage_category === 'RED' ? 'urgent' : 'routine', title: `Admission & bed allocation — ${ep.episode_no}`, subject });
      if (b.disposition === 'to_ot') await insertTask(q, ctx, { originCode: 'Med1a', targetCode: 'Med3b', priority: 'urgent', title: `Emergency OT request — ${ep.episode_no}`, subject });
      if (b.disposition === 'death') await insertTask(q, ctx, { originCode: 'Med1a', targetCode: 'Adm1b', priority: 'urgent', title: `Death in ED — MCCD / registration / mortuary handover — ${ep.episode_no}`, subject });
      await emit(q, ctx, { type: 'EdDispositionDecided', aggregateType: 'ed_episode', aggregateId: ep.id, aggregateVersion: ep.version + 1, originCode: 'Med1a', payload: { disposition: b.disposition } });
      await appendAudit(q, auditFromCtx(ctx, { action: 'ed.disposition', outcome: 'success', resourceType: 'ed_episode', resourceId: ep.id, details: { disposition: b.disposition } }));
      return { version: ep.version + 1, status: 'disposition_decided' };
    });
  });

  /** Actual departure is a separate fact from the disposition decision; it triggers bay cleaning (Mnt3a). */
  app.post<{ Params: { id: string } }>('/v1/ed/episodes/:id/depart', async req => {
    const ctx = req.ctx!;
    await requirePermission(db, ctx, 'Med1a:episode.update', { type: 'ed_episode', id: req.params.id });
    const p = z.object({ expectedVersion: z.number().int().positive() }).strict().safeParse(req.body);
    if (!p.success) throw badRequest('Invalid departure', p.error.issues);
    return db.tx(async q => {
      const ep = await loadEpisode(q, ctx, req.params.id, true);
      assertVersion(ep, p.data.expectedVersion);
      if (ep.status !== 'disposition_decided') throw new ApiError(422, 'invalid_transition', 'Record a disposition before departure');
      await q.query(`UPDATE ed_episode SET status = 'departed', departed_at = now(), version = version + 1 WHERE id = $1`, [ep.id]);
      await q.query('INSERT INTO ed_movement (episode_id, field, from_value, to_value, actor_id) VALUES ($1,$2,$3,$4,$5)', [ep.id, 'status', ep.status, 'departed', ctx.user.id]);
      await insertTask(q, ctx, { originCode: 'Med1a', targetCode: 'Mnt3a', priority: ep.area === 'red' || ep.area === 'resus' ? 'urgent' : 'routine',
        title: `Clean ED ${ep.area} bay after departure (${ep.episode_no})`, subject: { type: 'ed_episode', id: ep.id } });
      await emit(q, ctx, { type: 'EdPatientDeparted', aggregateType: 'ed_episode', aggregateId: ep.id, aggregateVersion: ep.version + 1, originCode: 'Med1a', payload: { area: ep.area } });
      await appendAudit(q, auditFromCtx(ctx, { action: 'ed.depart', outcome: 'success', resourceType: 'ed_episode', resourceId: ep.id }));
      return { version: ep.version + 1, status: 'departed' };
    });
  });

  // ---------------- Checklists ----------------
  app.post<{ Params: { id: string } }>('/v1/ed/episodes/:id/checklist', async (req, reply) => {
    const ctx = req.ctx!;
    const p = ChecklistEntry.safeParse(req.body);
    if (!p.success) throw badRequest('Invalid checklist entry', p.error.issues);
    const b = p.data;
    const def = findChecklist(b.checklistCode);
    if (!def || !checklistItemIds(b.checklistCode).has(b.itemId)) throw badRequest('Unknown checklist or item');
    const perm = def.ownerCode === 'Med1b' ? 'Med1b:trauma.record' : def.ownerCode === 'Med1c' ? 'Med1c:burn.assess' : 'Med1a:episode.update';
    await requirePermission(db, ctx, perm, { type: 'ed_episode', id: req.params.id });
    await db.tx(async q => {
      const ep = await loadEpisode(q, ctx, req.params.id);
      assertOpen(ep);
      await q.query(`INSERT INTO checklist_entry (episode_id, checklist_code, checklist_version, item_id, state, note, recorded_by) VALUES ($1,$2,$3,$4,$5,$6,$7)`,
        [ep.id, def.code, def.version, b.itemId, b.state, b.note ?? null, ctx.user.id]);
      await appendAudit(q, auditFromCtx(ctx, { action: 'ed.checklist', outcome: 'success', resourceType: 'ed_episode', resourceId: ep.id, details: { checklist: def.code, item: b.itemId, state: b.state } }));
    });
    return reply.code(201).send({ ok: true });
  });

  // ---------------- MLC ----------------
  app.post<{ Params: { id: string } }>('/v1/ed/episodes/:id/mlc', async req => {
    const ctx = req.ctx!;
    await requirePermission(db, ctx, 'Med1a:episode.update', { type: 'ed_episode', id: req.params.id });
    const p = Reason.safeParse(req.body);
    if (!p.success) throw badRequest('A reason is required', p.error.issues);
    return db.tx(async q => {
      const ep = await loadEpisode(q, ctx, req.params.id, true);
      assertOpen(ep);
      if (ep.mlc) throw conflict('already_mlc', 'Already marked as a medico-legal case');
      await q.query('UPDATE ed_episode SET mlc = true, version = version + 1 WHERE id = $1', [ep.id]);
      await openMlcTask(q, ctx, ep.id, ep.episode_no);
      await appendAudit(q, auditFromCtx(ctx, { action: 'ed.mlc_flag', outcome: 'success', resourceType: 'ed_episode', resourceId: ep.id, reason: p.data.reason }));
      return { version: ep.version + 1, mlc: true };
    });
  });

  // ---------------- Med1b trauma ----------------
  app.post<{ Params: { id: string } }>('/v1/ed/episodes/:id/trauma', async (req, reply) => {
    const ctx = req.ctx!;
    await requirePermission(db, ctx, 'Med1b:trauma.record', { type: 'ed_episode', id: req.params.id });
    const p = Trauma.safeParse(req.body);
    if (!p.success) throw badRequest('Invalid trauma assessment', p.error.issues);
    const b = p.data;
    let g;
    try { g = computeGcs({ e: b.gcs.e as GcsComponent, v: b.gcs.v as GcsComponent, m: b.gcs.m as GcsComponent }); }
    catch (e) { throw badRequest((e as Error).message); }
    const s = shockClass(b.shock);
    const injuryAt = plausibleTime(b.injuryAt ?? null, 'Injury time');
    const out = await db.tx(async q => {
      const ep = await loadEpisode(q, ctx, req.params.id);
      assertOpen(ep);
      const row = (await q.query<{ id: string }>(
        `INSERT INTO trauma_assessment (episode_id, mechanism, injury_at, injury_place, occupational, gcs_e, gcs_v, gcs_m, gcs_total,
           shock_inputs, shock_class, response, pathways, notes, protocols, recorded_by)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16) RETURNING id`,
        [ep.id, b.mechanism, injuryAt, b.injuryPlace ?? null, b.occupational, String(b.gcs.e), String(b.gcs.v), String(b.gcs.m), g.total,
         JSON.stringify(b.shock), s.shockClass, b.response ?? null, b.pathways, b.notes ?? null,
         JSON.stringify({ gcs: 'score.gcs@1.0.0', shock: 'calc.hemorrhagic-shock-class@1.0.0' }), ctx.user.id])).rows[0]!;
      const mtpActive = (await q.query(`SELECT 1 FROM mtp_activation WHERE episode_id = $1 AND deactivated_at IS NULL`, [ep.id])).rows.length > 0;
      await appendAudit(q, auditFromCtx(ctx, { action: 'trauma.assess', outcome: 'success', resourceType: 'ed_episode', resourceId: ep.id }));
      return { id: row.id, gcs: g, shock: s, response: b.response ? RESUSCITATION_RESPONSE[b.response] : null, mtpSuggested: s.mtpIndicated && !mtpActive };
    });
    return reply.code(201).send(out);
  });

  app.post<{ Params: { id: string } }>('/v1/ed/episodes/:id/mtp/activate', async (req, reply) => {
    const ctx = req.ctx!;
    await requirePermission(db, ctx, 'Med1b:mtp.activate', { type: 'ed_episode', id: req.params.id });
    const p = Reason.safeParse(req.body);
    if (!p.success) throw badRequest('Activation reason required', p.error.issues);
    const out = await db.tx(async q => {
      const ep = await loadEpisode(q, ctx, req.params.id, true);
      assertOpen(ep);
      if ((await q.query(`SELECT 1 FROM mtp_activation WHERE episode_id = $1 AND deactivated_at IS NULL`, [ep.id])).rows.length) {
        throw conflict('mtp_already_active', 'Massive transfusion protocol is already active for this patient');
      }
      const lastShock = (await q.query<{ shock_class: number | null }>(`SELECT shock_class FROM trauma_assessment WHERE episode_id = $1 ORDER BY recorded_at DESC LIMIT 1`, [ep.id])).rows[0];
      const task = await insertTask(q, ctx, { originCode: 'Med1b', targetCode: 'Med4c', priority: 'emergency',
        title: `MASSIVE TRANSFUSION PROTOCOL ACTIVATED — ${ep.patient_label} (${ep.uhid}), ${ep.episode_no}, ED ${ep.area}`, subject: { type: 'ed_episode', id: ep.id } });
      const m = (await q.query<{ id: string; activated_at: Date }>(
        `INSERT INTO mtp_activation (episode_id, reason, shock_class, activated_by, task_id) VALUES ($1,$2,$3,$4,$5) RETURNING id, activated_at`,
        [ep.id, p.data.reason, lastShock?.shock_class ?? null, ctx.user.id, task.id])).rows[0]!;
      await emit(q, ctx, { type: 'MassiveTransfusionActivated', aggregateType: 'mtp_activation', aggregateId: m.id, aggregateVersion: 1, originCode: 'Med1b', targetCode: 'Med4c', payload: { mtpId: m.id, episodeId: ep.id } });
      await appendAudit(q, auditFromCtx(ctx, { action: 'mtp.activate', outcome: 'success', resourceType: 'ed_episode', resourceId: ep.id, reason: p.data.reason }));
      return { id: m.id, taskId: task.id, activatedAt: m.activated_at };
    });
    return reply.code(201).send(out);
  });

  app.post<{ Params: { id: string } }>('/v1/ed/episodes/:id/mtp/deactivate', async req => {
    const ctx = req.ctx!;
    await requirePermission(db, ctx, 'Med1b:mtp.activate', { type: 'ed_episode', id: req.params.id });
    const p = Reason.safeParse(req.body);
    if (!p.success) throw badRequest('Deactivation reason required', p.error.issues);
    return db.tx(async q => {
      const ep = await loadEpisode(q, ctx, req.params.id, true);
      const m = (await q.query<{ id: string }>(`SELECT id FROM mtp_activation WHERE episode_id = $1 AND deactivated_at IS NULL FOR UPDATE`, [ep.id])).rows[0];
      if (!m) throw conflict('mtp_not_active', 'No active massive transfusion protocol');
      await q.query(`UPDATE mtp_activation SET deactivated_at = now(), deactivated_by = $2, deactivation_reason = $3 WHERE id = $1`, [m.id, ctx.user.id, p.data.reason]);
      await insertTask(q, ctx, { originCode: 'Med1b', targetCode: 'Med4c', priority: 'urgent', title: `MTP DEACTIVATED — stop further MTP packs; reconcile issued units (${ep.episode_no})`, subject: { type: 'ed_episode', id: ep.id } });
      await appendAudit(q, auditFromCtx(ctx, { action: 'mtp.deactivate', outcome: 'success', resourceType: 'ed_episode', resourceId: ep.id, reason: p.data.reason }));
      return { id: m.id, deactivated: true };
    });
  });

  app.get('/v1/ed/reference', async req => {
    const ctx = req.ctx!;
    await requirePermission(db, ctx, 'Med1a:board.view', { type: 'ed_reference' });
    return { checklists: CHECKLISTS, redFlags: TRAUMA_RED_FLAGS };
  });
}

async function openMlcTask(q: any, ctx: any, episodeId: string, episodeNo: string) {
  // Creating the task does NOT mean police intimation is done — Adm1b completes it after documentation.
  await insertTask(q, ctx, { originCode: 'Med1a', targetCode: 'Adm1b', priority: 'urgent', title: `Medico-legal case review & police intimation — ${episodeNo}`, subject: { type: 'ed_episode', id: episodeId } });
}

export { isUuid };
