// Validation cases for clinical content (spec §13 / acceptance #12): worked examples, boundaries,
// missing inputs and population applicability. Expected values are computed by hand from the sources.
import { describe, expect, it } from 'vitest';
import {
  CONTENT, LB_AGE_BANDS, RULE_OF_NINES, arrestState, burnCareLevel, burnFluids, burnSepsisScreen, computeTbsa, gcs,
  hollidaySegarMlPerHour, initialOxygen, lundBrowderRegions, shockClass, suggestTriage, type TbsaResult,
} from '../src/index.js';

const sum = (xs: number[]) => xs.reduce((a, b) => a + b, 0);

describe('registry', () => {
  it('has unique code@version entries, each with an owner and (except unconfigured) a source', () => {
    const keys = CONTENT.map(c => `${c.code}@${c.version}`);
    expect(new Set(keys).size).toBe(keys.length);
    for (const c of CONTENT) {
      expect(c.ownerCode).toMatch(/^(Med|Mnt|Adm|Edu)[1-4][a-d]$/);
      if (c.version !== '0.0.0') expect(c.sources.length).toBeGreaterThan(0);
    }
  });
});

describe('triage (STG trauma pp. 6–7)', () => {
  const stable = { spo2: 98, sbp: 124, hr: 88, rr: 18, gcs: 15 };
  it('flags each vital-sign red criterion at its boundary', () => {
    expect(suggestTriage({ presentation: 'trauma', vitals: { ...stable, spo2: 89 }, redFlags: [], needsObservation: false }).suggested).toBe('RED');
    expect(suggestTriage({ presentation: 'trauma', vitals: { ...stable, spo2: 90 }, redFlags: [], needsObservation: false }).suggested).toBe('GREEN');
    expect(suggestTriage({ presentation: 'trauma', vitals: { ...stable, hr: 101 }, redFlags: [], needsObservation: false }).suggested).toBe('RED');
    expect(suggestTriage({ presentation: 'trauma', vitals: { ...stable, hr: 100 }, redFlags: [], needsObservation: false }).suggested).toBe('GREEN');
    expect(suggestTriage({ presentation: 'trauma', vitals: { ...stable, rr: 25 }, redFlags: [], needsObservation: false }).suggested).toBe('RED');
    expect(suggestTriage({ presentation: 'trauma', vitals: { ...stable, gcs: 12 }, redFlags: [], needsObservation: false }).suggested).toBe('RED');
    expect(suggestTriage({ presentation: 'trauma', vitals: { ...stable, sbp: 89 }, redFlags: [], needsObservation: false }).suggested).toBe('RED');
  });
  it('applies the geriatric SBP <110 threshold only above 65 years', () => {
    expect(suggestTriage({ presentation: 'trauma', ageYears: 70, vitals: { ...stable, sbp: 105 }, redFlags: [], needsObservation: false }).suggested).toBe('RED');
    expect(suggestTriage({ presentation: 'trauma', ageYears: 60, vitals: { ...stable, sbp: 105 }, redFlags: [], needsObservation: false }).suggested).toBe('GREEN');
  });
  it('never treats missing vitals as normal', () => {
    const r = suggestTriage({ presentation: 'trauma', vitals: { ...stable, spo2: null }, redFlags: [], needsObservation: false });
    expect(r.suggested).toBeNull();
    expect(r.status).toBe('incomplete');
    expect(r.missing).toEqual(['SpO₂']);
    // ...but a present red criterion still makes it RED
    expect(suggestTriage({ presentation: 'trauma', vitals: { sbp: 70 }, redFlags: [], needsObservation: null }).suggested).toBe('RED');
  });
  it('uses trauma red flags only for trauma, and never auto-assigns YELLOW/GREEN to medical patients', () => {
    expect(suggestTriage({ presentation: 'trauma', vitals: stable, redFlags: ['pelvic_fracture'], needsObservation: false }).suggested).toBe('RED');
    expect(suggestTriage({ presentation: 'medical', vitals: stable, redFlags: ['pelvic_fracture'], needsObservation: false }).suggested).toBeNull();
    expect(suggestTriage({ presentation: 'medical', vitals: stable, redFlags: ['compromised_airway'], needsObservation: false }).suggested).toBe('RED');
    expect(suggestTriage({ presentation: 'medical', vitals: stable, redFlags: [], needsObservation: false }).status).toBe('clinical_assessment_required');
  });
  it('needs an explicit observation decision before YELLOW/GREEN', () => {
    expect(suggestTriage({ presentation: 'trauma', vitals: stable, redFlags: [], needsObservation: null }).status).toBe('incomplete');
    expect(suggestTriage({ presentation: 'trauma', vitals: stable, redFlags: [], needsObservation: true }).suggested).toBe('YELLOW');
  });
});

describe('GCS, shock, oxygen', () => {
  it('totals GCS and classifies severity; NT suppresses the total', () => {
    expect(gcs({ e: 2, v: 2, m: 4 })).toMatchObject({ total: 8, severity: 'severe' });
    expect(gcs({ e: 3, v: 4, m: 5 })).toMatchObject({ total: 12, severity: 'moderate' });
    expect(gcs({ e: 4, v: 4, m: 5 })).toMatchObject({ total: 13, severity: 'mild' });
    expect(gcs({ e: 3, v: 'NT', m: 5 })).toMatchObject({ total: null, severity: null });
    expect(() => gcs({ e: 5, v: 5, m: 6 })).toThrow();
  });
  it('reports the highest shock class and flags MTP from class III', () => {
    expect(shockClass({ baseDeficit: -8, hr: 110 })).toMatchObject({ shockClass: 3, mtpIndicated: true });
    expect(shockClass({ estimatedLossPct: 10, hr: 95 })).toMatchObject({ shockClass: 1, mtpIndicated: false });
    expect(shockClass({ hr: 145 })).toMatchObject({ shockClass: 4 });
    expect(shockClass({}).shockClass).toBeNull();
  });
  it('chooses oxygen flow/device by respiratory rate band', () => {
    expect(initialOxygen(18, 97)).toMatchObject({ required: false });
    expect(initialOxygen(25, 97)).toMatchObject({ required: true, device: 'Nasal prongs' });
    expect(initialOxygen(35, 90)).toMatchObject({ device: 'Face mask', flow: '6–10 L/min' });
    expect(initialOxygen(44, 85)).toMatchObject({ device: 'Non-rebreathing mask' });
  });
});

describe('TBSA', () => {
  it('Rule of Nines and every Lund–Browder age band total exactly 100%', () => {
    expect(sum(RULE_OF_NINES.map(r => r.pct))).toBe(100);
    for (const band of LB_AGE_BANDS) expect(sum(lundBrowderRegions(band).map(r => r.pct))).toBeCloseTo(100, 10);
  });
  it('rejects double counting and excludes erythema-only areas', () => {
    const r = computeTbsa({ method: 'rule_of_nines', regions: [
      { regionId: 'trunk_ant', fraction: 1, depth: 'deep_partial' },
      { regionId: 'trunk_ant', fraction: 1, depth: 'deep_partial' },
      { regionId: 'r_arm_ant', fraction: 1, depth: 'superficial' },
    ] });
    expect(r.errors[0]).toMatch(/more than once/);
    expect(r.tbsa).toBe(18);
    expect(r.byDepth.superficial).toBe(4.5);
  });
  it('uses age-specific Lund–Browder values (infant head larger, thigh smaller)', () => {
    const infant = computeTbsa({ method: 'lund_browder', ageBand: '<1', regions: [{ regionId: 'head_ant', fraction: 1, depth: 'superficial_partial' }, { regionId: 'r_thigh_ant', fraction: 1, depth: 'superficial_partial' }] });
    const adult = computeTbsa({ method: 'lund_browder', ageBand: 'adult', regions: [{ regionId: 'head_ant', fraction: 1, depth: 'superficial_partial' }, { regionId: 'r_thigh_ant', fraction: 1, depth: 'superficial_partial' }] });
    expect(infant.tbsa).toBe(12.25);
    expect(adult.tbsa).toBe(8.25);
    expect(computeTbsa({ method: 'lund_browder', regions: [] }).errors[0]).toMatch(/Age band/);
  });
  it('derives special areas and adds palms', () => {
    const r = computeTbsa({ method: 'lund_browder', ageBand: 'adult', regions: [{ regionId: 'r_hand_ant', fraction: 1, depth: 'deep_partial' }], palms: { count: 3, depth: 'superficial_partial' } });
    expect(r.tbsa).toBe(4.25);
    expect(r.specialAreas).toEqual(['hands']);
  });
});

const tbsa = (sp: number, dp = 0, ft = 0): TbsaResult => ({ tbsa: sp + dp + ft, byDepth: { superficial: 0, superficial_partial: sp, deep_partial: dp, full_thickness: ft }, specialAreas: [], errors: [] });

describe('burn care level (STG pp. 19–21, 36)', () => {
  it('applies age-specific primary/secondary thresholds', () => {
    expect(burnCareLevel({ ageYears: 30, tbsa: tbsa(9), flags: [], regularDressingAvailable: true }).level).toBe('primary');
    expect(burnCareLevel({ ageYears: 30, tbsa: tbsa(11), flags: [], regularDressingAvailable: true }).level).toBe('secondary');
    expect(burnCareLevel({ ageYears: 8, tbsa: tbsa(6), flags: [], regularDressingAvailable: true }).level).toBe('secondary');
    expect(burnCareLevel({ ageYears: 30, tbsa: tbsa(9), flags: [], regularDressingAvailable: false }).level).toBe('secondary');
    expect(burnCareLevel({ ageYears: null, tbsa: tbsa(2), flags: [], regularDressingAvailable: true }).level).toBe('secondary');
  });
  it('escalates to tertiary and immediate tertiary', () => {
    expect(burnCareLevel({ ageYears: 30, tbsa: tbsa(0, 41), flags: [], regularDressingAvailable: true }).level).toBe('tertiary');
    expect(burnCareLevel({ ageYears: 30, tbsa: tbsa(0, 0, 11), flags: [], regularDressingAvailable: true }).level).toBe('tertiary');
    expect(burnCareLevel({ ageYears: 30, tbsa: tbsa(5), flags: ['inhalation'], regularDressingAvailable: true }).level).toBe('tertiary');
    expect(burnCareLevel({ ageYears: 30, tbsa: tbsa(5), flags: ['unconscious'], regularDressingAvailable: true }).level).toBe('tertiary_immediate');
  });
});

describe('burn fluids — worked examples', () => {
  const at = (h: number) => new Date(Date.UTC(2026, 10, 6, 10) + h * 3_600_000).toISOString();
  it('STG Modified Brooke: 70 kg, 40% TBSA, 2 h after burn, 500 mL already given', () => {
    const r = burnFluids({ protocol: 'calc.burn-fluid.stg-in.modified-brooke', population: 'adult', weightKg: 70, tbsa: tbsa(20, 20), injuryAt: at(0), calculatedAt: at(2), priorResuscitationMl: 500, electrical: false, adultMaintenance: 'dns_2500_per_day' });
    expect(r.errors).toEqual([]);
    expect(r.rl24).toBe(5600); // 2 × 70 × 40
    expect(r.firstHalf).toBe(2800);
    expect(r.rateFirstWindow).toBe(383); // (2800 − 500) / 6 h
    expect(r.rateSecondWindow).toBe(175); // 2800 / 16 h
    expect(r.maintenance24).toBe(2500);
    expect(r.second24.rl).toBe(2800);
    expect(r.urineTargetMlPerHour).toEqual([35, 70]);
  });
  it('requires an explicit maintenance choice for Modified Brooke', () => {
    const r = burnFluids({ protocol: 'calc.burn-fluid.stg-in.modified-brooke', population: 'adult', weightKg: 70, tbsa: tbsa(40), injuryAt: at(0), calculatedAt: at(1), priorResuscitationMl: 0, electrical: false });
    expect(r.errors.join()).toMatch(/maintenance option/);
  });
  it('Modified Parkland uses 3 mL/kg/%TBSA', () => {
    expect(burnFluids({ protocol: 'calc.burn-fluid.stg-in.modified-parkland', population: 'adult', weightKg: 60, tbsa: tbsa(30), injuryAt: at(0), calculatedAt: at(0), priorResuscitationMl: 0, electrical: false }).rl24).toBe(5400);
  });
  it('paediatric STG: 25 kg, 20%, Holliday–Segar 65 mL/h; threshold ≥10%', () => {
    expect(hollidaySegarMlPerHour(25)).toBe(65);
    expect(hollidaySegarMlPerHour(8)).toBe(32);
    const r = burnFluids({ protocol: 'calc.burn-fluid.stg-in.paediatric', population: 'paediatric', weightKg: 25, tbsa: tbsa(20), injuryAt: at(0), calculatedAt: at(1), priorResuscitationMl: 0, electrical: false });
    expect(r.rl24).toBe(1000);
    expect(r.maintenance24).toBe(1560);
    expect(r.indicated).toBe(true);
    expect(r.urineTargetMlPerHour).toEqual([25, 25]);
    expect(burnFluids({ protocol: 'calc.burn-fluid.stg-in.paediatric', population: 'paediatric', weightKg: 25, tbsa: tbsa(9.5), injuryAt: at(0), calculatedAt: at(1), priorResuscitationMl: 0, electrical: false }).indicated).toBe(false);
  });
  it('rejects protocol/population mismatch and implausible weight', () => {
    expect(burnFluids({ protocol: 'calc.burn-fluid.stg-in.paediatric', population: 'adult', weightKg: 70, tbsa: tbsa(30), injuryAt: at(0), calculatedAt: at(1), priorResuscitationMl: 0, electrical: false }).errors.join()).toMatch(/not applicable/);
    expect(burnFluids({ protocol: 'calc.burn-fluid.stg-in.modified-parkland', population: 'adult', weightKg: 0, tbsa: tbsa(30), injuryAt: at(0), calculatedAt: at(1), priorResuscitationMl: 0, electrical: false }).errors.join()).toMatch(/Weight/);
  });
  it('Nepal STP adult formula counts only deep-partial + full thickness and needs >20%', () => {
    const r = burnFluids({ protocol: 'calc.burn-fluid.np-stp.atls10', population: 'adult', weightKg: 70, tbsa: tbsa(30, 10, 5), injuryAt: at(0), calculatedAt: at(1), priorResuscitationMl: 0, electrical: false });
    expect(r.tbsaUsed).toBe(15);
    expect(r.indicated).toBe(false);
    expect(burnFluids({ protocol: 'calc.burn-fluid.np-stp.atls10', population: 'adult', weightKg: 70, tbsa: tbsa(0, 10, 5), injuryAt: at(0), calculatedAt: at(1), priorResuscitationMl: 0, electrical: true }).rl24).toBe(4200);
  });
  it('does not invent a time of burn, and handles delayed presentation', () => {
    const none = burnFluids({ protocol: 'calc.burn-fluid.stg-in.modified-parkland', population: 'adult', weightKg: 70, tbsa: tbsa(40), injuryAt: null, calculatedAt: at(3), priorResuscitationMl: 0, electrical: false });
    expect(none.rateFirstWindow).toBeNull();
    expect(none.warnings.join()).toMatch(/Time of burn not recorded/);
    const late = burnFluids({ protocol: 'calc.burn-fluid.stg-in.modified-parkland', population: 'adult', weightKg: 70, tbsa: tbsa(40), injuryAt: at(0), calculatedAt: at(10), priorResuscitationMl: 2000, electrical: false });
    // 8400 total; first half 4200, 2000 given → 2200 behind; (4200 + 2200) / 14 h = 457
    expect(late.rateFirstWindow).toBeNull();
    expect(late.rateSecondWindow).toBe(457);
    expect(late.warnings.join()).toMatch(/first-8-h window has passed/);
  });
});

describe('burn sepsis screen', () => {
  it('needs 3 criteria and ignores platelets before day 3', () => {
    expect(burnSepsisScreen(['temp', 'hr', 'platelets'], 1)).toMatchObject({ count: 2, suspected: false });
    expect(burnSepsisScreen(['temp', 'hr', 'platelets'], 4)).toMatchObject({ count: 3, suspected: true });
  });
});

describe('ACLS prompts (adult arrest)', () => {
  const M = 60_000;
  it('asks for the first rhythm and counts down the 2-minute cycle', () => {
    const s = arrestState([{ kind: 'cpr_start', tMs: 0 }], 30_000);
    expect(s.prompts[0]!.id).toBe('first_rhythm');
    expect(s.prompts.find(p => p.id === 'rhythm_check')!.text).toMatch(/1:30/);
    expect(arrestState([{ kind: 'cpr_start', tMs: 0 }], 2 * M + 5000).prompts.find(p => p.id === 'rhythm_check')!.level).toBe('due');
  });
  it('non-shockable: epinephrine ASAP, then 3–5 min window', () => {
    const ev = [{ kind: 'cpr_start' as const, tMs: 0 }, { kind: 'rhythm_check' as const, tMs: 10_000, data: { rhythm: 'asystole' } }];
    expect(arrestState(ev, 20_000).prompts.find(p => p.id === 'epi')).toMatchObject({ level: 'due' });
    const withEpi = [...ev, { kind: 'drug' as const, tMs: 60_000, data: { drug: 'epinephrine' } }];
    expect(arrestState(withEpi, 60_000 + 2 * M).prompts.find(p => p.id === 'epi')!.level).toBe('upcoming');
    expect(arrestState(withEpi, 60_000 + 4 * M).prompts.find(p => p.id === 'epi')!.level).toBe('due');
    expect(arrestState(withEpi, 60_000 + 6 * M).prompts.find(p => p.id === 'epi')!.level).toBe('overdue');
    expect(arrestState(ev, 20_000).prompts.find(p => p.id === 'shock')).toBeUndefined();
  });
  it('shockable: shock prompt, epi after 2nd shock, amiodarone 300 after 3rd then 150', () => {
    const ev: { kind: any; tMs: number; data?: any }[] = [{ kind: 'cpr_start', tMs: 0 }, { kind: 'rhythm_check', tMs: 5000, data: { rhythm: 'vf' } }];
    expect(arrestState(ev, 6000).prompts[0]!.id).toBe('shock');
    ev.push({ kind: 'shock', tMs: 10_000 });
    expect(arrestState(ev, 11_000).prompts.find(p => p.id === 'shock')).toBeUndefined();
    expect(arrestState(ev, 11_000).prompts.find(p => p.id === 'epi')).toBeUndefined();
    ev.push({ kind: 'rhythm_check', tMs: 2 * M + 10_000, data: { rhythm: 'vf' } }, { kind: 'shock', tMs: 2 * M + 15_000 });
    expect(arrestState(ev, 2 * M + 20_000).prompts.find(p => p.id === 'epi')!.level).toBe('due');
    ev.push({ kind: 'rhythm_check', tMs: 4 * M + 15_000, data: { rhythm: 'vf' } }, { kind: 'shock', tMs: 4 * M + 20_000 });
    expect(arrestState(ev, 4 * M + 25_000).prompts.find(p => p.id === 'antiarrhythmic')!.text).toMatch(/300 mg/);
    ev.push({ kind: 'drug', tMs: 4 * M + 40_000, data: { drug: 'amiodarone' } }, { kind: 'rhythm_check', tMs: 6 * M + 20_000, data: { rhythm: 'pvt' } }, { kind: 'shock', tMs: 6 * M + 25_000 });
    expect(arrestState(ev, 6 * M + 30_000).prompts.find(p => p.id === 'antiarrhythmic')!.text).toMatch(/150 mg/);
  });
  it('ROSC switches to post-arrest care; paediatric shows no drug prompts', () => {
    const ev = [{ kind: 'cpr_start' as const, tMs: 0 }, { kind: 'rhythm_check' as const, tMs: 1000, data: { rhythm: 'asystole' } }, { kind: 'rosc' as const, tMs: 5 * M }];
    expect(arrestState(ev, 6 * M).prompts.map(p => p.id)).toEqual(['post_rosc']);
    const p = arrestState([{ kind: 'cpr_start', tMs: 0 }, { kind: 'rhythm_check', tMs: 1000, data: { rhythm: 'asystole' } }], 10_000, 'paediatric');
    expect(p.prompts.map(x => x.id)).toContain('paeds_unconfigured');
    expect(p.prompts.find(x => x.id === 'epi')).toBeUndefined();
  });
});
