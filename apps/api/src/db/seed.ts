// SYNTHETIC development seed. No real patients, staff or hospital data.
// Dev-local accounts below exist only for development/CI; production uses OIDC (Adm3a).
import { CHECKLISTS, CONTENT, PERMISSIONS, RINGS, SUBDIVISIONS, queuePermission } from '@mohan/shared';
import { hashPassword } from '../lib/crypto.js';
import type { Db } from './db.js';

/** Shared password for all synthetic dev accounts. Never use outside a local/dev environment. */
export const DEV_PASSWORD = 'mohan-dev-only-2026';

const q = (codes: string[], kinds: ('view' | 'work')[] = ['view', 'work']) => codes.flatMap(c => kinds.map(k => queuePermission(c, k)));

const ED_CORE = ['Med1a:board.view', 'Med1a:episode.register', 'Med1a:triage.record', 'Med1a:episode.update',
  'Med1b:trauma.record', 'Med1c:burn.assess', 'Med1c:fluid.record', 'Med1d:code.run', 'Edu3d:content.read'];

export const ROLES: Record<string, { name: string; description: string; permissions: string[] }> = {
  front_office: { name: 'Registration / front office', description: 'Registration, appointments, ADT logistics',
    permissions: ['Adm3c:task.create', 'Med1a:board.view', 'Med1a:episode.register', ...q(['Adm1a'])] },
  doctor: { name: 'Doctor', description: 'Assigned clinical care incl. emergency department',
    permissions: ['Med2a:chart.read', 'Adm3a:breakglass.request', 'Adm3c:task.create', ...ED_CORE,
      'Med1a:disposition.record', 'Med1b:mtp.activate', 'Med1c:fluid.authorize',
      ...q(['Med1a', 'Med1b', 'Med1c', 'Med1d', 'Med2a', 'Med3a', 'Med3b'])] },
  nurse: { name: 'Nurse', description: 'Triage, observations, fluids, code documentation (no standing chart-wide read)',
    permissions: ['Adm3a:breakglass.request', 'Adm3c:task.create', ...ED_CORE, ...q(['Med1a', 'Med1b', 'Med1c', 'Med1d', 'Med3a'])] },
  clinical_governance: { name: 'Clinical governance lead', description: 'Reviews and approves clinical protocol versions',
    permissions: ['Edu3d:content.read', 'Edu3d:content.approve', 'Adm3c:task.create', ...q(['Edu3d'])] },
  blood_bank: { name: 'Blood bank officer', description: 'Blood component requests and issue (Med4c)',
    permissions: ['Adm3c:task.create', ...q(['Med4c'])] },
  mrd: { name: 'Medical records / MLC officer', description: 'Medico-legal case work (Adm1b)',
    permissions: ['Adm3c:task.create', ...q(['Adm1b'])] },
  // DEVELOPMENT ONLY: every permission, for walking through the whole app. Breaks separation of duties by design,
  // so it is only seeded into development databases (see server.ts: PGlite or MOHAN_SEED=1). Never grant in production.
  dev_master: { name: 'DEV master (all permissions)', description: 'Development walk-through account — not for production',
    permissions: [...Object.keys(PERMISSIONS), ...SUBDIVISIONS.flatMap(s => [queuePermission(s.code, 'view'), queuePermission(s.code, 'work')])] },
  storekeeper: { name: 'Stores / inventory', description: 'Item masters and stock',
    permissions: ['Adm4a:item.read', 'Adm4a:item.create', 'Adm3c:task.create', ...q(['Adm4a', 'Adm4c', 'Adm4d'])] },
  housekeeping_supervisor: { name: 'Housekeeping supervisor', description: 'Cleaning and bed turnaround',
    permissions: ['Adm3c:task.create', ...q(['Mnt3a'])] },
  auditor: { name: 'Auditor', description: 'Audit review and break-glass review; no clinical content',
    permissions: ['Adm3d:audit.read', 'Adm3a:breakglass.review', ...q(['Adm3d'], ['view'])] },
  sysadmin: { name: 'System administrator', description: 'Technical administration; no automatic clinical access',
    permissions: ['Adm3c:task.read_all', 'Adm3c:task.create', 'Adm3c:outbox.read', ...q(['Adm3a', 'Adm3c'])] },
};

export const DEV_USERS: { username: string; displayName: string; roles: { role: string; facility: string }[] }[] = [
  { username: 'admin.demo', displayName: 'Demo System Admin', roles: [{ role: 'sysadmin', facility: 'FAC-01' }] },
  { username: 'auditor.demo', displayName: 'Demo Auditor', roles: [{ role: 'auditor', facility: 'FAC-01' }] },
  { username: 'dr.demo', displayName: 'Dr Demo Physician', roles: [{ role: 'doctor', facility: 'FAC-01' }] },
  { username: 'nurse.demo', displayName: 'Demo Staff Nurse', roles: [{ role: 'nurse', facility: 'FAC-01' }] },
  { username: 'store.demo', displayName: 'Demo Storekeeper', roles: [{ role: 'storekeeper', facility: 'FAC-01' }] },
  { username: 'hk.demo', displayName: 'Demo Housekeeping Supervisor', roles: [{ role: 'housekeeping_supervisor', facility: 'FAC-01' }] },
  { username: 'front.demo', displayName: 'Demo Front Office', roles: [{ role: 'front_office', facility: 'FAC-01' }] },
  { username: 'store.sat', displayName: 'Satellite Storekeeper', roles: [{ role: 'storekeeper', facility: 'FAC-02' }] },
  { username: 'dr2.demo', displayName: 'Dr Second Physician', roles: [{ role: 'doctor', facility: 'FAC-01' }] },
  { username: 'cmo.demo', displayName: 'Demo Clinical Governance Lead', roles: [{ role: 'clinical_governance', facility: 'FAC-01' }] },
  { username: 'bb.demo', displayName: 'Demo Blood Bank Officer', roles: [{ role: 'blood_bank', facility: 'FAC-01' }] },
  { username: 'mrd.demo', displayName: 'Demo MLC Officer', roles: [{ role: 'mrd', facility: 'FAC-01' }] },
  { username: 'master.demo', displayName: 'DEV Master (all access)', roles: [{ role: 'dev_master', facility: 'FAC-01' }, { role: 'dev_master', facility: 'FAC-02' }] },
];

/** Register every clinical content version from the shared registry (approval state is never overwritten). */
export async function seedClinicalContent(db: Db): Promise<void> {
  await db.tx(async t => {
    for (const c of CONTENT) {
      await t.query(
        `INSERT INTO clinical_content_version (code, version, title, owner_code, kind, status) VALUES ($1,$2,$3,$4,$5,$6)
         ON CONFLICT (code, version) DO UPDATE SET title = EXCLUDED.title`,
        [c.code, c.version, c.title, c.ownerCode, c.kind, c.version === '0.0.0' ? 'not_configured' : 'in_review']);
    }
    for (const c of CHECKLISTS) {
      await t.query(
        `INSERT INTO clinical_content_version (code, version, title, owner_code, kind, status) VALUES ($1,$2,$3,$4,'checklist','in_review')
         ON CONFLICT (code, version) DO NOTHING`, [c.code, c.version, c.title, c.ownerCode]);
    }
  });
}

/** Additive: creates any missing dev users and role grants (safe on an existing dev database). */
export async function ensureDevUsers(db: Db): Promise<void> {
  const org = (await db.query<{ id: string }>(`SELECT id FROM organization WHERE code = 'MOHAN-DEMO'`)).rows[0];
  if (!org) return;
  const fac = new Map((await db.query<{ id: string; code: string }>('SELECT id, code FROM facility WHERE org_id = $1', [org.id])).rows.map(f => [f.code, f.id]));
  let pwHash: string | null = null;
  for (const u of DEV_USERS) {
    let id = (await db.query<{ id: string }>('SELECT id FROM app_user WHERE org_id = $1 AND lower(username) = lower($2)', [org.id, u.username])).rows[0]?.id;
    if (!id) {
      pwHash ??= await hashPassword(DEV_PASSWORD);
      id = (await db.query<{ id: string }>('INSERT INTO app_user (org_id, username, display_name, password_hash) VALUES ($1,$2,$3,$4) RETURNING id',
        [org.id, u.username, u.displayName, pwHash])).rows[0]!.id;
    }
    for (const r of u.roles) {
      await db.query('INSERT INTO user_role (user_id, role_code, facility_id) VALUES ($1,$2,$3) ON CONFLICT DO NOTHING', [id, r.role, fac.get(r.facility)]);
    }
  }
}

/** Load the ring catalog from shared/taxonomy into the constrained tables, then verify completeness. */
export async function seedCatalog(db: Db): Promise<void> {
  await db.tx(async t => {
    for (const [ri, r] of RINGS.entries()) {
      await t.query('INSERT INTO ring (code, ordinal, name) VALUES ($1,$2,$3) ON CONFLICT (code) DO UPDATE SET name = EXCLUDED.name',
        [r.code, ri + 1, r.name]);
      for (const [di, d] of r.divisions.entries()) {
        await t.query(`INSERT INTO ring_division (code, ring_code, ordinal, name) VALUES ($1,$2,$3,$4)
                       ON CONFLICT (code) DO UPDATE SET name = EXCLUDED.name`, [d.code, r.code, di + 1, d.name]);
        for (const s of d.subdivisions) {
          await t.query(`INSERT INTO ring_subdivision (code, division_code, letter, name, phase) VALUES ($1,$2,$3,$4,$5)
                         ON CONFLICT (code) DO UPDATE SET name = EXCLUDED.name, phase = EXCLUDED.phase`,
            [s.code, d.code, s.code.slice(-1), s.name, s.phase]);
        }
      }
    }
    await t.query('SELECT mohan_validate_catalog()');
  });
}

export async function seedPermissions(db: Db): Promise<void> {
  await db.tx(async t => {
    for (const [code, description] of Object.entries(PERMISSIONS)) {
      await t.query(`INSERT INTO permission (code, owner_code, description) VALUES ($1,$2,$3)
                     ON CONFLICT (code) DO UPDATE SET description = EXCLUDED.description`, [code, code.split(':')[0], description]);
    }
    for (const s of SUBDIVISIONS) {
      for (const k of ['view', 'work'] as const) {
        await t.query(`INSERT INTO permission (code, owner_code, description) VALUES ($1,$2,$3) ON CONFLICT (code) DO NOTHING`,
          [queuePermission(s.code, k), s.code, `${k === 'view' ? 'View' : 'Work'} the ${s.code} task queue (${s.name})`]);
      }
    }
    for (const [code, r] of Object.entries(ROLES)) {
      await t.query(`INSERT INTO role (code, name, description) VALUES ($1,$2,$3)
                     ON CONFLICT (code) DO UPDATE SET name = EXCLUDED.name, description = EXCLUDED.description`, [code, r.name, r.description]);
      await t.query('DELETE FROM role_permission WHERE role_code = $1', [code]);
      for (const p of r.permissions) {
        await t.query('INSERT INTO role_permission (role_code, permission_code) VALUES ($1,$2)', [code, p]);
      }
    }
  });
}

export async function seedDemoData(db: Db): Promise<boolean> {
  const exists = (await db.query('SELECT 1 FROM organization LIMIT 1')).rows.length > 0;
  if (exists) return false;
  const pwHash = await hashPassword(DEV_PASSWORD);
  await db.tx(async t => {
    const org = (await t.query<{ id: string }>(
      `INSERT INTO organization (code, name) VALUES ('MOHAN-DEMO', 'Demo Multispecialty Hospital (SYNTHETIC)') RETURNING id`)).rows[0]!.id;
    const fac: Record<string, string> = {};
    for (const [code, name] of [['FAC-01', 'Demo Hospital — Main Campus'], ['FAC-02', 'Demo Hospital — Satellite Clinic']] as const) {
      fac[code] = (await t.query<{ id: string }>('INSERT INTO facility (org_id, code, name) VALUES ($1,$2,$3) RETURNING id', [org, code, name])).rows[0]!.id;
    }
    // Minimal location tree for FAC-01: building > department > ward > room > beds.
    const loc = async (kind: string, code: string, name: string, parent: string | null) =>
      (await t.query<{ id: string }>('INSERT INTO location (facility_id, parent_id, kind, code, name) VALUES ($1,$2,$3,$4,$5) RETURNING id',
        [fac['FAC-01'], parent, kind, code, name])).rows[0]!.id;
    const b = await loc('building', 'BLD-A', 'Block A', null);
    const dep = await loc('department', 'GEN-MED', 'General Medicine', b);
    const ward = await loc('ward', 'W-3A', 'Ward 3A', dep);
    for (const r of [1, 2]) {
      const room = await loc('room', `W-3A-R${r}`, `Ward 3A Room ${r}`, ward);
      for (const bed of ['A', 'B']) await loc('bed', `W-3A-R${r}-${bed}`, `Bed ${r}${bed}`, room);
    }
    const users: Record<string, string> = {};
    for (const u of DEV_USERS) {
      users[u.username] = (await t.query<{ id: string }>(
        'INSERT INTO app_user (org_id, username, display_name, password_hash) VALUES ($1,$2,$3,$4) RETURNING id',
        [org, u.username, u.displayName, pwHash])).rows[0]!.id;
      for (const r of u.roles) {
        await t.query('INSERT INTO user_role (user_id, role_code, facility_id) VALUES ($1,$2,$3)', [users[u.username], r.role, fac[r.facility]]);
      }
    }
    const items: [string, string, string, string, string][] = [
      ['FAC-01', 'DRS-KIT-STD', 'Standard dressing kit', 'consumable', 'kit'],
      ['FAC-01', 'GLV-STR-75', 'Sterile surgical gloves size 7.5', 'consumable', 'pair'],
      ['FAC-01', 'CSSD-IND-CL5', 'Class 5 chemical indicator strip', 'cssd_consumable', 'strip'],
      ['FAC-02', 'DRS-KIT-STD', 'Standard dressing kit', 'consumable', 'kit'],
    ];
    for (const [f, code, name, type, unit] of items) {
      await t.query('INSERT INTO item (facility_id, code, name, item_type, base_unit, created_by) VALUES ($1,$2,$3,$4,$5,$6)',
        [fac[f], code, name, type, unit, users['store.demo']]);
    }
  });
  return true;
}

export async function seedAll(db: Db): Promise<void> {
  await seedCatalog(db);
  await seedPermissions(db);
  await seedClinicalContent(db);
  await seedDemoData(db);
  await ensureDevUsers(db);
}
