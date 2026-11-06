// Med1a triage — content 'triage.ed-instability' v1.0.0 (STG Trauma India pp. 6–7, 56).
// Missing observations are never treated as normal.

export const TRIAGE_PROTOCOL = { code: 'triage.ed-instability', version: '1.0.0' } as const;

export type TriageCategory = 'RED' | 'YELLOW' | 'GREEN';
export const TRIAGE_TARGET_MINUTES: Record<TriageCategory, number> = { RED: 0, YELLOW: 30, GREEN: 60 };
export const TRIAGE_AREA: Record<TriageCategory, string> = { RED: 'red', YELLOW: 'yellow', GREEN: 'green' };

/** Trauma red-category criteria 2–12 (criterion 1 is the vital-sign instability check). */
export const TRAUMA_RED_FLAGS = [
  { id: 'compromised_airway', label: 'Compromised airway / gurgling sounds' },
  { id: 'laboured_breathing', label: 'Laboured breathing' },
  { id: 'gunshot', label: 'Gunshot injury' },
  { id: 'penetrating_torso_neck', label: 'Penetrating injury to thorax, abdomen or neck' },
  { id: 'major_crush', label: 'Major crush injury' },
  { id: 'vascular', label: 'Vascular injury' },
  { id: 'pregnancy', label: 'Pregnancy' },
  { id: 'open_long_bone', label: 'Open long-bone fracture' },
  { id: 'pelvic_fracture', label: 'Pelvic fracture' },
  { id: 'chest_threat', label: 'Flail chest, sucking chest wound, subcutaneous emphysema or pneumothorax' },
  { id: 'dangerous_mechanism', label: 'Dangerous mechanism of injury' },
  { id: 'proximal_amputation', label: 'Traumatic amputation above knee or elbow' },
  { id: 'deteriorating_in_yellow', label: 'Deteriorating while monitored in yellow area' },
] as const;
export type TraumaRedFlag = (typeof TRAUMA_RED_FLAGS)[number]['id'];

export interface TriageVitals {
  spo2?: number | null; // %
  sbp?: number | null; // mmHg
  hr?: number | null; // /min
  rr?: number | null; // /min
  gcs?: number | null; // 3–15
}

export interface TriageInput {
  presentation: 'trauma' | 'medical';
  ageYears?: number | null;
  vitals: TriageVitals;
  redFlags: string[];
  /** Assessor's judgement for stable patients; null = not yet stated. */
  needsObservation: boolean | null;
}

export interface TriageSuggestion {
  suggested: TriageCategory | null; // null = assessor must decide
  status: 'computed' | 'incomplete' | 'clinical_assessment_required';
  reasons: string[];
  missing: string[];
  protocol: typeof TRIAGE_PROTOCOL;
}

const VITAL_LABELS: Record<keyof TriageVitals, string> = { spo2: 'SpO₂', sbp: 'Systolic BP', hr: 'Pulse', rr: 'Respiratory rate', gcs: 'GCS' };

const has = (v: number | null | undefined): v is number => typeof v === 'number' && Number.isFinite(v);

export function validateVitals(v: TriageVitals): string[] {
  const errs: string[] = [];
  const range = (k: keyof TriageVitals, lo: number, hi: number) => {
    const x = v[k];
    if (x != null && (!Number.isFinite(x) || x < lo || x > hi)) errs.push(`${VITAL_LABELS[k]} must be between ${lo} and ${hi}`);
  };
  range('spo2', 0, 100); range('sbp', 0, 350); range('hr', 0, 350); range('rr', 0, 120); range('gcs', 3, 15);
  return errs;
}

export function suggestTriage(input: TriageInput): TriageSuggestion {
  const { vitals: v } = input;
  const reasons: string[] = [];
  if (has(v.spo2) && v.spo2 < 90) reasons.push(`SpO₂ ${v.spo2}% (<90)`);
  if (has(v.sbp) && v.sbp < 90) reasons.push(`SBP ${v.sbp} mmHg (<90)`);
  if (has(v.hr) && v.hr > 100) reasons.push(`Pulse ${v.hr}/min (>100)`);
  if (has(v.rr) && v.rr > 24) reasons.push(`RR ${v.rr}/min (>24)`);
  if (has(v.gcs) && v.gcs <= 12) reasons.push(`GCS ${v.gcs} (≤12)`);
  if (has(input.ageYears) && input.ageYears > 65 && has(v.sbp) && v.sbp < 110 && v.sbp >= 90) {
    reasons.push(`Age >65 with SBP ${v.sbp} mmHg (<110 — geriatric shock)`);
  }
  const flagLabels = new Map<string, string>(TRAUMA_RED_FLAGS.map(f => [f.id, f.label]));
  for (const f of input.redFlags) {
    // Airway/breathing flags are ABCD instability and apply to all presentations; the rest are trauma-specific.
    const general = f === 'compromised_airway' || f === 'laboured_breathing' || f === 'deteriorating_in_yellow';
    if (flagLabels.has(f) && (general || input.presentation === 'trauma')) reasons.push(flagLabels.get(f)!);
  }
  const base = { protocol: TRIAGE_PROTOCOL };
  if (reasons.length) return { ...base, suggested: 'RED', status: 'computed', reasons, missing: [] };

  const missing = (Object.keys(VITAL_LABELS) as (keyof TriageVitals)[]).filter(k => !has(v[k])).map(k => VITAL_LABELS[k]);
  if (missing.length) {
    return { ...base, suggested: null, status: 'incomplete', reasons: ['No red criterion among the observations recorded'], missing };
  }
  if (input.presentation === 'medical') {
    return {
      ...base, suggested: null, status: 'clinical_assessment_required', missing: [],
      reasons: ['ABCD stable by STG criteria. The source triage scale is trauma-specific — assign YELLOW/GREEN (or RED) by clinical assessment.'],
    };
  }
  if (input.needsObservation === null) {
    return { ...base, suggested: null, status: 'incomplete', reasons: ['ABCD stable — state whether investigation/observation is needed'], missing: ['Observation need'] };
  }
  return input.needsObservation
    ? { ...base, suggested: 'YELLOW', status: 'computed', missing: [], reasons: ['Stable ABCD; requires investigation and/or observation'] }
    : { ...base, suggested: 'GREEN', status: 'computed', missing: [], reasons: ['Stable ABCD with minor injuries only'] };
}
