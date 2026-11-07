import { randomUUID } from 'node:crypto';
import { LoginRequest, PERMISSIONS, RING_CATALOG_VERSION, RINGS, queuePermission } from '@mohan/shared';
import Fastify, { type FastifyInstance } from 'fastify';
import type { Db } from './db/db.js';
import { ApiError, badRequest } from './lib/errors.js';
import { login, logout, resolveSession, IDENTITY_PROVIDER } from './platform/auth.js';
import type { RequestContext } from './platform/context.js';
import { requirePermission } from './platform/authz.js';
import { outboxStatus } from './platform/outbox.js';
import { registerItemRoutes } from './modules/items.js';
import { registerSecurityRoutes } from './modules/security.js';
import { registerTaskRoutes } from './modules/tasks.js';
import { registerEdRoutes } from './modules/ed.js';
import { registerBurnRoutes } from './modules/burns.js';
import { registerCodeRoutes } from './modules/codes.js';
import { registerContentRoutes } from './modules/content.js';

declare module 'fastify' {
  interface FastifyRequest { ctx?: RequestContext; correlationId: string }
}

export interface Deps { db: Db }

const PUBLIC_ROUTES = new Set(['/v1/health', '/v1/auth/login', '/v1/auth/facilities']);
const CORR_RE = /^[A-Za-z0-9-]{8,64}$/;

export async function buildApp(deps: Deps, opts: { logger?: boolean } = {}): Promise<FastifyInstance> {
  const { db } = deps;
  const app = Fastify({
    // Never log bodies or auth headers (may contain PHI or credentials).
    logger: opts.logger ? { level: 'info', redact: ['req.headers.authorization', 'req.headers.cookie'] } : false,
    bodyLimit: 1_048_576,
    genReqId: () => randomUUID(),
  });

  app.decorateRequest('correlationId', '');
  app.decorateRequest('ctx', undefined);

  app.addHook('onRequest', async (req, reply) => {
    const incoming = req.headers['x-correlation-id'];
    req.correlationId = typeof incoming === 'string' && CORR_RE.test(incoming) ? incoming : randomUUID();
    reply.header('x-correlation-id', req.correlationId);
    reply.header('cache-control', 'no-store');
    const path = req.url.split('?')[0]!;
    if (PUBLIC_ROUTES.has(path)) return;
    const auth = req.headers.authorization;
    const token = typeof auth === 'string' && auth.startsWith('Bearer ') ? auth.slice(7) : undefined;
    req.ctx = await resolveSession(db, token, req.correlationId);
  });

  app.setErrorHandler((err, req, reply) => {
    const correlationId = req.correlationId || randomUUID();
    if (err instanceof ApiError) {
      return reply.code(err.status).send({ error: { code: err.code, message: err.message, correlationId, details: err.details } });
    }
    const e = err as { validation?: unknown; statusCode?: number; message?: string };
    if (e.validation || (e.statusCode && e.statusCode < 500)) {
      return reply.code(e.statusCode ?? 400).send({ error: { code: 'bad_request', message: e.message ?? 'Bad request', correlationId } });
    }
    req.log.error({ err, correlationId }, 'unhandled error');
    if (process.env.MOHAN_DEBUG_ERRORS) console.error('[unhandled]', err);
    return reply.code(500).send({ error: { code: 'internal', message: 'Internal error', correlationId } });
  });

  // ---- Public ----
  app.get('/v1/health', async () => {
    const started = Date.now();
    let dbOk = true;
    let outbox = { pending: 0, retrying: 0, deadLettered: 0, oldestPendingSeconds: 0 };
    try { outbox = await outboxStatus(db); } catch { dbOk = false; }
    return {
      status: dbOk ? (outbox.deadLettered > 0 ? 'degraded' : 'ok') : 'down',
      database: { ok: dbOk, kind: db.kind, latencyMs: Date.now() - started },
      outbox,
      catalogVersion: RING_CATALOG_VERSION,
      serverTime: new Date().toISOString(),
    };
  });

  app.get('/v1/auth/facilities', async () => {
    const rows = (await db.query('SELECT code, name FROM facility ORDER BY code')).rows;
    return { facilities: rows, identityProvider: IDENTITY_PROVIDER };
  });

  app.post('/v1/auth/login', async (req, reply) => {
    const parsed = LoginRequest.safeParse(req.body);
    if (!parsed.success) throw badRequest('Invalid login request', parsed.error.issues);
    const client = typeof req.headers['x-mohan-client'] === 'string' ? req.headers['x-mohan-client'].slice(0, 64) : undefined;
    const res = await login(db, { ...parsed.data, client }, req.correlationId);
    return reply.code(201).send(res);
  });

  // ---- Authenticated ----
  app.post('/v1/auth/logout', async (req, reply) => {
    await logout(db, req.ctx!);
    return reply.code(204).send();
  });

  app.get('/v1/me', async req => {
    const ctx = req.ctx!;
    return {
      user: ctx.user,
      facility: { id: ctx.facilityId, code: ctx.facilityCode },
      roles: ctx.roles,
      permissions: [...ctx.permissions].sort(),
      breakGlass: ctx.breakGlass,
      identityProvider: IDENTITY_PROVIDER,
    };
  });

  /** Full 4x4x4 taxonomy, never renumbered; each subdivision says whether this user can open its queue. */
  app.get('/v1/catalog', async req => {
    const ctx = req.ctx!;
    return {
      version: RING_CATALOG_VERSION,
      rings: RINGS.map(r => ({
        code: r.code, name: r.name,
        divisions: r.divisions.map(d => ({
          code: d.code, name: d.name, formalName: d.formalName,
          subdivisions: d.subdivisions.map(s => ({
            ...s,
            canView: ctx.permissions.has(queuePermission(s.code, 'view')) || ctx.permissions.has('Adm3c:task.read_all'),
            canWork: ctx.permissions.has(queuePermission(s.code, 'work')),
          })),
        })),
      })),
    };
  });

  app.get('/v1/permissions', async () => ({ permissions: PERMISSIONS }));

  app.get('/v1/outbox', async req => {
    const ctx = req.ctx!;
    await requirePermission(db, ctx, 'Adm3c:outbox.read', { type: 'outbox' });
    const rows = (await db.query(
      `SELECT event_id AS "eventId", type, origin_code AS "originCode", target_code AS "targetCode", recorded_at AS "recordedAt",
              published_at AS "publishedAt", attempts, last_error AS "lastError", dead_lettered_at AS "deadLetteredAt"
         FROM outbox_event WHERE facility_id = $1 ORDER BY seq DESC LIMIT 100`, [ctx.facilityId])).rows;
    return { status: await outboxStatus(db), events: rows };
  });

  registerItemRoutes(app, deps);
  registerTaskRoutes(app, deps);
  registerSecurityRoutes(app, deps);
  registerEdRoutes(app, deps);
  registerBurnRoutes(app, deps);
  registerCodeRoutes(app, deps);
  registerContentRoutes(app, deps);

  return app;
}
