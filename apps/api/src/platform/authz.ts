import type { Db } from '../db/db.js';
import { forbidden } from '../lib/errors.js';
import { auditFromCtx, auditStandalone } from './audit.js';
import { decide, type AuthzDecision, type RequestContext } from './context.js';

/** Enforce a permission on the server, auditing every denial. */
export async function requirePermission(
  db: Db, ctx: RequestContext, perm: string,
  resource?: { type: string; id?: string; patientRef?: string },
): Promise<AuthzDecision> {
  const d = decide(ctx, perm, resource?.patientRef);
  if (!d.allowed) {
    await auditStandalone(db, auditFromCtx(ctx, {
      action: 'authz.check', outcome: 'denied', resourceType: resource?.type, resourceId: resource?.id ?? resource?.patientRef,
      details: { permission: perm },
    }));
    throw forbidden(`Missing permission ${perm}`);
  }
  return d;
}
