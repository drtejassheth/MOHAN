import { randomUUID } from 'node:crypto';
import type { FastifyInstance } from 'fastify';
import { buildApp } from '../src/app.js';
import { openPglite, type Db } from '../src/db/db.js';
import { migrate } from '../src/db/migrate.js';
import { DEV_PASSWORD, seedAll } from '../src/db/seed.js';
import { taskNotifier } from '../src/modules/tasks.js';
import { OutboxRelay, type Consumer } from '../src/platform/outbox.js';

export interface TestEnv {
  db: Db;
  app: FastifyInstance;
  relay: OutboxRelay;
  login(username: string, facilityCode?: string): Promise<string>;
  call(token: string | null, method: 'GET' | 'POST', url: string, body?: unknown, headers?: Record<string, string>): Promise<{ status: number; body: any; headers: Record<string, any> }>;
  close(): Promise<void>;
}

export async function createEnv(extraConsumers: Consumer[] = []): Promise<TestEnv> {
  const db = await openPglite(); // in-memory, synthetic data only
  await migrate(db);
  await seedAll(db);
  const app = await buildApp({ db });
  const relay = new OutboxRelay(db, [taskNotifier, ...extraConsumers], { maxAttempts: 3, baseBackoffMs: 0 });
  const call: TestEnv['call'] = async (token, method, url, body, headers = {}) => {
    const res = await app.inject({
      method, url, payload: body as any,
      headers: { ...(token ? { authorization: `Bearer ${token}` } : {}), ...headers },
    });
    return { status: res.statusCode, body: res.body ? JSON.parse(res.body) : null, headers: res.headers };
  };
  return {
    db, app, relay, call,
    async login(username, facilityCode = 'FAC-01') {
      const r = await call(null, 'POST', '/v1/auth/login', { username, password: DEV_PASSWORD, facilityCode });
      if (r.status !== 201) throw new Error(`login ${username} failed: ${JSON.stringify(r.body)}`);
      return r.body.token as string;
    },
    async close() { await app.close(); await db.close(); },
  };
}

export const idem = () => ({ 'idempotency-key': randomUUID() });
