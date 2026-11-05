import { BREAK_GLASS_ELIGIBLE, type PermissionCode } from '@mohan/shared';
import { forbidden } from '../lib/errors.js';

export interface ActiveBreakGlass { id: string; patientRef: string; permissions: string[]; expiresAt: string }

/** Server-side request context. Built only from the authenticated session — never from client claims. */
export interface RequestContext {
  correlationId: string;
  user: { id: string; username: string; displayName: string };
  orgId: string;
  facilityId: string;
  facilityCode: string;
  sessionId: string;
  roles: string[];
  permissions: Set<string>;
  breakGlass: ActiveBreakGlass[];
}

export interface AuthzDecision { allowed: boolean; viaBreakGlass?: ActiveBreakGlass }

/**
 * Default-deny policy check. Break-glass only extends eligible clinical-read permissions,
 * and only for the specific patient named in the grant.
 */
export function decide(ctx: RequestContext, perm: PermissionCode | string, patientRef?: string): AuthzDecision {
  if (ctx.permissions.has(perm)) return { allowed: true };
  if (patientRef && (BREAK_GLASS_ELIGIBLE as readonly string[]).includes(perm)) {
    const now = Date.now();
    const g = ctx.breakGlass.find(
      b => b.patientRef === patientRef && b.permissions.includes(perm) && Date.parse(b.expiresAt) > now,
    );
    if (g) return { allowed: true, viaBreakGlass: g };
  }
  return { allowed: false };
}

export function has(ctx: RequestContext, perm: string): boolean {
  return ctx.permissions.has(perm);
}

export function assertAllowed(d: AuthzDecision, perm: string): void {
  if (!d.allowed) throw forbidden(`Missing permission ${perm}`);
}
