// Med1c burn calculations. Content: calc.burn-tbsa, rule.burn-care-level, calc.burn-fluid.*, screen.burn-sepsis.
// Pure functions — the API recomputes and stores results with inputs and protocol version.

// ---------------- TBSA ----------------
export type TbsaMethod = 'rule_of_nines' | 'lund_browder';
export type BurnDepth = 'superficial' | 'superficial_partial' | 'deep_partial' | 'full_thickness';
export const DEPTH_LABEL: Record<BurnDepth, string> = {
  superficial: 'Superficial / erythema only (1st degree — not counted in TBSA)',
  superficial_partial: 'Superficial partial thickness (2nd degree superficial)',
  deep_partial: 'Deep partial thickness (2nd degree deep)',
  full_thickness: 'Full thickness (3rd/4th degree)',
};
export const LB_AGE_BANDS = ['<1', '1-4', '5-9', '10-14', '15', 'adult'] as const;
export type LbAgeBand = (typeof LB_AGE_BANDS)[number];
// Standard Lund–Browder age-dependent values (see registry review note).
const LB_A: Record<LbAgeBand, number> = { '<1': 9.5, '1-4': 8.5, '5-9': 6.5, '10-14': 5.5, '15': 4.5, adult: 3.5 };
const LB_B: Record<LbAgeBand, number> = { '<1': 2.75, '1-4': 3.25, '5-9': 4, '10-14': 4.25, '15': 4.5, adult: 4.75 };
const LB_C: Record<LbAgeBand, number> = { '<1': 2.5, '1-4': 2.5, '5-9': 2.75, '10-14': 3, '15': 3.25, adult: 3.5 };

export interface Region { id: string; label: string; special?: 'hands' | 'feet' | 'face' | 'genitalia' | 'perineum' }

export const RULE_OF_NINES: (Region & { pct: number })[] = [
  { id: 'head_neck', label: 'Head & neck', pct: 9, special: 'face' },
  { id: 'trunk_ant', label: 'Anterior trunk', pct: 18 },
  { id: 'trunk_post', label: 'Posterior trunk', pct: 18 },
  { id: 'r_arm_ant', label: 'Right arm — anterior', pct: 4.5 },
  { id: 'r_arm_post', label: 'Right arm — posterior', pct: 4.5 },
  { id: 'l_arm_ant', label: 'Left arm — anterior', pct: 4.5 },
  { id: 'l_arm_post', label: 'Left arm — posterior', pct: 4.5 },
  { id: 'r_leg_ant', label: 'Right leg — anterior', pct: 9 },
  { id: 'r_leg_post', label: 'Right leg — posterior', pct: 9 },
  { id: 'l_leg_ant', label: 'Left leg — anterior', pct: 9 },
  { id: 'l_leg_post', label: 'Left leg — posterior', pct: 9 },
  { id: 'perineum', label: 'Perineum / genitalia', pct: 1, special: 'perineum' },
];

const side = (s: 'r' | 'l') => (s === 'r' ? 'Right' : 'Left');
export function lundBrowderRegions(band: LbAgeBand): (Region & { pct: number })[] {
  const out: (Region & { pct: number })[] = [
    { id: 'head_ant', label: 'Head — front (A)', pct: LB_A[band], special: 'face' },
    { id: 'head_post', label: 'Head — back (A)', pct: LB_A[band] },
    { id: 'neck_ant', label: 'Neck — front', pct: 1 },
    { id: 'neck_post', label: 'Neck — back', pct: 1 },
    { id: 'trunk_ant', label: 'Anterior trunk', pct: 13 },
    { id: 'trunk_post', label: 'Posterior trunk', pct: 13 },
    { id: 'buttock_r', label: 'Right buttock', pct: 2.5 },
    { id: 'buttock_l', label: 'Left buttock', pct: 2.5 },
    { id: 'genitalia', label: 'Genitalia', pct: 1, special: 'genitalia' },
  ];
  for (const s of ['r', 'l'] as const) {
    for (const surf of ['ant', 'post'] as const) {
      const sl = surf === 'ant' ? 'front' : 'back';
      out.push(
        { id: `${s}_upper_arm_${surf}`, label: `${side(s)} upper arm — ${sl}`, pct: 2 },
        { id: `${s}_forearm_${surf}`, label: `${side(s)} forearm — ${sl}`, pct: 1.5 },
        { id: `${s}_hand_${surf}`, label: `${side(s)} hand — ${sl}`, pct: 1.25, special: 'hands' },
        { id: `${s}_thigh_${surf}`, label: `${side(s)} thigh — ${sl} (B)`, pct: LB_B[band] },
        { id: `${s}_leg_${surf}`, label: `${side(s)} lower leg — ${sl} (C)`, pct: LB_C[band] },
        { id: `${s}_foot_${surf}`, label: `${side(s)} foot — ${sl}`, pct: 1.75, special: 'feet' },
      );
    }
  }
  return out;
}

export function lbAgeBand(ageYears: number): LbAgeBand {
  if (ageYears < 1) return '<1';
  if (ageYears < 5) return '1-4';
  if (ageYears < 10) return '5-9';
  if (ageYears < 15) return '10-14';
  if (ageYears < 16) return '15';
  return 'adult';
}

export interface RegionEntry { regionId: string; fraction: number; depth: BurnDepth }
export interface TbsaInput { method: TbsaMethod; ageBand?: LbAgeBand; regions: RegionEntry[]; palms?: { count: number; depth: BurnDepth } | null }
export interface TbsaResult {
  tbsa: number; // partial + full thickness, % (erythema excluded)
  byDepth: Record<BurnDepth, number>;
  specialAreas: string[];
  errors: string[];
}

const r2 = (x: number) => Math.round(x * 100) / 100;

export function computeTbsa(input: TbsaInput): TbsaResult {
  const errors: string[] = [];
  const table = input.method === 'rule_of_nines' ? RULE_OF_NINES : input.ageBand ? lundBrowderRegions(input.ageBand) : null;
  if (!table) errors.push('Age band is required for Lund–Browder');
  const byId = new Map((table ?? []).map(r => [r.id, r]));
  const byDepth: Record<BurnDepth, number> = { superficial: 0, superficial_partial: 0, deep_partial: 0, full_thickness: 0 };
  const special = new Set<string>();
  const seen = new Set<string>();
  for (const e of input.regions) {
    const reg = byId.get(e.regionId);
    if (!reg) { errors.push(`Unknown region ${e.regionId} for ${input.method}`); continue; }
    if (seen.has(e.regionId)) { errors.push(`${reg.label} entered more than once — each region may be counted once`); continue; }
    seen.add(e.regionId);
    if (!(e.fraction > 0 && e.fraction <= 1)) { errors.push(`${reg.label}: involved fraction must be >0 and ≤1`); continue; }
    if (!(e.depth in byDepth)) { errors.push(`${reg.label}: unknown depth`); continue; }
    byDepth[e.depth] += reg.pct * e.fraction;
    if (reg.special && e.depth !== 'superficial') special.add(reg.special);
  }
  if (input.palms && input.palms.count > 0) {
    if (!Number.isFinite(input.palms.count) || input.palms.count > 100) errors.push('Palm count must be 0–100');
    else byDepth[input.palms.depth] += input.palms.count;
  }
  for (const k of Object.keys(byDepth) as BurnDepth[]) byDepth[k] = r2(byDepth[k]);
  const tbsa = r2(byDepth.superficial_partial + byDepth.deep_partial + byDepth.full_thickness);
  if (tbsa + byDepth.superficial > 100.0001) errors.push('Total burned area exceeds 100% — check for overlapping entries');
  return { tbsa, byDepth, specialAreas: [...special].sort(), errors };
}

// ---------------- Care level / referral (STG pp. 19–21, 36) ----------------
export const BURN_FLAGS = [
  { id: 'airway_unprotected', label: 'Unprotected airway / airway obstruction' },
  { id: 'unconscious', label: 'Unconscious / decreased consciousness' },
  { id: 'circumferential_chest_deep', label: 'Deep circumferential chest burn (may need escharotomy)' },
  { id: 'circumferential_limb', label: 'Circumferential limb burn' },
  { id: 'inhalation', label: 'Suspected inhalation injury' },
  { id: 'chemical', label: 'Chemical burn' },
  { id: 'chemical_ocular', label: 'Chemical burn with ocular damage' },
  { id: 'electrical', label: 'Electrical burn (incl. lightning)' },
  { id: 'electrical_vascular', label: 'Extensive electrical burn with vascular compromise' },
  { id: 'polytrauma', label: 'Concomitant trauma / polytrauma' },
  { id: 'comorbidity', label: 'Pre-existing condition that may affect recovery' },
  { id: 'joint', label: 'Burn over a major joint' },
  { id: 'iv_not_possible', label: 'IV resuscitation not possible here' },
] as const;

export type CareLevel = 'tertiary_immediate' | 'tertiary' | 'secondary' | 'primary' | 'clinical_judgement';
export interface CareLevelInput {
  ageYears: number | null;
  tbsa: TbsaResult;
  flags: string[];
  regularDressingAvailable: boolean;
}
export interface CareLevelResult { level: CareLevel; headline: string; reasons: string[] }

export function burnCareLevel(input: CareLevelInput): CareLevelResult {
  const f = new Set(input.flags);
  const { byDepth } = input.tbsa;
  const partial = byDepth.superficial_partial + byDepth.deep_partial;
  const full = byDepth.full_thickness;
  const special = [...input.tbsa.specialAreas, ...(f.has('joint') ? ['joint'] : [])];
  const extremeAge = input.ageYears != null && (input.ageYears < 10 || input.ageYears > 50);

  const immediate: string[] = [];
  if (f.has('airway_unprotected')) immediate.push('Unprotected airway / obstruction');
  if (f.has('unconscious')) immediate.push('Unconscious');
  if (f.has('circumferential_chest_deep')) immediate.push('Deep circumferential chest burn — may need escharotomy');
  if (immediate.length) return { level: 'tertiary_immediate', headline: 'Stabilise and transfer to tertiary burn care without delay', reasons: immediate };

  const tertiary: string[] = [];
  if (byDepth.deep_partial > 40) tertiary.push(`Deep partial thickness ${byDepth.deep_partial}% (>40%)`);
  if (full > 10) tertiary.push(`Full thickness ${full}% (>10%)`);
  if (f.has('electrical_vascular')) tertiary.push('Extensive electrical burn with vascular compromise');
  if (special.length) tertiary.push(`Special areas: ${special.join(', ')}`);
  if (f.has('inhalation')) tertiary.push('Suspected inhalation injury');
  if (f.has('chemical_ocular')) tertiary.push('Chemical burn with ocular damage');
  if (f.has('polytrauma')) tertiary.push('Burn with polytrauma');
  if (tertiary.length) return { level: 'tertiary', headline: 'Tertiary burn care after initial stabilisation', reasons: tertiary };

  const secondary: string[] = [];
  if (extremeAge && partial > 5) secondary.push(`Partial thickness ${r2(partial)}% (>5%) at age <10 or >50`);
  if (!extremeAge && partial > 10) secondary.push(`Partial thickness ${r2(partial)}% (>10%)`);
  if (full > 0) secondary.push('Any full-thickness burn');
  if (f.has('chemical')) secondary.push('Chemical burn');
  if (f.has('electrical')) secondary.push('Electrical burn');
  if (f.has('circumferential_limb')) secondary.push('Circumferential burn of an extremity');
  if (f.has('comorbidity')) secondary.push('Pre-existing medical condition');
  if (f.has('iv_not_possible')) secondary.push('IV resuscitation not possible at this level');
  if (input.ageYears == null) secondary.push('Age not recorded — primary-care thresholds cannot be applied');
  if (secondary.length) return { level: 'secondary', headline: 'Secondary-level care (surgeon, anaesthetist, OT, dressing room required)', reasons: secondary };

  if (input.tbsa.tbsa === 0) return { level: 'clinical_judgement', headline: 'No partial/full-thickness area recorded', reasons: ['Complete TBSA assessment'] };
  if (!input.regularDressingAvailable) return { level: 'secondary', headline: 'Secondary-level care', reasons: ['Regular dressing facility not available'] };
  return { level: 'primary', headline: 'Primary-level care: TT 0.5 mL IM, dressing, oral analgesia, OPD follow-up', reasons: [`Partial thickness ${r2(partial)}% below threshold`] };
}

// ---------------- Fluids ----------------
export type FluidProtocolCode =
  | 'calc.burn-fluid.stg-in.modified-brooke'
  | 'calc.burn-fluid.stg-in.modified-parkland'
  | 'calc.burn-fluid.stg-in.paediatric'
  | 'calc.burn-fluid.np-stp.atls10';
export const FLUID_PROTOCOLS: { code: FluidProtocolCode; version: string; population: 'adult' | 'paediatric' | 'both'; label: string }[] = [
  { code: 'calc.burn-fluid.stg-in.modified-brooke', version: '1.0.0', population: 'adult', label: 'STG India — Safdarjung / Modified Brooke (adult)' },
  { code: 'calc.burn-fluid.stg-in.modified-parkland', version: '1.0.0', population: 'adult', label: 'STG India — Modified Parkland (adult)' },
  { code: 'calc.burn-fluid.stg-in.paediatric', version: '1.0.0', population: 'paediatric', label: 'STG India — paediatric' },
  { code: 'calc.burn-fluid.np-stp.atls10', version: '1.0.0', population: 'both', label: 'Nepal STP / ATLS 10 (adult, child, electrical)' },
];

export interface FluidInput {
  protocol: FluidProtocolCode;
  population: 'adult' | 'paediatric';
  weightKg: number;
  tbsa: TbsaResult;
  injuryAt: string | null; // ISO
  calculatedAt: string; // ISO
  priorResuscitationMl: number; // RL already given since burn
  electrical: boolean;
  adultMaintenance?: 'dns_2500_per_day' | 'dns_50_per_kg_day';
}

export interface FluidResult {
  protocol: FluidProtocolCode;
  indicated: boolean;
  indicationText: string;
  mlPerKgPerPct: number;
  tbsaUsed: number;
  rl24: number;
  firstHalf: number;
  secondHalf: number;
  hoursSinceBurn: number | null;
  remainingFirstHalf: number | null;
  rateFirstWindow: number | null; // mL/h until hour 8
  rateSecondWindow: number | null; // mL/h hours 8–24
  maintenance24: number | null;
  maintenanceLabel: string | null;
  second24: { rl: number | null; maintenance: string | null };
  urineTargetMlPerHour: [number, number];
  warnings: string[];
  errors: string[];
}

export function hollidaySegarMlPerHour(weightKg: number): number {
  return Math.min(weightKg, 10) * 4 + Math.max(0, Math.min(weightKg - 10, 10)) * 2 + Math.max(0, weightKg - 20) * 1;
}

export function burnFluids(input: FluidInput): FluidResult {
  const errors: string[] = [];
  const warnings: string[] = [];
  const w = input.weightKg;
  if (!(w > 0.5 && w <= 350)) errors.push('Weight must be measured/estimated in kg (0.5–350)');
  if (input.tbsa.errors.length) errors.push(...input.tbsa.errors.map(e => `TBSA: ${e}`));
  const def = FLUID_PROTOCOLS.find(p => p.code === input.protocol);
  if (!def) errors.push('Unknown fluid protocol');
  else if (def.population !== 'both' && def.population !== input.population) errors.push(`${def.label} is not applicable to ${input.population} patients`);
  if (input.population === 'adult' && input.adultMaintenance == null && input.protocol === 'calc.burn-fluid.stg-in.modified-brooke') {
    errors.push('Choose the DNS maintenance option (source lists 2500 mL/day and 50 mL/kg/day)');
  }

  // Coefficient, TBSA basis and indication threshold per protocol.
  let k = 2;
  let tbsaUsed = input.tbsa.tbsa;
  let indicated = false;
  let indicationText = '';
  const deepOrFull = r2(input.tbsa.byDepth.deep_partial + input.tbsa.byDepth.full_thickness);
  switch (input.protocol) {
    case 'calc.burn-fluid.stg-in.modified-brooke':
      k = 2; indicated = tbsaUsed > 15; indicationText = 'IV resuscitation indicated for TBSA >15% in adults (STG p. 30)'; break;
    case 'calc.burn-fluid.stg-in.modified-parkland':
      k = 3; indicated = tbsaUsed > 15; indicationText = 'IV resuscitation indicated for TBSA >15% in adults (STG p. 30)'; break;
    case 'calc.burn-fluid.stg-in.paediatric':
      k = 2; indicated = tbsaUsed >= 10; indicationText = 'IV resuscitation indicated for TBSA ≥10% in children (STG p. 30)'; break;
    case 'calc.burn-fluid.np-stp.atls10':
      if (input.electrical) { k = 4; indicated = tbsaUsed > 0; indicationText = 'Electrical burn: 4 mL/kg/%TBSA (STP p. 187)'; }
      else if (input.population === 'paediatric') { k = 3; indicated = tbsaUsed > 0; indicationText = 'Paediatric: 3 mL/kg/%TBSA (STP p. 187)'; }
      else { k = 2; tbsaUsed = deepOrFull; indicated = deepOrFull > 20; indicationText = 'Adults with deep-partial/full-thickness burns >20% TBSA (STP p. 187)'; }
      break;
  }
  if (!indicated) warnings.push(input.population === 'adult'
    ? 'Formal IV formula not triggered. STG: for burns <15% advise at least 2 L oral fluids/day with adequate clear urine.'
    : 'Formal IV formula threshold not met — titrate to clinical status.');
  if (input.electrical && input.protocol !== 'calc.burn-fluid.np-stp.atls10') {
    warnings.push('Electrical injury: standard formulas may underestimate — STG notes requirements may reach 5–7 mL/kg/h; with myoglobinuria keep adult urine 2–5 mL/kg/h.');
  }

  const rl24 = Math.round(k * w * tbsaUsed);
  const firstHalf = Math.round(rl24 / 2);
  const secondHalf = rl24 - firstHalf;

  let hoursSinceBurn: number | null = null;
  let remainingFirstHalf: number | null = null;
  let rateFirstWindow: number | null = null;
  let rateSecondWindow: number | null = null;
  if (!input.injuryAt) {
    warnings.push('Time of burn not recorded — hourly rates are not calculated (the 8 h window runs from the time of burn, not arrival).');
  } else {
    const h = (Date.parse(input.calculatedAt) - Date.parse(input.injuryAt)) / 3_600_000;
    if (!Number.isFinite(h) || h < 0) errors.push('Time of burn is after the calculation time');
    else {
      hoursSinceBurn = Math.round(h * 10) / 10;
      remainingFirstHalf = Math.max(0, firstHalf - input.priorResuscitationMl);
      if (h < 8) {
        rateFirstWindow = Math.round(remainingFirstHalf / (8 - h));
        rateSecondWindow = Math.round(secondHalf / 16);
      } else if (h < 24) {
        const behind = Math.max(0, firstHalf - input.priorResuscitationMl);
        rateSecondWindow = Math.round((secondHalf + behind) / (24 - h));
        warnings.push(`Presented ${hoursSinceBurn} h after burn — first-8-h window has passed. Delayed presentation usually needs more fluid; rate shown includes any first-half shortfall (${behind} mL). Titrate to urine output.`);
      } else {
        warnings.push('More than 24 h since burn — first-24-h formula not applicable; use second-24-h/maintenance guidance.');
      }
      if (input.priorResuscitationMl > firstHalf) warnings.push(`Fluid already given (${input.priorResuscitationMl} mL) exceeds the first-8-h estimate — reassess clinically before further boluses.`);
    }
  }

  let maintenance24: number | null = null;
  let maintenanceLabel: string | null = null;
  let second24: FluidResult['second24'] = { rl: null, maintenance: null };
  if (input.protocol === 'calc.burn-fluid.stg-in.modified-brooke') {
    maintenance24 = input.adultMaintenance === 'dns_50_per_kg_day' ? Math.round(50 * w) : 2500;
    maintenanceLabel = input.adultMaintenance === 'dns_50_per_kg_day' ? 'DNS 50 mL/kg/day' : 'DNS 2500 mL/day';
    second24 = { rl: Math.round(1 * w * tbsaUsed), maintenance: `DNS 50 mL/kg/day (${Math.round(50 * w)} mL)` };
  } else if (input.protocol === 'calc.burn-fluid.stg-in.paediatric') {
    const hs = hollidaySegarMlPerHour(w);
    maintenance24 = Math.round(hs * 24);
    maintenanceLabel = `N/2 DNS or Isolyte-P ${Math.round(hs)} mL/h (Holliday–Segar)`;
    second24 = { rl: Math.round(1 * w * tbsaUsed), maintenance: 'Same Holliday–Segar maintenance' };
  } else if (input.protocol === 'calc.burn-fluid.stg-in.modified-parkland') {
    second24 = { rl: null, maintenance: 'Plasma-volume deficit replaced with colloid (volume not specified in source)' };
  }
  if (input.population === 'paediatric') warnings.push('Children need a glucose source; use dextrose-containing maintenance fluid (STG p. 31).');

  const urineTargetMlPerHour: [number, number] = input.population === 'paediatric'
    ? [Math.round(w * 1), Math.round(w * 1)]
    : input.protocol === 'calc.burn-fluid.np-stp.atls10' ? [Math.round(w * 0.5), Math.round(w * 0.5)] : [Math.round(w * 0.5), Math.round(w * 1)];
  warnings.push('Formulas are a starting guide only — titrate hourly to urine output and clinical response.');

  return {
    protocol: input.protocol, indicated, indicationText, mlPerKgPerPct: k, tbsaUsed, rl24, firstHalf, secondHalf,
    hoursSinceBurn, remainingFirstHalf, rateFirstWindow, rateSecondWindow, maintenance24, maintenanceLabel, second24,
    urineTargetMlPerHour, warnings, errors,
  };
}

// ---------------- Sepsis screen (STG pp. 45–46) ----------------
export const BURN_SEPSIS_CRITERIA = [
  { id: 'temp', label: 'Temperature >39 °C or <36.5 °C' },
  { id: 'hr', label: 'Progressive tachycardia >110/min' },
  { id: 'rr', label: 'Progressive tachypnoea >25/min or minute ventilation >12 L/min' },
  { id: 'platelets', label: 'Thrombocytopenia <100,000/µL (only applies from day 3 after burn)' },
  { id: 'glucose', label: 'Hyperglycaemia without pre-existing diabetes (glucose >200 mg/dL, IV insulin >7 U/h, or >25% rise in insulin need over 24 h)' },
  { id: 'feeds', label: 'Unable to continue enteral feeds >24 h' },
] as const;

export function burnSepsisScreen(selected: string[], daysSinceBurn: number | null) {
  const valid = new Set<string>(BURN_SEPSIS_CRITERIA.map(c => c.id));
  const notes: string[] = [];
  let count = 0;
  for (const id of new Set(selected)) {
    if (!valid.has(id)) continue;
    if (id === 'platelets' && (daysSinceBurn == null || daysSinceBurn < 3)) { notes.push('Platelet criterion excluded: applies only from day 3 after burn'); continue; }
    count++;
  }
  return { count, suspected: count >= 3, notes };
}
