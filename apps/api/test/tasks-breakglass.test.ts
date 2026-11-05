// Cross-ring task state machine (FLOW-01) and break-glass (acceptance #10).
import { afterAll, beforeAll, describe, expect, it } from 'vitest';
import { createEnv, idem, type TestEnv } from './helpers.js';

let env: TestEnv;
let nurse: string, hk: string, dr: string, auditor: string;
beforeAll(async () => {
  env = await createEnv();
  nurse = await env.login('nurse.demo');
  hk = await env.login('hk.demo');
  dr = await env.login('dr.demo');
  auditor = await env.login('auditor.demo');
});
afterAll(async () => { await env.close(); });

const newTask = async () =>
  (await env.call(nurse, 'POST', '/v1/tasks', { originCode: 'Med3a', targetCode: 'Mnt3a', title: 'Clean Bed 2B after discharge' }, idem())).body;

describe('cross-ring tasks', () => {
  it('routes Med3a -> Mnt3a, visible to the target queue, progressed only by the target ring', async () => {
    const t = await newTask();
    expect(t).toMatchObject({ status: 'requested', version: 1, originCode: 'Med3a', targetCode: 'Mnt3a' });
    const hkList = (await env.call(hk, 'GET', '/v1/tasks?targetCode=Mnt3a')).body.tasks;
    expect(hkList.map((x: any) => x.id)).toContain(t.id);

    expect((await env.call(nurse, 'POST', `/v1/tasks/${t.id}/transition`, { to: 'accepted', expectedVersion: 1 })).status).toBe(403);
    const ok = await env.call(hk, 'POST', `/v1/tasks/${t.id}/transition`, { to: 'accepted', expectedVersion: 1 });
    expect(ok.status).toBe(200);
    expect(ok.body.version).toBe(2);
  });

  it('cannot create a task from a subdivision the user does not work in', async () => {
    const r = await env.call(nurse, 'POST', '/v1/tasks', { originCode: 'Adm4c', targetCode: 'Mnt3a', title: 'Forged origin' }, idem());
    expect(r.status).toBe(403);
  });

  it('rejects unknown codes like Med1e', async () => {
    const r = await env.call(nurse, 'POST', '/v1/tasks', { originCode: 'Med3a', targetCode: 'Med1e', title: 'Fifth branch' }, idem());
    expect(r.status).toBe(400);
  });

  it('enforces the state machine, reasons, and optimistic concurrency', async () => {
    const t = await newTask();
    const skip = await env.call(hk, 'POST', `/v1/tasks/${t.id}/transition`, { to: 'completed', expectedVersion: 1 });
    expect(skip.status).toBe(422);
    expect(skip.body.error.details.allowed).toEqual(['accepted', 'cancelled']);

    expect((await env.call(hk, 'POST', `/v1/tasks/${t.id}/transition`, { to: 'cancelled', expectedVersion: 1 })).status).toBe(400);

    await env.call(hk, 'POST', `/v1/tasks/${t.id}/transition`, { to: 'accepted', expectedVersion: 1 });
    const stale = await env.call(hk, 'POST', `/v1/tasks/${t.id}/transition`, { to: 'in_progress', expectedVersion: 1 });
    expect(stale.status).toBe(409);
    expect(stale.body.error.code).toBe('version_conflict');

    const hist = await env.call(hk, 'GET', `/v1/tasks/${t.id}/history`);
    expect(hist.body.history.map((h: any) => h.to)).toEqual(['requested', 'accepted']);
  });
});

describe('break-glass', () => {
  it('is required for a nurse to read a chart, scoped to one patient, audited, and reviewable', async () => {
    expect((await env.call(nurse, 'GET', '/v1/chart/PT-SYN-0042')).status).toBe(403);
    expect((await env.call(nurse, 'POST', '/v1/break-glass', { patientRef: 'PT-SYN-0042', reason: 'short' })).status).toBe(400);

    const g = await env.call(nurse, 'POST', '/v1/break-glass', {
      patientRef: 'PT-SYN-0042', reason: 'Patient collapsed in corridor; treating clinician unavailable', minutes: 15,
    });
    expect(g.status).toBe(201);

    const chart = await env.call(nurse, 'GET', '/v1/chart/PT-SYN-0042');
    expect(chart.status).toBe(200);
    expect(chart.body.viaBreakGlass).toBe(true);
    expect((await env.call(nurse, 'GET', '/v1/chart/PT-SYN-0099')).status).toBe(403); // other patient

    const marked = (await env.db.query<any>(`SELECT count(*)::int n FROM audit_event WHERE break_glass_id = $1`, [g.body.id])).rows[0].n;
    expect(marked).toBe(2); // activation + chart read

    // Doctor has standing access: not marked as break-glass.
    expect((await env.call(dr, 'GET', '/v1/chart/PT-SYN-0042')).body.viaBreakGlass).toBe(false);

    const reviews = (await env.call(auditor, 'GET', '/v1/break-glass/reviews')).body.grants;
    expect(reviews[0]).toMatchObject({ id: g.body.id, reviewOutcome: null, auditedActions: 2 });
    const rev = await env.call(auditor, 'POST', `/v1/break-glass/${g.body.id}/review`, { outcome: 'appropriate', note: 'Verified against incident log' });
    expect(rev.status).toBe(200);
    expect((await env.call(auditor, 'POST', `/v1/break-glass/${g.body.id}/review`, { outcome: 'appropriate', note: 'again' })).status).toBe(409);
  });

  it('expires and cannot exceed 60 minutes', async () => {
    const g = await env.call(nurse, 'POST', '/v1/break-glass', { patientRef: 'PT-SYN-0077', reason: 'Emergency airway support needed now' });
    expect((await env.call(nurse, 'GET', '/v1/chart/PT-SYN-0077')).status).toBe(200);
    await env.db.query(`UPDATE break_glass_grant SET granted_at = now() - interval '2 hours', expires_at = now() - interval '1 hour' WHERE id = $1`, [g.body.id]);
    expect((await env.call(nurse, 'GET', '/v1/chart/PT-SYN-0077')).status).toBe(403);

    expect((await env.call(nurse, 'POST', '/v1/break-glass', { patientRef: 'PT-SYN-1', reason: 'Long emergency session request', minutes: 240 })).status).toBe(400);
    await expect(env.db.query(`UPDATE break_glass_grant SET expires_at = granted_at + interval '3 hours' WHERE id = $1`, [g.body.id])).rejects.toThrow();
  });

  it('cannot be requested by roles without the privilege', async () => {
    expect((await env.call(hk, 'POST', '/v1/break-glass', { patientRef: 'PT-SYN-1', reason: 'Housekeeping should not do this' })).status).toBe(403);
  });
});
