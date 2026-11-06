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
  // Med1a — ED registration, triage, flow
  'Med1a:board.view': 'View the ED board and ED episodes',
  'Med1a:episode.register': 'Register ED arrivals (incl. unknown patients)',
  'Med1a:triage.record': 'Record triage assessments',
  'Med1a:episode.update': 'Move ED patients between areas/status, assign doctor, record checklists',
  'Med1a:disposition.record': 'Record ED disposition',
  // Med1b — trauma
  'Med1b:trauma.record': 'Record trauma assessments',
  'Med1b:mtp.activate': 'Activate / deactivate the massive transfusion protocol',
  // Med1c — burns
  'Med1c:burn.assess': 'Record burn assessments and fluid estimates',
  'Med1c:fluid.authorize': 'Authorize a burn fluid plan as an order',
  'Med1c:fluid.record': 'Record fluid administration',
  // Med1d — code runner
  'Med1d:code.run': 'Start and document resuscitation (code) events',
  // Edu3d — clinical content governance
  'Edu3d:content.read': 'Read the clinical protocol registry',
  'Edu3d:content.approve': 'Approve or retire clinical protocol versions',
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
