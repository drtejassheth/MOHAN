// Adm3c — cross-ring task engine (FLOW-01). Tasks are routed by fixed subdivision codes.
// Creating a task requires working rights in the ORIGIN subdivision; progressing it requires working
// rights in the TARGET subdivision. Status changes follow TASK_TRANSITIONS with optimistic versioning.
import {
  EVENT_TYPES, TASK_REASON_REQUIRED, TASK_TRANSITIONS, TaskCreate, TaskTransition, isSubdivisionCode, queuePermission,
  type TaskState,
} from '@mohan/shared';
import type { FastifyInstance } from 'fastify';
import type { Queryable } from '../db/db.js';
import { ApiError, badRequest, conflict, notFound } from '../lib/errors.js';
import { appendAudit, auditFromCtx } from '../platform/audit.js';
import { requirePermission } from '../platform/authz.js';
import { has, type RequestContext } from '../platform/context.js';
import { idempotent, requireIdempotencyKey } from '../platform/idempotency.js';
import { emit, type Consumer } from '../platform/outbox.js';
import type { Deps } from '../app.js';

const COLS = `id, origin_code AS "originCode", target_code AS "targetCode", title, priority, status, version,
  created_by AS "createdBy", created_at AS "createdAt", updated_at AS "updatedAt", correlation_id AS "correlationId"`;

/** Subdivisions whose queue this user may view (null = all). */
function viewableCodes(ctx: RequestContext): string[] | null {
  if (has(ctx, 'Adm3c:task.read_all')) return null;
  return [...ctx.permissions].filter(p => p.endsWith(':queue.view')).map(p => p.split(':')[0]!);
}

export function registerTaskRoutes(app: FastifyInstance, { db }: Deps) {
  app.get<{ Querystring: { targetCode?: string; status?: string } }>('/v1/tasks', async req => {
    const ctx = req.ctx!;
    const codes = viewableCodes(ctx);
    const { targetCode, status } = req.query;
    if (targetCode && !isSubdivisionCode(targetCode)) throw badRequest('Unknown subdivision code');
    if (targetCode && codes && !codes.includes(targetCode)) {
      await requirePermission(db, ctx, queuePermission(targetCode, 'view'), { type: 'task_queue', id: targetCode });
    }
    const where = ['facility_id = $1'];
    const params: unknown[] = [ctx.facilityId];
    if (codes) { params.push(codes); where.push(`(target_code = ANY($${params.length}) OR origin_code = ANY($${params.length}))`); }
    if (targetCode) { params.push(targetCode); where.push(`target_code = $${params.length}`); }
    if (status) { params.push(status); where.push(`status = $${params.length}`); }
    const rows = (await db.query(`SELECT ${COLS} FROM task WHERE ${where.join(' AND ')} ORDER BY created_at DESC LIMIT 200`, params)).rows;
    return { tasks: rows };
  });

  app.post('/v1/tasks', async (req, reply) => {
    const ctx = req.ctx!;
    const key = requireIdempotencyKey(req.headers['idempotency-key']);
    const parsed = TaskCreate.safeParse(req.body);
    if (!parsed.success) throw badRequest('Invalid task', parsed.error.issues);
    const t = parsed.data;
    if (!isSubdivisionCode(t.originCode) || !isSubdivisionCode(t.targetCode)) throw badRequest('Unknown subdivision code');
    await requirePermission(db, ctx, 'Adm3c:task.create', { type: 'task' });
    await requirePermission(db, ctx, queuePermission(t.originCode, 'work'), { type: 'task_queue', id: t.originCode });

    const res = await idempotent(db, ctx, key, 'task.create', t, async q => {
      const task = (await q.query<any>(
        `INSERT INTO task (facility_id, origin_code, target_code, title, priority, created_by, correlation_id)
         VALUES ($1,$2,$3,$4,$5,$6,$7) RETURNING ${COLS}`,
        [ctx.facilityId, t.originCode, t.targetCode, t.title, t.priority, ctx.user.id, ctx.correlationId])).rows[0];
      await q.query('INSERT INTO task_transition (task_id, from_state, to_state, actor_id) VALUES ($1, NULL, $2, $3)', [task.id, 'requested', ctx.user.id]);
      await emit(q, ctx, {
        type: EVENT_TYPES.TaskCreated, aggregateType: 'task', aggregateId: task.id, aggregateVersion: 1,
        originCode: t.originCode, targetCode: t.targetCode, payload: { taskId: task.id, priority: t.priority },
      });
      await appendAudit(q, auditFromCtx(ctx, { action: 'task.create', outcome: 'success', resourceType: 'task', resourceId: task.id,
        details: { origin: t.originCode, target: t.targetCode } }));
      return { status: 201, body: task };
    });
    reply.header('idempotent-replayed', String(res.replayed));
    return reply.code(res.status).send(res.body);
  });

  app.get<{ Params: { id: string } }>('/v1/tasks/:id/history', async req => {
    const ctx = req.ctx!;
    const task = await loadTask(db, ctx, req.params.id);
    await requireViewTask(ctx, task, db);
    const rows = (await db.query(
      `SELECT tt.from_state AS "from", tt.to_state AS "to", tt.reason, tt.at, u.display_name AS actor
         FROM task_transition tt JOIN app_user u ON u.id = tt.actor_id WHERE task_id = $1 ORDER BY tt.id`, [task.id])).rows;
    return { task, history: rows };
  });

  app.post<{ Params: { id: string } }>('/v1/tasks/:id/transition', async req => {
    const ctx = req.ctx!;
    const parsed = TaskTransition.safeParse(req.body);
    if (!parsed.success) throw badRequest('Invalid transition', parsed.error.issues);
    const { to, expectedVersion, reason } = parsed.data;
    const current = await loadTask(db, ctx, req.params.id);
    await requirePermission(db, ctx, queuePermission(current.targetCode, 'work'), { type: 'task', id: current.id });

    return db.tx(async q => {
      const task = (await q.query<any>(`SELECT ${COLS} FROM task WHERE id = $1 AND facility_id = $2 FOR UPDATE`, [current.id, ctx.facilityId])).rows[0];
      if (task.version !== expectedVersion) {
        throw conflict('version_conflict', 'Task was changed by someone else; reload and retry', { currentVersion: task.version, status: task.status });
      }
      const from = task.status as TaskState;
      if (!TASK_TRANSITIONS[from].includes(to)) {
        throw new ApiError(422, 'invalid_transition', `Cannot move task from ${from} to ${to}`, { allowed: TASK_TRANSITIONS[from] });
      }
      if (TASK_REASON_REQUIRED.includes(to) && !reason) throw badRequest(`A reason is required to mark a task ${to}`);
      const updated = (await q.query<any>(
        `UPDATE task SET status = $2, version = version + 1, updated_at = now() WHERE id = $1 RETURNING ${COLS}`, [task.id, to])).rows[0];
      await q.query('INSERT INTO task_transition (task_id, from_state, to_state, actor_id, reason) VALUES ($1,$2,$3,$4,$5)',
        [task.id, from, to, ctx.user.id, reason ?? null]);
      await emit(q, ctx, {
        type: EVENT_TYPES.TaskTransitioned, aggregateType: 'task', aggregateId: task.id, aggregateVersion: updated.version,
        originCode: task.targetCode, targetCode: task.originCode, payload: { taskId: task.id, from, to },
      });
      await appendAudit(q, auditFromCtx(ctx, { action: 'task.transition', outcome: 'success', resourceType: 'task', resourceId: task.id,
        reason, details: { from, to } }));
      return updated;
    });
  });

  app.get('/v1/notifications', async req => {
    const ctx = req.ctx!;
    const codes = viewableCodes(ctx);
    const params: unknown[] = [ctx.facilityId];
    let filter = '';
    if (codes) { params.push(codes); filter = 'AND target_code = ANY($2)'; }
    const rows = (await db.query(
      `SELECT id, target_code AS "targetCode", kind, title, ref_type AS "refType", ref_id AS "refId", created_at AS "createdAt"
         FROM notification WHERE facility_id = $1 ${filter} ORDER BY created_at DESC LIMIT 50`, params)).rows;
    return { notifications: rows };
  });
}

async function loadTask(db: Queryable, ctx: RequestContext, id: string) {
  if (!/^[0-9a-f-]{36}$/i.test(id)) throw notFound('Task');
  const t = (await db.query<any>(`SELECT ${COLS} FROM task WHERE id = $1 AND facility_id = $2`, [id, ctx.facilityId])).rows[0];
  if (!t) throw notFound('Task');
  return t;
}

async function requireViewTask(ctx: RequestContext, task: any, db: any) {
  const codes = viewableCodes(ctx);
  if (codes && !codes.includes(task.targetCode) && !codes.includes(task.originCode)) {
    await requirePermission(db, ctx, queuePermission(task.targetCode, 'view'), { type: 'task', id: task.id });
  }
}

/**
 * Create a cross-ring task inside an existing transaction (used by clinical workflows such as MTP
 * activation or MLC registration). The caller has already authorized the triggering action.
 */
export async function insertTask(q: Queryable, ctx: RequestContext, t: {
  originCode: string; targetCode: string; title: string; priority: 'routine' | 'urgent' | 'emergency';
  subject?: { type: 'ed_episode' | 'code_session'; id: string };
}): Promise<{ id: string }> {
  if (!isSubdivisionCode(t.originCode) || !isSubdivisionCode(t.targetCode)) throw badRequest('Unknown subdivision code');
  const task = (await q.query<{ id: string }>(
    `INSERT INTO task (facility_id, origin_code, target_code, title, priority, created_by, correlation_id, subject_type, subject_id)
     VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9) RETURNING id`,
    [ctx.facilityId, t.originCode, t.targetCode, t.title.slice(0, 200), t.priority, ctx.user.id, ctx.correlationId, t.subject?.type ?? null, t.subject?.id ?? null])).rows[0]!;
  await q.query('INSERT INTO task_transition (task_id, from_state, to_state, actor_id) VALUES ($1, NULL, $2, $3)', [task.id, 'requested', ctx.user.id]);
  await emit(q, ctx, {
    type: EVENT_TYPES.TaskCreated, aggregateType: 'task', aggregateId: task.id, aggregateVersion: 1,
    originCode: t.originCode, targetCode: t.targetCode, payload: { taskId: task.id, priority: t.priority },
  });
  await appendAudit(q, auditFromCtx(ctx, { action: 'task.create', outcome: 'success', resourceType: 'task', resourceId: task.id,
    details: { origin: t.originCode, target: t.targetCode, subject: t.subject?.type ?? null } }));
  return task;
}

/** Consumer: turns task events into notifications for the responsible subdivision (minimal content). */
export const taskNotifier: Consumer = {
  name: 'Adm3c.taskNotifier',
  types: [EVENT_TYPES.TaskCreated, EVENT_TYPES.TaskTransitioned],
  async handle(q, evt) {
    const to = (evt.payload as any).to as string | undefined;
    if (evt.type === EVENT_TYPES.TaskTransitioned && !['completed', 'failed', 'cancelled'].includes(to ?? '')) return;
    const title = evt.type === EVENT_TYPES.TaskCreated
      ? `New ${(evt.payload as any).priority} task from ${evt.originCode}`
      : `Task ${to} by ${evt.originCode}`;
    await q.query(
      `INSERT INTO notification (facility_id, target_code, kind, title, ref_type, ref_id, source_event_id)
       VALUES ($1,$2,$3,$4,'task',$5,$6) ON CONFLICT (source_event_id, target_code) DO NOTHING`,
      [evt.facilityId, evt.targetCode, evt.type, title, evt.aggregateId, evt.eventId]);
  },
};
