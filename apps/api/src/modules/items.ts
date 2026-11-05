// Adm4a — item master. Demonstrates the Phase 1 write pattern:
// authorize -> idempotency claim -> business row -> outbox event -> audit row, all in one transaction.
import { EVENT_TYPES, ItemCreate } from '@mohan/shared';
import type { FastifyInstance } from 'fastify';
import { badRequest, conflict, isUniqueViolation, notFound } from '../lib/errors.js';
import { appendAudit, auditFromCtx } from '../platform/audit.js';
import { requirePermission } from '../platform/authz.js';
import { idempotent, requireIdempotencyKey } from '../platform/idempotency.js';
import { emit } from '../platform/outbox.js';
import type { Deps } from '../app.js';

const COLS = `id, code, name, item_type AS "itemType", base_unit AS "baseUnit", storage,
  reorder_level::text AS "reorderLevel", status, version, created_at AS "createdAt"`;

export function registerItemRoutes(app: FastifyInstance, { db }: Deps) {
  app.get('/v1/items', async req => {
    const ctx = req.ctx!;
    await requirePermission(db, ctx, 'Adm4a:item.read', { type: 'item' });
    const rows = (await db.query(`SELECT ${COLS} FROM item WHERE facility_id = $1 ORDER BY code LIMIT 500`, [ctx.facilityId])).rows;
    return { items: rows };
  });

  app.get<{ Params: { id: string } }>('/v1/items/:id', async req => {
    const ctx = req.ctx!;
    await requirePermission(db, ctx, 'Adm4a:item.read', { type: 'item', id: req.params.id });
    if (!/^[0-9a-f-]{36}$/i.test(req.params.id)) throw notFound('Item');
    // Facility scope is part of the WHERE clause: another facility's item is indistinguishable from a missing one.
    const row = (await db.query(`SELECT ${COLS} FROM item WHERE id = $1 AND facility_id = $2`, [req.params.id, ctx.facilityId])).rows[0];
    if (!row) throw notFound('Item');
    return row;
  });

  app.post('/v1/items', async (req, reply) => {
    const ctx = req.ctx!;
    await requirePermission(db, ctx, 'Adm4a:item.create', { type: 'item' });
    const key = requireIdempotencyKey(req.headers['idempotency-key']);
    const parsed = ItemCreate.safeParse(req.body);
    if (!parsed.success) throw badRequest('Invalid item', parsed.error.issues);
    const input = parsed.data;

    try {
      const res = await idempotent(db, ctx, key, 'item.create', input, async q => {
        const item = (await q.query<any>(
          `INSERT INTO item (facility_id, code, name, item_type, base_unit, storage, reorder_level, created_by)
           VALUES ($1,$2,$3,$4,$5,$6,$7,$8) RETURNING ${COLS}`,
          [ctx.facilityId, input.code, input.name, input.itemType, input.baseUnit, input.storage ?? null, input.reorderLevel ?? null, ctx.user.id],
        )).rows[0];
        await emit(q, ctx, {
          type: EVENT_TYPES.ItemCreated, aggregateType: 'item', aggregateId: item.id, aggregateVersion: 1,
          originCode: 'Adm4a', payload: { itemId: item.id, code: item.code, itemType: item.itemType },
        });
        await appendAudit(q, auditFromCtx(ctx, { action: 'item.create', outcome: 'success', resourceType: 'item', resourceId: item.id }));
        return { status: 201, body: item };
      });
      reply.header('idempotent-replayed', String(res.replayed));
      return reply.code(res.status).send(res.body);
    } catch (e) {
      if (isUniqueViolation(e)) throw conflict('duplicate_item_code', `Item code ${input.code} already exists at this facility`);
      throw e;
    }
  });
}
