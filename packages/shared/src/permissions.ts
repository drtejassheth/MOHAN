// Permission codes are prefixed with their owning ring subdivision.
// The server is the only enforcement point; the client uses this list for display only.

export const PERMISSIONS = {
  // Adm3a — identity & access
  'Adm3a:breakglass.request': 'Request time-limited emergency clinical access',
  'Adm3a:breakglass.review': 'Review break-glass events after the fact',
  // Adm3c — platform tasks, health
  'Adm3c:task.create': 'Create cross-ring tasks',
  'Adm3c:task.read_all': 'Read tasks for every subdivision',
  'Adm3c:outbox.read': 'View integration/outbox queue status',
  // Adm3d — audit
  'Adm3d:audit.read': 'Read the audit log',
  // Adm4a — item & vendor masters
  'Adm4a:item.read': 'Read item master',
  'Adm4a:item.create': 'Create item master records',
  // Med2a — clinical chart (Phase 2 placeholder; used to exercise break-glass policy)
  'Med2a:chart.read': 'Read clinical chart of assigned patients',
} as const;

export type PermissionCode = keyof typeof PERMISSIONS;

/** Permissions a break-glass grant may temporarily confer (clinical read only). */
export const BREAK_GLASS_ELIGIBLE: readonly PermissionCode[] = ['Med2a:chart.read'];

/**
 * Queue permissions are derived per subdivision: `<code>:queue.view` and `<code>:queue.work`.
 * They are stored as ordinary permission rows so roles can be granted queue access per subdivision.
 */
export function queuePermission(subdivisionCode: string, kind: 'view' | 'work'): string {
  return `${subdivisionCode}:queue.${kind}`;
}
