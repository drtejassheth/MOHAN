// The only bridge between the sandboxed renderer and the network. Every operation is allowlisted,
// argument-validated, and mapped to a fixed API route. The renderer never sees the session token,
// never chooses a URL, and cannot reach arbitrary endpoints. Pure module: no Electron imports (testable).
import { z } from 'zod';

const uuid = z.uuid();
const code = z.string().regex(/^(Med|Mnt|Adm|Edu)[1-4][a-d]$/);
const patientRef = z.string().regex(/^[A-Za-z0-9-]{1,64}$/);

export const OPS = {
  'auth.facilities': { args: z.object({}).strict(), auth: false },
  'auth.login': { args: z.object({ username: z.string().min(1).max(64), password: z.string().min(1).max(256), facilityCode: z.string().min(1).max(32) }).strict(), auth: false },
  'auth.logout': { args: z.object({}).strict(), auth: true },
  'me': { args: z.object({}).strict(), auth: true },
  'catalog': { args: z.object({}).strict(), auth: true },
  'health': { args: z.object({}).strict(), auth: false },
  'items.list': { args: z.object({}).strict(), auth: true },
  'items.create': { args: z.object({ idempotencyKey: uuid, item: z.record(z.string(), z.unknown()) }).strict(), auth: true },
  'tasks.list': { args: z.object({ targetCode: code.optional() }).strict(), auth: true },
  'tasks.create': { args: z.object({ idempotencyKey: uuid, task: z.record(z.string(), z.unknown()) }).strict(), auth: true },
  'tasks.transition': { args: z.object({ id: uuid, to: z.string().max(20), expectedVersion: z.number().int().positive(), reason: z.string().max(500).optional() }).strict(), auth: true },
  'tasks.history': { args: z.object({ id: uuid }).strict(), auth: true },
  'notifications.list': { args: z.object({}).strict(), auth: true },
  'audit.list': { args: z.object({ limit: z.number().int().min(1).max(500).optional() }).strict(), auth: true },
  'audit.verify': { args: z.object({}).strict(), auth: true },
  'outbox.list': { args: z.object({}).strict(), auth: true },
  'breakGlass.request': { args: z.object({ patientRef, reason: z.string().max(500), minutes: z.number().int().optional() }).strict(), auth: true },
  'breakGlass.reviews': { args: z.object({}).strict(), auth: true },
  'breakGlass.review': { args: z.object({ id: uuid, outcome: z.string().max(32), note: z.string().max(1000) }).strict(), auth: true },
  'chart.open': { args: z.object({ patientRef }).strict(), auth: true },
} as const;

export type OpName = keyof typeof OPS;
export type OpArgs<K extends OpName> = z.infer<(typeof OPS)[K]['args']>;

export interface HttpRequest { method: 'GET' | 'POST'; path: string; body?: unknown; headers?: Record<string, string> }

export function toHttp(op: OpName, a: any): HttpRequest {
  switch (op) {
    case 'auth.facilities': return { method: 'GET', path: '/v1/auth/facilities' };
    case 'auth.login': return { method: 'POST', path: '/v1/auth/login', body: a };
    case 'auth.logout': return { method: 'POST', path: '/v1/auth/logout' };
    case 'me': return { method: 'GET', path: '/v1/me' };
    case 'catalog': return { method: 'GET', path: '/v1/catalog' };
    case 'health': return { method: 'GET', path: '/v1/health' };
    case 'items.list': return { method: 'GET', path: '/v1/items' };
    case 'items.create': return { method: 'POST', path: '/v1/items', body: a.item, headers: { 'idempotency-key': a.idempotencyKey } };
    case 'tasks.list': return { method: 'GET', path: a.targetCode ? `/v1/tasks?targetCode=${a.targetCode}` : '/v1/tasks' };
    case 'tasks.create': return { method: 'POST', path: '/v1/tasks', body: a.task, headers: { 'idempotency-key': a.idempotencyKey } };
    case 'tasks.transition': return { method: 'POST', path: `/v1/tasks/${a.id}/transition`, body: { to: a.to, expectedVersion: a.expectedVersion, reason: a.reason } };
    case 'tasks.history': return { method: 'GET', path: `/v1/tasks/${a.id}/history` };
    case 'notifications.list': return { method: 'GET', path: '/v1/notifications' };
    case 'audit.list': return { method: 'GET', path: `/v1/audit?limit=${a.limit ?? 100}` };
    case 'audit.verify': return { method: 'GET', path: '/v1/audit/verify' };
    case 'outbox.list': return { method: 'GET', path: '/v1/outbox' };
    case 'breakGlass.request': return { method: 'POST', path: '/v1/break-glass', body: a };
    case 'breakGlass.reviews': return { method: 'GET', path: '/v1/break-glass/reviews' };
    case 'breakGlass.review': return { method: 'POST', path: `/v1/break-glass/${a.id}/review`, body: { outcome: a.outcome, note: a.note } };
    case 'chart.open': return { method: 'GET', path: `/v1/chart/${encodeURIComponent(a.patientRef)}` };
  }
}

export type InvokeResult<T = any> =
  | { ok: true; status: number; data: T }
  | { ok: false; status: number; error: { code: string; message: string; correlationId?: string; details?: unknown } };

/** Validate an untrusted renderer message. Returns null for anything not on the allowlist. */
export function parseInvoke(msg: unknown): { op: OpName; args: any } | null {
  if (typeof msg !== 'object' || msg === null) return null;
  const { op, args } = msg as { op?: unknown; args?: unknown };
  if (typeof op !== 'string' || !Object.prototype.hasOwnProperty.call(OPS, op)) return null;
  const parsed = OPS[op as OpName].args.safeParse(args ?? {});
  return parsed.success ? { op: op as OpName, args: parsed.data } : null;
}

/** Only our packaged renderer origin may call into the main process. */
export function isTrustedSender(frameUrl: string | undefined): boolean {
  if (!frameUrl) return false;
  try {
    const u = new URL(frameUrl);
    return u.protocol === 'app:' && u.host === 'mohan';
  } catch {
    return false;
  }
}

export interface ConnectionStatus {
  connected: boolean;
  lastOkAt: string | null;
  lastCheckAt: string;
  error: string | null;
  health: { status: string; outbox: { pending: number; retrying: number; deadLettered: number }; database: { kind: string } } | null;
  apiBase: string;
}
