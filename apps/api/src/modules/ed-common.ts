// Shared helpers for the Medical-ring emergency modules.
import type { Queryable } from '../db/db.js';
import { ApiError, conflict, notFound } from '../lib/errors.js';
import type { RequestContext } from '../platform/context.js';

const UUID_RE = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
export const isUuid = (s: string) => UUID_RE.test(s);

export interface EpisodeRow {
  id: string; facility_id: string; patient_id: string; episode_no: string; status: string; area: string;
  triage_category: string | null; presentation: string; mlc: boolean; version: number; arrival_at: Date;
  patient_label: string; uhid: string; age_estimate_years: string | null; sex_admin: string;
}

/** Facility-scoped load; another facility's episode is indistinguishable from a missing one. */
export async function loadEpisode(q: Queryable, ctx: RequestContext, id: string, lock = false): Promise<EpisodeRow> {
  if (!isUuid(id)) throw notFound('ED episode');
  const row = (await q.query<EpisodeRow>(
    `SELECT e.*, p.uhid, p.age_estimate_years, p.sex_admin,
            COALESCE(p.given_name || COALESCE(' ' || p.family_name, ''), p.alias) AS patient_label
       FROM ed_episode e JOIN patient p ON p.id = e.patient_id
      WHERE e.id = $1 AND e.facility_id = $2 ${lock ? 'FOR UPDATE OF e' : ''}`, [id, ctx.facilityId])).rows[0];
  if (!row) throw notFound('ED episode');
  return row;
}

export function assertOpen(ep: EpisodeRow) {
  if (ep.status === 'departed') throw new ApiError(409, 'episode_closed', 'This ED episode has ended; corrections require an addendum');
}

export function assertVersion(ep: { version: number }, expected: number) {
  if (ep.version !== expected) throw conflict('version_conflict', 'The episode was updated by someone else; reload and retry', { currentVersion: ep.version });
}

export async function contentStatus(q: Queryable, code: string, version: string): Promise<string> {
  return (await q.query<{ status: string }>('SELECT status FROM clinical_content_version WHERE code = $1 AND version = $2', [code, version])).rows[0]?.status ?? 'unknown';
}

export async function nextSeq(q: Queryable, facilityId: string, name: string): Promise<number> {
  const r = await q.query<{ v: string }>(
    `INSERT INTO id_sequence (facility_id, name, next_value) VALUES ($1, $2, 2)
     ON CONFLICT (facility_id, name) DO UPDATE SET next_value = id_sequence.next_value + 1
     RETURNING next_value - 1 AS v`, [facilityId, name]);
  return Number(r.rows[0]!.v);
}

/** Timestamps entered by staff: not more than 5 min in the future, not more than 7 days in the past. */
export function plausibleTime(iso: string | undefined | null, label: string): string | null {
  if (!iso) return null;
  const t = Date.parse(iso);
  if (!Number.isFinite(t)) throw new ApiError(400, 'validation_failed', `${label} is not a valid time`);
  if (t > Date.now() + 5 * 60_000) throw new ApiError(400, 'validation_failed', `${label} cannot be in the future`);
  if (t < Date.now() - 7 * 86_400_000) throw new ApiError(400, 'validation_failed', `${label} is more than 7 days ago`);
  return new Date(t).toISOString();
}
