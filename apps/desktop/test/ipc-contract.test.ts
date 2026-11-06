import { describe, expect, it } from 'vitest';
import { OPS, isTrustedSender, parseInvoke, toHttp } from '../electron/ipc-contract';

const id = '6f1c1f9e-3b7a-4f7e-9a39-1b2c3d4e5f60';

describe('IPC allowlist', () => {
  it('rejects unknown operations and prototype tricks', () => {
    expect(parseInvoke({ op: 'admin.dropDatabase', args: {} })).toBeNull();
    expect(parseInvoke({ op: '__proto__', args: {} })).toBeNull();
    expect(parseInvoke({ op: 'toString', args: {} })).toBeNull();
    expect(parseInvoke(null)).toBeNull();
    expect(parseInvoke('me')).toBeNull();
  });

  it('rejects extra or malformed arguments (strict schemas)', () => {
    expect(parseInvoke({ op: 'me', args: { url: 'http://evil' } })).toBeNull();
    expect(parseInvoke({ op: 'tasks.transition', args: { id: '../../admin', to: 'x', expectedVersion: 1 } })).toBeNull();
    expect(parseInvoke({ op: 'chart.open', args: { patientRef: '../audit' } })).toBeNull();
    expect(parseInvoke({ op: 'items.create', args: { idempotencyKey: 'not-uuid', item: {} } })).toBeNull();
  });

  it('maps every op to a fixed /v1 route the renderer cannot change', () => {
    const sampleFor: Record<string, unknown> = {
      id, planId: id, fluidId: id, eventId: id, idempotencyKey: id, body: {}, item: {}, task: {}, patientRef: 'PT-1',
      to: 'accepted', expectedVersion: 1, reason: 'x', outcome: 'appropriate', note: 'n', username: 'u', password: 'p', facilityCode: 'F',
      code: 'calc.burn-tbsa', version: '1.0.0', minutes: 30,
    };
    for (const op of Object.keys(OPS) as (keyof typeof OPS)[]) {
      const shape = (OPS[op].args as any).shape as Record<string, { safeParse(v: unknown): { success: boolean } }>;
      // Supply only required keys (a schema that accepts undefined is optional).
      const args = Object.fromEntries(Object.entries(shape).filter(([, sch]) => !sch.safeParse(undefined).success).map(([k]) => [k, sampleFor[k]]));
      const parsed = parseInvoke({ op, args });
      expect(parsed, op).not.toBeNull();
      const req = toHttp(parsed!.op, parsed!.args);
      expect(req.path.startsWith('/v1/'), op).toBe(true);
      expect(req.path, op).not.toMatch(/undefined|\.\./);
    }
    expect(Object.keys(OPS).length).toBeGreaterThanOrEqual(52);
  });

  it('rejects path-injection attempts in new clinical ops', () => {
    expect(parseInvoke({ op: 'content.approve', args: { code: '../../admin', version: '1.0.0', body: {} } })).toBeNull();
    expect(parseInvoke({ op: 'codes.void', args: { id, eventId: 'x/../../', body: {} } })).toBeNull();
    expect(parseInvoke({ op: 'ed.episode', args: { id: `${id}/triage` } })).toBeNull();
    expect(parseInvoke({ op: 'ed.triage', args: { id, body: { x: 'a'.repeat(70_000) } } })).toBeNull();
  });

  it('puts the idempotency key in a header, not the URL', () => {
    const r = toHttp('items.create', { idempotencyKey: id, item: { code: 'A' } });
    expect(r.headers?.['idempotency-key']).toBe(id);
    expect(r.path).toBe('/v1/items');
  });

  it('only trusts the packaged app:// origin', () => {
    expect(isTrustedSender('app://mohan/index.html')).toBe(true);
    expect(isTrustedSender('https://mohan/index.html')).toBe(false);
    expect(isTrustedSender('app://evil/index.html')).toBe(false);
    expect(isTrustedSender('file:///etc/passwd')).toBe(false);
    expect(isTrustedSender(undefined)).toBe(false);
  });
});
