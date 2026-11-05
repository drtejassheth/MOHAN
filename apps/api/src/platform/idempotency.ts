// API-01 idempotency. The key is claimed first (INSERT ... ON CONFLICT DO NOTHING) inside the business
// transaction; a concurrent duplicate blocks on that row until the first commits, then replays its response.
import type { Db, Queryable } from '../db/db.js';
import { sha256, stableStringify } from '../lib/crypto.js';
import { ApiError, conflict } from '../lib/errors.js';
import type { RequestContext } from './context.js';

const UUID_RE = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

export function requireIdempotencyKey(header: unknown): string {
  if (typeof header !== 'string' || !UUID_RE.test(header)) {
    throw new ApiError(400, 'idempotency_key_required', 'Idempotency-Key header (UUID) is required for this operation');
  }
  return header.toLowerCase();
}

export interface IdempotentResult<T> { status: number; body: T; replayed: boolean }

export async function idempotent<T>(
  db: Db, ctx: RequestContext, key: string, operation: string, request: unknown,
  fn: (q: Queryable) => Promise<{ status: number; body: T }>,
): Promise<IdempotentResult<T>> {
  const requestHash = sha256(stableStringify({ operation, request }));
  return db.tx(async q => {
    const claimed = await q.query(
      `INSERT INTO idempotency_record (user_id, key, operation, request_hash) VALUES ($1,$2,$3,$4)
       ON CONFLICT DO NOTHING RETURNING key`, [ctx.user.id, key, operation, requestHash]);
    if (claimed.rows.length === 0) {
      const prev = (await q.query<any>(
        'SELECT operation, request_hash, status_code, response FROM idempotency_record WHERE user_id = $1 AND key = $2',
        [ctx.user.id, key])).rows[0]!;
      if (prev.operation !== operation || prev.request_hash !== requestHash) {
        throw conflict('idempotency_key_reused', 'This Idempotency-Key was already used for a different request');
      }
      return { status: prev.status_code, body: prev.response as T, replayed: true };
    }
    const out = await fn(q);
    await q.query('UPDATE idempotency_record SET status_code = $3, response = $4 WHERE user_id = $1 AND key = $2',
      [ctx.user.id, key, out.status, JSON.stringify(out.body)]);
    return { ...out, replayed: false };
  });
}
