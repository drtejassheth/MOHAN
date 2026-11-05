import { z } from 'zod';

const subdivisionCode = z.string().regex(/^(Med|Mnt|Adm|Edu)[1-4][a-d]$/, 'must be a ring subdivision code like Adm4c');

export const LoginRequest = z.object({
  username: z.string().min(1).max(64),
  password: z.string().min(1).max(256),
  facilityCode: z.string().min(1).max(32),
});
export type LoginRequest = z.infer<typeof LoginRequest>;

export const ITEM_TYPES = ['drug', 'consumable', 'implant', 'cssd_consumable', 'kitchen', 'spare', 'other'] as const;

export const ItemCreate = z.object({
  code: z.string().regex(/^[A-Z0-9][A-Z0-9-]{1,31}$/, 'uppercase letters, digits and hyphens'),
  name: z.string().trim().min(2).max(200),
  itemType: z.enum(ITEM_TYPES),
  baseUnit: z.string().trim().min(1).max(20),
  storage: z.string().trim().max(200).optional(),
  reorderLevel: z.string().regex(/^\d{1,9}(\.\d{1,3})?$/, 'non-negative decimal, max 3 places').optional(),
});
export type ItemCreate = z.infer<typeof ItemCreate>;

// ---- Cross-ring task state machine (FLOW-01) ----
export const TASK_STATES = ['requested', 'accepted', 'in_progress', 'completed', 'failed', 'cancelled', 'compensated'] as const;
export type TaskState = (typeof TASK_STATES)[number];

export const TASK_TRANSITIONS: Record<TaskState, readonly TaskState[]> = {
  requested: ['accepted', 'cancelled'],
  accepted: ['in_progress', 'cancelled'],
  in_progress: ['completed', 'failed', 'cancelled'],
  failed: ['compensated', 'in_progress'],
  completed: [],
  cancelled: [],
  compensated: [],
};
/** Transitions that must carry a reason. */
export const TASK_REASON_REQUIRED: readonly TaskState[] = ['failed', 'cancelled', 'compensated'];

export const TaskCreate = z.object({
  originCode: subdivisionCode,
  targetCode: subdivisionCode,
  title: z.string().trim().min(3).max(200),
  priority: z.enum(['routine', 'urgent', 'emergency']).default('routine'),
});
export type TaskCreate = z.infer<typeof TaskCreate>;

export const TaskTransition = z.object({
  to: z.enum(TASK_STATES),
  expectedVersion: z.number().int().positive(),
  reason: z.string().trim().max(500).optional(),
});
export type TaskTransition = z.infer<typeof TaskTransition>;

export const BreakGlassRequest = z.object({
  reason: z.string().trim().min(10, 'describe the emergency (min 10 chars)').max(500),
  patientRef: z.string().trim().min(1).max(64),
  minutes: z.number().int().min(5).max(60).default(30),
});
export type BreakGlassRequest = z.infer<typeof BreakGlassRequest>;

export const BreakGlassReview = z.object({
  outcome: z.enum(['appropriate', 'inappropriate', 'needs_followup']),
  note: z.string().trim().min(3).max(1000),
});

export interface ApiErrorBody {
  error: { code: string; message: string; correlationId: string; details?: unknown };
}
