// Acceptance #9 (server-side authorization), #17 (cross-facility denial), session controls.
import { afterAll, beforeAll, describe, expect, it } from 'vitest';
import { DEV_PASSWORD } from '../src/db/seed.js';
import { createEnv, idem, type TestEnv } from './helpers.js';

let env: TestEnv;
beforeAll(async () => { env = await createEnv(); });
afterAll(async () => { await env.close(); });

const deniedAudits = async (action: string) =>
  (await env.db.query<any>(`SELECT count(*)::int n FROM audit_event WHERE action = $1 AND outcome = 'denied'`, [action])).rows[0].n;

describe('authentication', () => {
  it('rejects unauthenticated and forged tokens', async () => {
    expect((await env.call(null, 'GET', '/v1/me')).status).toBe(401);
    expect((await env.call('forged-token', 'GET', '/v1/me')).status).toBe(401);
  });

  it('logs in, returns scoped context, and audits failures without revealing which field was wrong', async () => {
    const token = await env.login('store.demo');
    const me = await env.call(token, 'GET', '/v1/me');
    expect(me.body.facility.code).toBe('FAC-01');
    expect(me.body.roles).toEqual(['storekeeper']);
    expect(me.body.identityProvider).toBe('dev-local');

    const before = await deniedAudits('auth.login');
    const bad = await env.call(null, 'POST', '/v1/auth/login', { username: 'store.demo', password: 'wrong', facilityCode: 'FAC-01' });
    const unknown = await env.call(null, 'POST', '/v1/auth/login', { username: 'nobody', password: 'x', facilityCode: 'FAC-01' });
    expect(bad.status).toBe(401);
    expect(unknown.body.error.message).toBe(bad.body.error.message);
    expect(await deniedAudits('auth.login')).toBe(before + 2);
  });

  it('locks an account after repeated failures', async () => {
    for (let i = 0; i < 5; i++) {
      await env.call(null, 'POST', '/v1/auth/login', { username: 'front.demo', password: 'wrong', facilityCode: 'FAC-01' });
    }
    const r = await env.call(null, 'POST', '/v1/auth/login', { username: 'front.demo', password: DEV_PASSWORD, facilityCode: 'FAC-01' });
    expect(r.status).toBe(401);
    expect((await env.db.query<any>(`SELECT status FROM app_user WHERE username = 'front.demo'`)).rows[0].status).toBe('locked');
  });

  it('expires idle sessions and revokes on logout', async () => {
    const t1 = await env.login('hk.demo');
    await env.db.query(`UPDATE session SET last_seen_at = now() - interval '31 minutes'
                         WHERE user_id = (SELECT id FROM app_user WHERE username = 'hk.demo')`);
    expect((await env.call(t1, 'GET', '/v1/me')).status).toBe(401);

    const t2 = await env.login('hk.demo');
    expect((await env.call(t2, 'POST', '/v1/auth/logout')).status).toBe(204);
    expect((await env.call(t2, 'GET', '/v1/me')).status).toBe(401);
  });
});

describe('authorization (server-side, default deny)', () => {
  it('denies a nurse creating items and audits the denial', async () => {
    const nurse = await env.login('nurse.demo');
    const before = await deniedAudits('authz.check');
    const r = await env.call(nurse, 'POST', '/v1/items', { code: 'X-1', name: 'Test', itemType: 'other', baseUnit: 'ea' }, idem());
    expect(r.status).toBe(403);
    expect(await deniedAudits('authz.check')).toBe(before + 1);
  });

  it('sysadmin has no automatic clinical access; nurse cannot read audit', async () => {
    const admin = await env.login('admin.demo');
    expect((await env.call(admin, 'GET', '/v1/chart/PT-SYN-0001')).status).toBe(403);
    const nurse = await env.login('nurse.demo');
    expect((await env.call(nurse, 'GET', '/v1/audit')).status).toBe(403);
  });

  it('denies login at a facility where the user has no role (#17)', async () => {
    const r = await env.call(null, 'POST', '/v1/auth/login', { username: 'store.sat', password: DEV_PASSWORD, facilityCode: 'FAC-01' });
    expect(r.status).toBe(403);
    expect(r.body.error.code).toBe('no_facility_access');
  });

  it('hides another facility\'s records even with a guessed ID or forged scope header (#17)', async () => {
    const main = await env.login('store.demo', 'FAC-01');
    const sat = await env.login('store.sat', 'FAC-02');
    const mainItems = (await env.call(main, 'GET', '/v1/items')).body.items;
    const satItems = (await env.call(sat, 'GET', '/v1/items')).body.items;
    expect(mainItems.map((i: any) => i.code)).toContain('GLV-STR-75');
    expect(satItems.map((i: any) => i.code)).not.toContain('GLV-STR-75');

    const target = mainItems.find((i: any) => i.code === 'GLV-STR-75').id;
    const r = await env.call(sat, 'GET', `/v1/items/${target}`, undefined, { 'x-facility-id': 'FAC-01' });
    expect(r.status).toBe(404);
  });

  it('every response carries a correlation id, and errors use the standard shape', async () => {
    const r = await env.call(null, 'GET', '/v1/me', undefined, { 'x-correlation-id': 'test-corr-12345' });
    expect(r.headers['x-correlation-id']).toBe('test-corr-12345');
    expect(r.body.error).toMatchObject({ code: 'unauthenticated', correlationId: 'test-corr-12345' });
  });
});
