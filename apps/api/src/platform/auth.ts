// Adm3a — sessions. Phase 1 uses a DEV-LOCAL identity provider (username + scrypt password) so the
// platform can run without an IdP. Production must replace login() with OIDC authorization-code + PKCE;
// session resolution, scope and permission loading below stay the same.
import type { Db } from '../db/db.js';
import { newToken, sha256, verifyPassword } from '../lib/crypto.js';
import { ApiError, unauthenticated } from '../lib/errors.js';
import { appendAudit, auditFromCtx, auditStandalone } from './audit.js';
import type { RequestContext } from './context.js';

export const SESSION_ABSOLUTE_MINUTES = 8 * 60;
export const SESSION_IDLE_MINUTES = 30;
export const MAX_FAILED_LOGINS = 5;
export const IDENTITY_PROVIDER = 'dev-local' as const;

export interface LoginResult {
  token: string;
  expiresAt: string;
  identityProvider: typeof IDENTITY_PROVIDER;
  user: { id: string; username: string; displayName: string };
  facility: { code: string; name: string };
}

export async function login(
  db: Db,
  input: { username: string; password: string; facilityCode: string; client?: string },
  correlationId: string,
): Promise<LoginResult> {
  const fail = async (reason: string, userId?: string, orgId?: string, facilityId?: string, status = 401) => {
    await auditStandalone(db, {
      action: 'auth.login', outcome: 'denied', reason, correlationId, orgId, facilityId,
      actor: { type: userId ? 'user' : 'anonymous', id: userId }, details: { username: input.username.slice(0, 64) },
    });
    // Same message for unknown user / bad password / locked, to avoid account enumeration.
    throw status === 403
      ? new ApiError(403, 'no_facility_access', 'You have no role at this facility')
      : new ApiError(401, 'invalid_credentials', 'Invalid username, password or facility');
  };

  const fac = (await db.query<{ id: string; org_id: string; code: string; name: string }>(
    'SELECT id, org_id, code, name FROM facility WHERE code = $1', [input.facilityCode])).rows[0];
  if (!fac) return fail('unknown_facility');

  const user = (await db.query<{ id: string; username: string; display_name: string; password_hash: string | null; status: string; failed_logins: number }>(
    'SELECT id, username, display_name, password_hash, status, failed_logins FROM app_user WHERE org_id = $1 AND lower(username) = lower($2)',
    [fac.org_id, input.username])).rows[0];
  if (!user) return fail('unknown_user', undefined, fac.org_id, fac.id);
  if (user.status !== 'active') return fail(`user_${user.status}`, user.id, fac.org_id, fac.id);

  if (!(await verifyPassword(input.password, user.password_hash))) {
    await db.query(
      `UPDATE app_user SET failed_logins = failed_logins + 1,
         status = CASE WHEN failed_logins + 1 >= $2 THEN 'locked' ELSE status END WHERE id = $1`,
      [user.id, MAX_FAILED_LOGINS]);
    return fail('bad_password', user.id, fac.org_id, fac.id);
  }

  const hasRole = (await db.query(
    `SELECT 1 FROM user_role WHERE user_id = $1 AND facility_id = $2 AND valid_from <= now() AND (valid_to IS NULL OR valid_to > now())`,
    [user.id, fac.id])).rows.length > 0;
  if (!hasRole) return fail('no_role_at_facility', user.id, fac.org_id, fac.id, 403);

  const token = newToken();
  const expiresAt = new Date(Date.now() + SESSION_ABSOLUTE_MINUTES * 60_000).toISOString();
  await db.tx(async q => {
    await q.query('UPDATE app_user SET failed_logins = 0 WHERE id = $1', [user.id]);
    const s = await q.query<{ id: string }>(
      'INSERT INTO session (token_hash, user_id, facility_id, client, expires_at) VALUES ($1,$2,$3,$4,$5) RETURNING id',
      [sha256(token), user.id, fac.id, input.client ?? null, expiresAt]);
    await appendAudit(q, {
      action: 'auth.login', outcome: 'success', correlationId, orgId: fac.org_id, facilityId: fac.id,
      actor: { type: 'user', id: user.id, sessionId: s.rows[0]!.id }, details: { identityProvider: IDENTITY_PROVIDER },
    });
  });
  return {
    token, expiresAt, identityProvider: IDENTITY_PROVIDER,
    user: { id: user.id, username: user.username, displayName: user.display_name },
    facility: { code: fac.code, name: fac.name },
  };
}

/** Resolve a bearer token into a RequestContext, enforcing absolute and idle expiry. */
export async function resolveSession(db: Db, token: string | undefined, correlationId: string): Promise<RequestContext> {
  if (!token) throw unauthenticated();
  const s = (await db.query<any>(
    `SELECT s.id, s.user_id, s.facility_id, s.expires_at, s.last_seen_at, s.revoked_at,
            u.username, u.display_name, u.status, f.org_id, f.code AS facility_code
       FROM session s JOIN app_user u ON u.id = s.user_id JOIN facility f ON f.id = s.facility_id
      WHERE s.token_hash = $1`, [sha256(token)])).rows[0];
  const now = Date.now();
  if (!s || s.revoked_at || s.status !== 'active') throw unauthenticated('Session invalid');
  if (new Date(s.expires_at).getTime() <= now) throw unauthenticated('Session expired');
  if (new Date(s.last_seen_at).getTime() + SESSION_IDLE_MINUTES * 60_000 <= now) {
    await db.query('UPDATE session SET revoked_at = now() WHERE id = $1', [s.id]);
    throw unauthenticated('Session locked after inactivity');
  }
  await db.query('UPDATE session SET last_seen_at = now() WHERE id = $1', [s.id]);

  const roles = (await db.query<{ role_code: string }>(
    `SELECT role_code FROM user_role WHERE user_id = $1 AND facility_id = $2
        AND valid_from <= now() AND (valid_to IS NULL OR valid_to > now())`, [s.user_id, s.facility_id])).rows.map(r => r.role_code);
  const perms = roles.length
    ? (await db.query<{ permission_code: string }>(
        'SELECT DISTINCT permission_code FROM role_permission WHERE role_code = ANY($1)', [roles])).rows.map(r => r.permission_code)
    : [];
  const bg = (await db.query<any>(
    `SELECT id, patient_ref, permissions, expires_at FROM break_glass_grant
      WHERE user_id = $1 AND facility_id = $2 AND revoked_at IS NULL AND expires_at > now()`, [s.user_id, s.facility_id])).rows;

  return {
    correlationId,
    user: { id: s.user_id, username: s.username, displayName: s.display_name },
    orgId: s.org_id,
    facilityId: s.facility_id,
    facilityCode: s.facility_code,
    sessionId: s.id,
    roles,
    permissions: new Set(perms),
    breakGlass: bg.map(b => ({ id: b.id, patientRef: b.patient_ref, permissions: b.permissions, expiresAt: new Date(b.expires_at).toISOString() })),
  };
}

export async function logout(db: Db, ctx: RequestContext): Promise<void> {
  await db.tx(async q => {
    await q.query('UPDATE session SET revoked_at = now() WHERE id = $1 AND revoked_at IS NULL', [ctx.sessionId]);
    await appendAudit(q, auditFromCtx(ctx, { action: 'auth.logout', outcome: 'success' }));
  });
}
