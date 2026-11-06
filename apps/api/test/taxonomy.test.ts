// Acceptance #19: exactly 4 rings, 16 divisions, 64 a-d subdivisions; no fifth branch accepted.
import { afterAll, beforeAll, describe, expect, it } from 'vitest';
import { createEnv, type TestEnv } from './helpers.js';

let env: TestEnv;
beforeAll(async () => { env = await createEnv(); });
afterAll(async () => { await env.close(); });

describe('ring catalog', () => {
  it('seeds exactly 4 / 16 / 64 and validates', async () => {
    const c = (await env.db.query<any>(`SELECT (SELECT count(*) FROM ring)::int r, (SELECT count(*) FROM ring_division)::int d,
      (SELECT count(*) FROM ring_subdivision)::int s`)).rows[0];
    expect(c).toEqual({ r: 4, d: 16, s: 64 });
    expect((await env.db.query<any>('SELECT mohan_validate_catalog() AS v')).rows[0].v).toBe('ok');
  });

  it('rejects a fifth subdivision (Med1e)', async () => {
    await expect(env.db.query(`INSERT INTO ring_subdivision (code, division_code, letter, name, phase) VALUES ('Med1e','Med1','e','x',3)`))
      .rejects.toThrow(/check constraint/);
  });

  it('rejects a fifth division (Mnt5) and a fifth ring', async () => {
    await expect(env.db.query(`INSERT INTO ring_division (code, ring_code, ordinal, name) VALUES ('Mnt5','Mnt',5,'x')`)).rejects.toThrow();
    await expect(env.db.query(`INSERT INTO ring (code, ordinal, name) VALUES ('IS', 5, 'Information Systems')`)).rejects.toThrow();
  });

  it('rejects mismatched parent codes (Med1a under Med2)', async () => {
    await expect(env.db.query(`INSERT INTO ring_subdivision (code, division_code, letter, name, phase) VALUES ('Med1a','Med2','a','x',3)`))
      .rejects.toThrow();
  });

  it('detects an incomplete catalog', async () => {
    await expect(env.db.tx(async q => {
      await q.query(`DELETE FROM role_permission WHERE permission_code LIKE 'Edu4d:%'`);
      await q.query(`DELETE FROM permission WHERE owner_code = 'Edu4d'`);
      await q.query(`DELETE FROM ring_subdivision WHERE code = 'Edu4d'`);
      await q.query('SELECT mohan_validate_catalog()');
    })).rejects.toThrow(/ring catalog incomplete/);
    expect((await env.db.query<any>('SELECT mohan_validate_catalog() AS v')).rows[0].v).toBe('ok'); // rolled back
  });

  it('serves the full catalog to every user without renumbering', async () => {
    const token = await env.login('hk.demo');
    const r = await env.call(token, 'GET', '/v1/catalog');
    const subs = r.body.rings.flatMap((x: any) => x.divisions.flatMap((d: any) => d.subdivisions));
    expect(subs).toHaveLength(64);
    expect(subs.filter((s: any) => s.canView).map((s: any) => s.code)).toEqual(['Mnt3a']);
  });

  it('rejects locations that break the building > department > ward > room > bed hierarchy', async () => {
    const fac = (await env.db.query<any>(`SELECT id FROM facility WHERE code = 'FAC-01'`)).rows[0].id;
    const bld = (await env.db.query<any>(`SELECT id FROM location WHERE code = 'BLD-A'`)).rows[0].id;
    await expect(env.db.query(`INSERT INTO location (facility_id, parent_id, kind, code, name) VALUES ($1,$2,'bed','BAD-BED','x')`, [fac, bld]))
      .rejects.toThrow(/invalid location hierarchy/);
  });
});
