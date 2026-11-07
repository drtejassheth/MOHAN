#!/usr/bin/env node
// Validates the MOHAN ring catalog (acceptance scenario #19) and emits the
// traceability matrix skeleton. Usage: node scripts/validate-taxonomy.mjs [catalog.json] [--matrix out.csv]
import { existsSync, readFileSync, writeFileSync } from 'node:fs';

const args = process.argv.slice(2);
const matrixIdx = args.indexOf('--matrix');
const matrixOut = matrixIdx >= 0 ? args[matrixIdx + 1] : null;
const catalogPath = args.find((a, i) => !a.startsWith('--') && !(matrixIdx >= 0 && i === matrixIdx + 1)) ?? 'taxonomy/catalog.json';

const RINGS = ['Med', 'Mnt', 'Adm', 'Edu'];
const SUBS = ['a', 'b', 'c', 'd'];
const errors = [];
const seen = new Set();
const rows = [];

export function validate(catalog) {
  const errs = [];
  const codes = new Set();
  const out = [];
  const rings = catalog.rings ?? [];
  if (rings.length !== 4) errs.push(`expected 4 rings, found ${rings.length}`);
  rings.forEach((ring, ri) => {
    if (ring.code !== RINGS[ri]) errs.push(`ring #${ri + 1} must be ${RINGS[ri]}, found ${ring.code}`);
    const divs = ring.divisions ?? [];
    if (divs.length !== 4) errs.push(`${ring.code}: expected 4 divisions, found ${divs.length}`);
    divs.forEach((div, di) => {
      const expDiv = `${ring.code}${di + 1}`;
      if (div.code !== expDiv) errs.push(`${ring.code}: division #${di + 1} must be ${expDiv}, found ${div.code}`);
      if (codes.has(div.code)) errs.push(`duplicate code ${div.code}`);
      codes.add(div.code);
      const subs = div.subdivisions ?? [];
      if (subs.length !== 4) errs.push(`${div.code}: expected 4 subdivisions, found ${subs.length}`);
      subs.forEach((sub, si) => {
        const expSub = `${expDiv}${SUBS[si]}`;
        if (si >= 4) errs.push(`${div.code}: fifth branch ${sub.code} is not permitted`);
        else if (sub.code !== expSub) errs.push(`${div.code}: subdivision #${si + 1} must be ${expSub}, found ${sub.code}`);
        if (codes.has(sub.code)) errs.push(`duplicate code ${sub.code}`);
        codes.add(sub.code);
        if (!sub.name?.trim()) errs.push(`${sub.code}: missing name`);
        if (sub.formalName !== undefined && !String(sub.formalName).trim()) errs.push(`${sub.code}: empty formalName`);
        if (!Number.isInteger(sub.phase) || sub.phase < 0 || sub.phase > 7) errs.push(`${sub.code}: phase must be 0-7`);
        out.push({ ring: ring.code, division: div.code, subdivision: sub.code, name: sub.formalName ?? sub.name, phase: sub.phase });
      });
    });
  });
  return { errors: errs, rows: out };
}

const catalog = JSON.parse(readFileSync(catalogPath, 'utf8'));
const result = validate(catalog);
errors.push(...result.errors);
rows.push(...result.rows);
rows.forEach(r => seen.add(r.subdivision));

if (errors.length) {
  console.error(`FAIL: ${errors.length} taxonomy error(s)`);
  errors.forEach(e => console.error('  - ' + e));
  process.exit(1);
}
console.log(`OK: 4 rings, 16 divisions, ${seen.size} subdivisions (catalog ${catalog.catalogVersion})`);

if (matrixOut) {
  const esc = s => `"${String(s).replace(/"/g, '""')}"`;
  const header = 'req_id,ring,division,subdivision,title,phase,owner,dependencies,status,acceptance_evidence';
  // Preserve hand-maintained columns (owner, dependencies, status, evidence) from an existing matrix;
  // only the catalogue-derived columns are regenerated. The last four columns never contain commas
  // inside quotes in practice, so they are taken from the end of each line.
  const kept = new Map();
  if (existsSync(matrixOut)) {
    for (const line of readFileSync(matrixOut, 'utf8').split('\n').slice(1).filter(Boolean)) {
      const cells = line.split(',');
      kept.set(cells[0], cells.slice(-4));
    }
  }
  const lines = rows.map(r => {
    const id = `REQ-${r.subdivision}-001`;
    const [owner, deps, status, evidence] = kept.get(id) ?? ['TBD', '', 'planned', ''];
    return [id, r.ring, r.division, r.subdivision, esc(r.name), r.phase, owner, deps, status, evidence].join(',');
  });
  writeFileSync(matrixOut, [header, ...lines].join('\n') + '\n');
  console.log(`Wrote ${lines.length} rows to ${matrixOut} (${kept.size} existing rows' status preserved)`);
}
