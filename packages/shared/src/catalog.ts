// The fixed MOHAN ring taxonomy: 4 rings x 4 divisions x 4 subdivisions (a-d).
// Source of truth: taxonomy/catalog.json (validated by scripts/validate-taxonomy.mjs
// and by database constraints in apps/api migrations).
import raw from '../../../taxonomy/catalog.json' with { type: 'json' };

export type RingCode = 'Med' | 'Mnt' | 'Adm' | 'Edu';

/** name = plain-language display name; formalName = specification title (requirements tracing). */
export interface Subdivision { code: string; name: string; formalName: string; phase: number }
export interface Division { code: string; name: string; formalName: string; subdivisions: Subdivision[] }
export interface Ring { code: RingCode; name: string; divisions: Division[] }

export const RING_CATALOG_VERSION: string = raw.catalogVersion;
export const RINGS: Ring[] = raw.rings as Ring[];

export const SUBDIVISIONS: (Subdivision & { ring: RingCode; division: string })[] = RINGS.flatMap(r =>
  r.divisions.flatMap(d => d.subdivisions.map(s => ({ ...s, ring: r.code, division: d.code }))),
);

const SUB_CODE_RE = /^(Med|Mnt|Adm|Edu)[1-4][a-d]$/;
const subCodes = new Set(SUBDIVISIONS.map(s => s.code));

export function isSubdivisionCode(code: string): boolean {
  return SUB_CODE_RE.test(code) && subCodes.has(code);
}
