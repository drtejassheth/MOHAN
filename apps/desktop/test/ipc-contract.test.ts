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
    for (const op of Object.keys(OPS) as (keyof typeof OPS)[]) {
      const sample: Record<string, any> = {
        'items.create': { idempotencyKey: id, item: {} }, 'tasks.create': { idempotencyKey: id, task: {} },
        'tasks.transition': { id, to: 'accepted', expectedVersion: 1 }, 'tasks.history': { id },
        'breakGlass.request': { patientRef: 'PT-1', reason: 'x' }, 'breakGlass.review': { id, outcome: 'appropriate', note: 'n' },
        'chart.open': { patientRef: 'PT-1' }, 'auth.login': { username: 'u', password: 'p', facilityCode: 'F' },
      };
      const parsed = parseInvoke({ op, args: sample[op] ?? {} });
      expect(parsed, op).not.toBeNull();
      expect(toHttp(parsed!.op, parsed!.args).path.startsWith('/v1/')).toBe(true);
    }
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
