// Medical ring Med1a–d + Edu3d governance: end-to-end API behaviour against in-memory PostgreSQL.
import { randomUUID } from 'node:crypto';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';
import { createEnv, idem, type TestEnv } from './helpers.js';

let env: TestEnv;
const tok: Record<string, string> = {};
beforeAll(async () => {
  env = await createEnv();
  for (const u of ['dr.demo', 'dr2.demo', 'nurse.demo', 'front.demo', 'hk.demo', 'cmo.demo', 'bb.demo', 'mrd.demo']) tok[u] = await env.login(u);
});
afterAll(async () => { await env.close(); });

const stable = { spo2: 98, sbp: 124, hr: 88, rr: 18, gcs: 15 };
async function register(body: Record<string, unknown> = {}, who = 'nurse.demo') {
  const r = await env.call(tok[who]!, 'POST', '/v1/ed/episodes', {
    known: false, sexAdmin: 'male', ageYears: 35, arrivalMode: 'ambulance', presentation: 'trauma', complaint: 'Road traffic injury', ...body,
  }, idem());
  expect(r.status, JSON.stringify(r.body)).toBe(201);
  return r.body as { episodeId: string; episodeNo: string; uhid: string; alias: string | null };
}
const detail = async (id: string, who = 'dr.demo') => (await env.call(tok[who]!, 'GET', `/v1/ed/episodes/${id}`)).body;
const tasksFor = async (who: string, code: string) => (await env.call(tok[who]!, 'GET', `/v1/tasks?targetCode=${code}`)).body.tasks as any[];

describe('Med1a registration', () => {
  it('registers an unknown patient with an alias, UHID and provisional identity; replay is idempotent', async () => {
    const key = idem();
    const body = { known: false, sexAdmin: 'female', ageYears: 40, arrivalMode: 'police', presentation: 'medical', complaint: 'Found unresponsive' };
    const a = await env.call(tok['front.demo']!, 'POST', '/v1/ed/episodes', body, key);
    const b = await env.call(tok['front.demo']!, 'POST', '/v1/ed/episodes', body, key);
    expect(a.status).toBe(201);
    expect(a.body.alias).toMatch(/^Unknown female \d{4}$/);
    expect(a.body.uhid).toMatch(/^FAC-01-\d{2}-\d{6}$/);
    expect(b.body.episodeId).toBe(a.body.episodeId);
    const d = await detail(a.body.episodeId);
    expect(d.patient).toMatchObject({ nameKnown: false, provisional: true, label: a.body.alias });
    expect(d.episode.status).toBe('waiting');
  });
  it('requires a name for known patients and forbids one for unknown; housekeeping cannot register', async () => {
    expect((await env.call(tok['nurse.demo']!, 'POST', '/v1/ed/episodes', { known: true, sexAdmin: 'male', arrivalMode: 'walk_in', presentation: 'medical', complaint: 'Chest pain' }, idem())).status).toBe(400);
    expect((await env.call(tok['nurse.demo']!, 'POST', '/v1/ed/episodes', { known: false, givenName: 'X', sexAdmin: 'male', arrivalMode: 'walk_in', presentation: 'medical', complaint: 'Chest pain' }, idem())).status).toBe(400);
    expect((await env.call(tok['hk.demo']!, 'POST', '/v1/ed/episodes', { known: false, sexAdmin: 'male', arrivalMode: 'walk_in', presentation: 'medical', complaint: 'x pain' }, idem())).status).toBe(403);
  });
  it('MLC registration opens an Adm1b task that is NOT marked complete', async () => {
    const ep = await register({ mlc: true });
    await env.relay.runOnce();
    const t = (await tasksFor('mrd.demo', 'Adm1b')).find(x => x.title.includes(ep.episodeNo));
    expect(t).toMatchObject({ status: 'requested', priority: 'urgent' });
  });
});

describe('Med1a triage & flow', () => {
  it('suggests RED from vitals, requires a reason to under-triage, and moves the patient to the red area', async () => {
    const ep = await register();
    const under = await env.call(tok['nurse.demo']!, 'POST', `/v1/ed/episodes/${ep.episodeId}/triage`, { vitals: { ...stable, sbp: 82 }, redFlags: [], needsObservation: false, finalCategory: 'YELLOW' });
    expect(under.status).toBe(422);
    expect(under.body.error.code).toBe('override_reason_required');
    const ok = await env.call(tok['nurse.demo']!, 'POST', `/v1/ed/episodes/${ep.episodeId}/triage`, { vitals: { ...stable, sbp: 82 }, redFlags: ['pelvic_fracture'], needsObservation: false, finalCategory: 'RED' });
    expect(ok.status).toBe(201);
    expect(ok.body.suggestion.reasons).toEqual(expect.arrayContaining(['SBP 82 mmHg (<90)', 'Pelvic fracture']));
    expect(ok.body.contentStatus).toBe('in_review');
    const d = await detail(ep.episodeId);
    expect(d.episode).toMatchObject({ status: 'triaged', area: 'red', triageCategory: 'RED' });
    expect(d.movements.map((m: any) => `${m.field}:${m.to}`)).toEqual(['status:triaged', 'area:red']);
  });
  it('does not auto-assign YELLOW/GREEN to medical patients, records missing vitals, and keeps reassessment history', async () => {
    const ep = await register({ presentation: 'medical', complaint: 'Abdominal pain' });
    const r1 = await env.call(tok['nurse.demo']!, 'POST', `/v1/ed/episodes/${ep.episodeId}/triage`, { vitals: { spo2: 97, hr: 90 }, redFlags: [], needsObservation: null, finalCategory: 'YELLOW' });
    expect(r1.body.suggestion).toMatchObject({ suggested: null, status: 'incomplete' });
    expect(r1.body.suggestion.missing).toEqual(['Systolic BP', 'Respiratory rate', 'GCS']);
    await env.call(tok['nurse.demo']!, 'POST', `/v1/ed/episodes/${ep.episodeId}/triage`, { vitals: { ...stable, hr: 128 }, redFlags: [], needsObservation: null, finalCategory: 'RED' });
    const d = await detail(ep.episodeId);
    expect(d.triage.map((t: any) => t.finalCategory)).toEqual(['RED', 'YELLOW']);
    expect(d.episode.area).toBe('red');
  });
  it('front office cannot triage; board lists RED before others', async () => {
    const ep = await register();
    expect((await env.call(tok['front.demo']!, 'POST', `/v1/ed/episodes/${ep.episodeId}/triage`, { vitals: stable, redFlags: [], needsObservation: false, finalCategory: 'GREEN' })).status).toBe(403);
    const board = (await env.call(tok['front.demo']!, 'GET', '/v1/ed/board')).body.episodes;
    const firstNonRed = board.findIndex((e: any) => e.triageCategory !== 'RED');
    expect(board.slice(firstNonRed).some((e: any) => e.triageCategory === 'RED')).toBe(false);
  });
  it('enforces optimistic versioning and only assigns ED doctors', async () => {
    const ep = await register();
    const d = await detail(ep.episodeId);
    const hk = (await env.db.query<{ id: string }>(`SELECT id FROM app_user WHERE username = 'hk.demo'`)).rows[0]!.id;
    expect((await env.call(tok['nurse.demo']!, 'POST', `/v1/ed/episodes/${ep.episodeId}/move`, { expectedVersion: d.episode.version, assignedDoctorId: hk })).status).toBe(400);
    const docs = (await env.call(tok['nurse.demo']!, 'GET', '/v1/ed/clinicians')).body.clinicians;
    const ok = await env.call(tok['nurse.demo']!, 'POST', `/v1/ed/episodes/${ep.episodeId}/move`, { expectedVersion: d.episode.version, assignedDoctorId: docs[0].id, area: 'yellow' });
    expect(ok.status).toBe(200);
    const stale = await env.call(tok['nurse.demo']!, 'POST', `/v1/ed/episodes/${ep.episodeId}/move`, { expectedVersion: d.episode.version, area: 'green' });
    expect(stale.status).toBe(409);
  });
  it('records checklist items with author and rejects unknown items', async () => {
    const ep = await register();
    expect((await env.call(tok['nurse.demo']!, 'POST', `/v1/ed/episodes/${ep.episodeId}/checklist`, { checklistCode: 'checklist.xabcde-trauma', itemId: 'x_tourniquet', state: 'done' })).status).toBe(201);
    expect((await env.call(tok['nurse.demo']!, 'POST', `/v1/ed/episodes/${ep.episodeId}/checklist`, { checklistCode: 'checklist.xabcde-trauma', itemId: 'nope', state: 'done' })).status).toBe(400);
    const d = await detail(ep.episodeId);
    expect(d.checklist[0]).toMatchObject({ itemId: 'x_tourniquet', state: 'done', recordedBy: 'Demo Staff Nurse' });
  });
});

describe('Med1b trauma & MTP', () => {
  it('computes GCS/shock, suggests MTP, and only doctors activate; activation routes an emergency task to the blood bank', async () => {
    const ep = await register();
    const t = await env.call(tok['nurse.demo']!, 'POST', `/v1/ed/episodes/${ep.episodeId}/trauma`, {
      mechanism: 'Motorcycle vs truck', gcs: { e: 2, v: 'NT', m: 5 }, shock: { baseDeficit: -9, hr: 132 }, response: 'transient', pathways: ['abdomen_pelvis'],
    });
    expect(t.status).toBe(201);
    expect(t.body.gcs).toMatchObject({ total: null });
    expect(t.body.shock).toMatchObject({ shockClass: 3, mtpIndicated: true });
    expect(t.body.mtpSuggested).toBe(true);
    expect((await env.call(tok['nurse.demo']!, 'POST', `/v1/ed/episodes/${ep.episodeId}/mtp/activate`, { reason: 'Class III shock' })).status).toBe(403);
    const a = await env.call(tok['dr.demo']!, 'POST', `/v1/ed/episodes/${ep.episodeId}/mtp/activate`, { reason: 'Class III shock, transient responder' });
    expect(a.status).toBe(201);
    expect((await env.call(tok['dr.demo']!, 'POST', `/v1/ed/episodes/${ep.episodeId}/mtp/activate`, { reason: 'again please' })).status).toBe(409);
    const bbTask = (await tasksFor('bb.demo', 'Med4c')).find(x => x.id === a.body.taskId);
    expect(bbTask).toMatchObject({ priority: 'emergency', status: 'requested' });
    expect((await env.call(tok['dr.demo']!, 'POST', `/v1/ed/episodes/${ep.episodeId}/mtp/deactivate`, { reason: 'Haemorrhage controlled in OT' })).status).toBe(200);
    expect((await detail(ep.episodeId)).mtp[0].deactivationReason).toBe('Haemorrhage controlled in OT');
  });
});

describe('Med1c burns', () => {
  const regions = [
    { regionId: 'trunk_ant', fraction: 1, depth: 'deep_partial' },
    { regionId: 'r_arm_ant', fraction: 1, depth: 'superficial_partial' },
    { regionId: 'l_arm_ant', fraction: 1, depth: 'superficial' },
  ];
  it('rejects double-counted regions and computes TBSA, care level and specials', async () => {
    const ep = await register({ presentation: 'burn', complaint: 'Industrial flame burn' });
    const dup = await env.call(tok['nurse.demo']!, 'POST', `/v1/ed/episodes/${ep.episodeId}/burns`, { mechanism: 'flame', method: 'rule_of_nines', regions: [...regions, regions[0]], regularDressing: true });
    expect(dup.status).toBe(422);
    const ok = await env.call(tok['nurse.demo']!, 'POST', `/v1/ed/episodes/${ep.episodeId}/burns`, {
      injuryAt: new Date(Date.now() - 2 * 3_600_000).toISOString(), mechanism: 'flame', ageYears: 35, weightKg: 70, method: 'rule_of_nines', regions, regularDressing: true,
    });
    expect(ok.status).toBe(201);
    expect(ok.body.tbsa).toMatchObject({ tbsa: 22.5, byDepth: { superficial: 4.5, deep_partial: 18, superficial_partial: 4.5 } });
    expect(ok.body.care.level).toBe('secondary');
  });

  it('estimate → blocked until protocol approved → approved by governance → authorized by doctor; fluids given are subtracted', async () => {
    const ep = await register({ presentation: 'burn', complaint: 'Scald' });
    const injuryAt = new Date(Date.now() - 2 * 3_600_000).toISOString();
    const a = await env.call(tok['nurse.demo']!, 'POST', `/v1/ed/episodes/${ep.episodeId}/burns`, { injuryAt, mechanism: 'scald', ageYears: 30, weightKg: 70,
      method: 'rule_of_nines', regions: [{ regionId: 'trunk_ant', fraction: 1, depth: 'superficial_partial' }, { regionId: 'trunk_post', fraction: 1, depth: 'superficial_partial' }, { regionId: 'r_leg_ant', fraction: 1, depth: 'deep_partial' }], regularDressing: true });
    expect(a.body.tbsa.tbsa).toBe(45);
    // Missing maintenance option → 422
    expect((await env.call(tok['nurse.demo']!, 'POST', `/v1/ed/episodes/${ep.episodeId}/burns/fluid-estimate`, { assessmentId: a.body.id, protocol: 'calc.burn-fluid.stg-in.modified-brooke', population: 'adult' })).status).toBe(422);
    // Record 500 mL RL already given since the burn
    expect((await env.call(tok['nurse.demo']!, 'POST', `/v1/ed/episodes/${ep.episodeId}/fluids`, { kind: 'resuscitation', fluid: 'Ringer lactate', volumeMl: 500, startedAt: new Date(Date.now() - 3_600_000).toISOString() })).status).toBe(201);
    const est = await env.call(tok['nurse.demo']!, 'POST', `/v1/ed/episodes/${ep.episodeId}/burns/fluid-estimate`, { assessmentId: a.body.id, protocol: 'calc.burn-fluid.stg-in.modified-brooke', population: 'adult', adultMaintenance: 'dns_2500_per_day' });
    expect(est.status).toBe(201);
    expect(est.body.result).toMatchObject({ rl24: 6300, firstHalf: 3150, remainingFirstHalf: 2650 });
    expect(est.body.contentStatus).toBe('in_review');

    const blocked = await env.call(tok['dr.demo']!, 'POST', `/v1/burns/fluid-plans/${est.body.id}/authorize`, {});
    expect(blocked.status).toBe(409);
    expect(blocked.body.error.code).toBe('protocol_not_approved');

    expect((await env.call(tok['dr.demo']!, 'POST', '/v1/content/calc.burn-fluid.stg-in.modified-brooke/1.0.0/approve', { note: 'Approved by burns committee', reviewDue: '2027-11-01' })).status).toBe(403);
    expect((await env.call(tok['cmo.demo']!, 'POST', '/v1/content/calc.burn-fluid.stg-in.modified-brooke/1.0.0/approve', { note: 'Approved by burns committee 2026-11', reviewDue: '2027-11-01' })).status).toBe(200);
    const clash = await env.call(tok['cmo.demo']!, 'POST', '/v1/content/calc.burn-fluid.np-stp.atls10/1.0.0/approve', { note: 'Try conflicting protocol', reviewDue: '2027-11-01' });
    expect(clash.status).toBe(409);
    expect(clash.body.error.code).toBe('conflicting_protocol_approved');

    expect((await env.call(tok['nurse.demo']!, 'POST', `/v1/burns/fluid-plans/${est.body.id}/authorize`, {})).status).toBe(403);
    expect((await env.call(tok['dr.demo']!, 'POST', `/v1/burns/fluid-plans/${est.body.id}/authorize`, { note: 'Start now' })).status).toBe(200);
    const d = await detail(ep.episodeId);
    expect(d.fluidPlans[0]).toMatchObject({ status: 'authorized', authorizedBy: 'Dr Demo Physician' });
    // A new assessment supersedes outstanding estimates (not the authorized order)
    const est2 = await env.call(tok['nurse.demo']!, 'POST', `/v1/ed/episodes/${ep.episodeId}/burns/fluid-estimate`, { assessmentId: a.body.id, protocol: 'calc.burn-fluid.stg-in.modified-parkland', population: 'adult' });
    const reassess = await env.call(tok['nurse.demo']!, 'POST', `/v1/ed/episodes/${ep.episodeId}/burns`, { injuryAt, mechanism: 'scald', ageYears: 30, weightKg: 70, method: 'rule_of_nines', regions: [{ regionId: 'trunk_ant', fraction: 1, depth: 'superficial_partial' }], regularDressing: true });
    expect(est2.status, JSON.stringify(est2.body)).toBe(201);
    expect(reassess.status, JSON.stringify(reassess.body)).toBe(201);
    const plans = (await detail(ep.episodeId)).fluidPlans;
    expect(plans.find((p: any) => p.id === est2.body.id).status).toBe('superseded');
    expect(plans.find((p: any) => p.id === est.body.id).status).toBe('authorized');
  });

  it('sepsis screen excludes platelets before day 3', async () => {
    const ep = await register({ presentation: 'burn', complaint: 'Flame burn' });
    await env.call(tok['nurse.demo']!, 'POST', `/v1/ed/episodes/${ep.episodeId}/burns`, { injuryAt: new Date(Date.now() - 3_600_000).toISOString(), mechanism: 'flame', method: 'rule_of_nines', regions: [{ regionId: 'trunk_ant', fraction: 0.5, depth: 'superficial_partial' }], regularDressing: true });
    const s = await env.call(tok['nurse.demo']!, 'POST', `/v1/ed/episodes/${ep.episodeId}/burns/sepsis`, { criteria: ['temp', 'hr', 'platelets'] });
    expect(s.body).toMatchObject({ count: 2, suspected: false });
  });
});

describe('Med1d code runner', () => {
  it('runs a code with a single accountable scribe, idempotent events, voids, takeover, and end', async () => {
    const ep = await register({ presentation: 'cardiac_arrest', complaint: 'Collapsed at work' });
    const start = await env.call(tok['nurse.demo']!, 'POST', '/v1/codes', { episodeId: ep.episodeId, population: 'adult', location: 'ED resus 1' });
    expect(start.status).toBe(201);
    expect((await env.call(tok['dr.demo']!, 'POST', '/v1/codes', { episodeId: ep.episodeId, population: 'adult', location: 'ED resus 1' })).body.error.code).toBe('code_already_active');
    expect((await detail(ep.episodeId)).episode).toMatchObject({ area: 'resus', status: 'in_treatment' });
    const code = start.body.id;

    const e1 = { id: randomUUID(), kind: 'cpr_start', tOffsetMs: 0 };
    const e2 = { id: randomUUID(), kind: 'rhythm_check', tOffsetMs: 15_000, data: { rhythm: 'vf' } };
    const e3 = { id: randomUUID(), kind: 'shock', tOffsetMs: 25_000, data: { energyJ: 200 } };
    expect((await env.call(tok['dr.demo']!, 'POST', `/v1/codes/${code}/events`, { events: [e1] })).body.error.code).toBe('not_scribe');
    const first = await env.call(tok['nurse.demo']!, 'POST', `/v1/codes/${code}/events`, { events: [e1, e2, e3] });
    expect(first.body.accepted).toHaveLength(3);
    const retry = await env.call(tok['nurse.demo']!, 'POST', `/v1/codes/${code}/events`, { events: [e1, e2, e3] });
    expect(retry.body).toMatchObject({ accepted: [], duplicates: [e1.id, e2.id, e3.id] });
    expect((await env.call(tok['nurse.demo']!, 'POST', `/v1/codes/${code}/events`, { events: [{ ...e3, kind: 'note', data: { text: 'x' } }] })).body.error.code).toBe('event_id_reused');
    expect((await env.call(tok['nurse.demo']!, 'POST', `/v1/codes/${code}/events`, { events: [{ id: randomUUID(), kind: 'drug', tOffsetMs: 30_000, data: { drug: 'epinephrine' } }] })).status).toBe(400);

    const wrong = { id: randomUUID(), kind: 'drug', tOffsetMs: 40_000, data: { drug: 'amiodarone', dose: '300 mg IV' } };
    await env.call(tok['nurse.demo']!, 'POST', `/v1/codes/${code}/events`, { events: [wrong] });
    expect((await env.call(tok['nurse.demo']!, 'POST', `/v1/codes/${code}/events/${wrong.id}/void`, { reason: 'Documented on wrong patient' })).status).toBe(200);

    expect((await env.call(tok['dr.demo']!, 'POST', `/v1/codes/${code}/scribe`, { reason: 'Nurse moved to compressions' })).status).toBe(200);
    const view = (await env.call(tok['dr.demo']!, 'GET', `/v1/codes/${code}`)).body;
    expect(view.youAreScribe).toBe(true);
    expect(view.events.find((e: any) => e.id === wrong.id).voidReason).toBe('Documented on wrong patient');
    expect(view.serverState).toMatchObject({ shocks: 1, amiodaroneDoses: 0, lastRhythm: 'vf' });
    expect(view.scribeChanges[0]).toMatchObject({ from: 'Demo Staff Nurse', to: 'Dr Demo Physician' });

    // Disposition is blocked while the code is active (except death)
    const ver = (await detail(ep.episodeId)).episode.version;
    expect((await env.call(tok['dr.demo']!, 'POST', `/v1/ed/episodes/${ep.episodeId}/disposition`, { expectedVersion: ver, disposition: 'admit', note: 'ICU' })).body.error.code).toBe('code_active');

    const end = await env.call(tok['dr.demo']!, 'POST', `/v1/codes/${code}/end`, { outcome: 'rosc_sustained', expectedVersion: view.session.version });
    expect(end.status).toBe(200);
    expect((await env.call(tok['dr.demo']!, 'POST', `/v1/codes/${code}/events`, { events: [{ id: randomUUID(), kind: 'note', tOffsetMs: 60_000, data: { text: 'late' } }] })).body.error.code).toBe('code_ended');
    expect((await env.call(tok['dr.demo']!, 'POST', `/v1/codes/${code}/events`, { events: [{ id: randomUUID(), kind: 'note', tOffsetMs: 60_000, entryMode: 'back_entry', entryNote: 'Entered after code from paper record', data: { text: 'IO access at 1 min' } }] })).status).toBe(200);
    expect((await env.call(tok['dr.demo']!, 'POST', `/v1/codes/${code}/debrief`, { wentWell: 'Early shock', toImprove: 'Pause times', actions: 'Drill monthly' })).status).toBe(201);
  });
});

describe('ED disposition & departure', () => {
  it('separates disposition from departure; departure triggers bay cleaning; closed episodes are read-only', async () => {
    const ep = await register();
    let v = (await detail(ep.episodeId)).episode.version;
    expect((await env.call(tok['nurse.demo']!, 'POST', `/v1/ed/episodes/${ep.episodeId}/disposition`, { expectedVersion: v, disposition: 'discharge', note: 'Fine' })).status).toBe(403);
    expect((await env.call(tok['dr.demo']!, 'POST', `/v1/ed/episodes/${ep.episodeId}/depart`, { expectedVersion: v })).status).toBe(422);
    const d = await env.call(tok['dr.demo']!, 'POST', `/v1/ed/episodes/${ep.episodeId}/disposition`, { expectedVersion: v, disposition: 'admit', note: 'Admit surgery' });
    v = d.body.version;
    expect((await env.call(tok['nurse.demo']!, 'POST', `/v1/ed/episodes/${ep.episodeId}/depart`, { expectedVersion: v })).status).toBe(200);
    const det = await detail(ep.episodeId);
    expect(det.tasks.map((t: any) => t.targetCode).sort()).toEqual(['Adm1a', 'Mnt3a']);
    expect((await env.call(tok['nurse.demo']!, 'POST', `/v1/ed/episodes/${ep.episodeId}/triage`, { vitals: stable, redFlags: [], needsObservation: false, finalCategory: 'GREEN' })).body.error.code).toBe('episode_closed');
    expect((await tasksFor('hk.demo', 'Mnt3a')).some(t => t.title.includes(ep.episodeNo))).toBe(true);
  });
});

describe('Edu3d registry', () => {
  it('lists every protocol with sources and review notes; governance-only approval', async () => {
    const r = await env.call(tok['dr.demo']!, 'GET', '/v1/content');
    const tbsa = r.body.items.find((i: any) => i.code === 'calc.burn-tbsa');
    expect(tbsa.reviewNotes.join()).toMatch(/Lund–Browder/);
    expect(r.body.items.find((i: any) => i.code === 'algo.pls.paediatric-arrest').status).toBe('not_configured');
    expect((await env.call(tok['hk.demo']!, 'GET', '/v1/content')).status).toBe(403);
  });
});
