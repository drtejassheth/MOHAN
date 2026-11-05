// Idempotency (API-01 / acceptance #8 precursor), append-only audit (#15 precursor), outbox delivery (FLOW-01).
import { randomUUID } from 'node:crypto';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';
import { verifyAuditChain } from '../src/platform/audit.js';
import { createEnv, idem, type TestEnv } from './helpers.js';

let env: TestEnv;
let store: string;
beforeAll(async () => { env = await createEnv(); store = await env.login('store.demo'); });
afterAll(async () => { await env.close(); });

const count = async (sql: string, p: unknown[] = []) => (await env.db.query<any>(sql, p)).rows[0].n as number;

describe('idempotent create', () => {
  const body = { code: 'SYR-5ML', name: 'Syringe 5 ml', itemType: 'consumable', baseUnit: 'ea', reorderLevel: '200' };

  it('a retried request with the same key creates one item and one event', async () => {
    const key = { 'idempotency-key': randomUUID() };
    const a = await env.call(store, 'POST', '/v1/items', body, key);
    const b = await env.call(store, 'POST', '/v1/items', body, key);
    expect(a.status).toBe(201);
    expect(b.status).toBe(201);
    expect(b.body.id).toBe(a.body.id);
    expect(a.headers['idempotent-replayed']).toBe('false');
    expect(b.headers['idempotent-replayed']).toBe('true');
    expect(await count(`SELECT count(*)::int n FROM item WHERE code = 'SYR-5ML'`)).toBe(1);
    expect(await count(`SELECT count(*)::int n FROM outbox_event WHERE aggregate_id = $1`, [a.body.id])).toBe(1);
  });

  it('rejects reuse of a key for a different request, a missing key, and duplicate codes', async () => {
    const key = { 'idempotency-key': randomUUID() };
    await env.call(store, 'POST', '/v1/items', { ...body, code: 'SYR-10ML' }, key);
    const reuse = await env.call(store, 'POST', '/v1/items', { ...body, code: 'SYR-20ML' }, key);
    expect(reuse.status).toBe(409);
    expect(reuse.body.error.code).toBe('idempotency_key_reused');
    expect((await env.call(store, 'POST', '/v1/items', body)).status).toBe(400);
    const dup = await env.call(store, 'POST', '/v1/items', body, idem());
    expect(dup.status).toBe(409);
    expect(dup.body.error.code).toBe('duplicate_item_code');
  });

  it('validates money-like decimals and codes at the boundary', async () => {
    const r = await env.call(store, 'POST', '/v1/items', { ...body, code: 'bad code', reorderLevel: '-1' }, idem());
    expect(r.status).toBe(400);
    expect(r.body.error.code).toBe('validation_failed');
  });
});

describe('audit log', () => {
  it('is append-only at the database level', async () => {
    await expect(env.db.query(`UPDATE audit_event SET outcome = 'success'`)).rejects.toThrow(/append-only/);
    await expect(env.db.query(`DELETE FROM audit_event`)).rejects.toThrow(/append-only/);
    await expect(env.db.query(`TRUNCATE audit_event`)).rejects.toThrow(/append-only/);
  });

  it('records the business mutation in the same transaction', async () => {
    const r = await env.call(store, 'POST', '/v1/items', { code: 'GAUZE-10', name: 'Gauze 10cm', itemType: 'consumable', baseUnit: 'roll' }, idem());
    expect(await count(`SELECT count(*)::int n FROM audit_event WHERE action = 'item.create' AND resource_id = $1`, [r.body.id])).toBe(1);
  });

  it('hash chain verifies, and detects tampering by a privileged user who bypasses triggers', async () => {
    const auditor = await env.login('auditor.demo');
    const v = await env.call(auditor, 'GET', '/v1/audit/verify');
    expect(v.body.ok).toBe(true);
    expect(v.body.checked).toBeGreaterThan(3);

    await env.db.exec(`ALTER TABLE audit_event DISABLE TRIGGER audit_event_no_update;
      UPDATE audit_event SET reason = 'covered up' WHERE id = (SELECT min(id) FROM audit_event);
      ALTER TABLE audit_event ENABLE TRIGGER audit_event_no_update;`);
    const after = await verifyAuditChain(env.db);
    expect(after.ok).toBe(false);
    expect(after.firstBrokenId).toBeDefined();
  });
});

describe('outbox relay', () => {
  it('delivers once, survives redelivery via inbox, and keeps events out of the client path', async () => {
    const nurse = await env.login('nurse.demo');
    const t = await env.call(nurse, 'POST', '/v1/tasks', { originCode: 'Med3a', targetCode: 'Mnt3a', title: 'Terminal clean Bed 1A', priority: 'urgent' }, idem());
    expect(t.status).toBe(201);
    await env.relay.runOnce();
    const notes = `SELECT count(*)::int n FROM notification WHERE ref_id = $1`;
    expect(await count(notes, [t.body.id])).toBe(1);

    // Simulate a crash after the side effect but before marking published -> redelivery.
    await env.db.query(`UPDATE outbox_event SET published_at = NULL WHERE aggregate_id = $1`, [t.body.id]);
    await env.relay.runOnce();
    expect(await count(notes, [t.body.id])).toBe(1);
  });

  it('retries a failing consumer with backoff, then dead-letters and reports degraded health', async () => {
    let calls = 0;
    const flaky = await (await import('./helpers.js')).createEnv([{
      name: 'test.alwaysFails', types: ['ItemCreated'], async handle() { calls++; throw new Error('downstream unavailable'); },
    }]);
    try {
      const tok = await flaky.login('store.demo');
      await flaky.call(tok, 'POST', '/v1/items', { code: 'FAIL-1', name: 'Will fail', itemType: 'other', baseUnit: 'ea' }, idem());
      for (let i = 0; i < 3; i++) await flaky.relay.runOnce();
      expect(calls).toBe(3);
      const ev = (await flaky.db.query<any>(`SELECT attempts, dead_lettered_at, last_error FROM outbox_event WHERE type = 'ItemCreated'`)).rows[0];
      expect(ev.attempts).toBe(3);
      expect(ev.dead_lettered_at).not.toBeNull();
      expect(ev.last_error).toMatch(/downstream unavailable/);
      const h = await flaky.call(null, 'GET', '/v1/health');
      expect(h.body.status).toBe('degraded');
      expect(h.body.outbox.deadLettered).toBe(1);
    } finally {
      await flaky.close();
    }
  });

  it('holds later events for an aggregate until earlier ones are delivered', async () => {
    let fail = true;
    const seen: string[] = [];
    const o = await (await import('./helpers.js')).createEnv([{
      name: 'test.ordered', types: ['TaskCreated', 'TaskTransitioned'],
      async handle(_q, evt) { if (fail && evt.type === 'TaskCreated') throw new Error('transient'); seen.push(evt.type); },
    }]);
    try {
      const nurse = await o.login('nurse.demo');
      const hk = await o.login('hk.demo');
      const t = await o.call(nurse, 'POST', '/v1/tasks', { originCode: 'Med3a', targetCode: 'Mnt3a', title: 'Clean room 2', priority: 'routine' }, idem());
      await o.call(hk, 'POST', `/v1/tasks/${t.body.id}/transition`, { to: 'accepted', expectedVersion: 1 });
      await o.relay.runOnce();
      expect(seen).toEqual([]); // TaskCreated failed; TaskTransitioned must wait
      fail = false;
      await o.relay.runOnce();
      expect(seen).toEqual(['TaskCreated', 'TaskTransitioned']);
    } finally {
      await o.close();
    }
  });
});
