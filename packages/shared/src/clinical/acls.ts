// Med1d code runner — prompt engine for content 'algo.acls.adult-arrest' v1.0.0.
// Inputs are DOCUMENTED events only (with time offsets from code start, from a monotonic clock) and the
// current elapsed time. Prompts are reminders; they never record that anything happened.

export const ARREST_PROTOCOL = { code: 'algo.acls.adult-arrest', version: '1.0.0' } as const;

export const RHYTHMS = [
  { id: 'vf', label: 'VF', shockable: true },
  { id: 'pvt', label: 'Pulseless VT', shockable: true },
  { id: 'pea', label: 'PEA', shockable: false },
  { id: 'asystole', label: 'Asystole', shockable: false },
  { id: 'pulse', label: 'Organised rhythm WITH pulse', shockable: false },
] as const;
export type RhythmId = (typeof RHYTHMS)[number]['id'];

export const CODE_EVENT_KINDS = ['cpr_start', 'cpr_pause', 'rhythm_check', 'shock', 'drug', 'airway', 'access', 'etco2', 'rosc', 'reversible_cause', 'note', 'termination'] as const;
export type CodeEventKind = (typeof CODE_EVENT_KINDS)[number];

export const ARREST_DRUGS = [
  { id: 'epinephrine', label: 'Epinephrine 1 mg IV/IO' },
  { id: 'amiodarone', label: 'Amiodarone (300 mg first / 150 mg second)' },
  { id: 'lidocaine', label: 'Lidocaine (1–1.5 mg/kg first / 0.5–0.75 mg/kg second)' },
  { id: 'magnesium', label: 'Magnesium sulfate (torsades)' },
  { id: 'other', label: 'Other (document name & dose)' },
] as const;

export const H_AND_T = [
  'Hypovolaemia', 'Hypoxia', 'Hydrogen ion (acidosis)', 'Hypo-/hyperkalaemia', 'Hypoglycaemia', 'Hypothermia',
  'Tension pneumothorax', 'Tamponade (cardiac)', 'Toxins', 'Thrombosis (coronary)', 'Thrombosis (pulmonary)', 'Trauma',
] as const;

export interface TimelineEvent { kind: CodeEventKind; tMs: number; data?: Record<string, unknown> }

export type PromptLevel = 'info' | 'upcoming' | 'due' | 'overdue';
export interface Prompt { id: string; level: PromptLevel; text: string; secondsUntilDue?: number }

export interface ArrestState {
  phase: 'arrest' | 'rosc' | 'ended';
  lastRhythm: RhythmId | null;
  shockable: boolean | null;
  shocks: number;
  epinephrineDoses: number;
  lastEpinephrineMs: number | null;
  amiodaroneDoses: number;
  lidocaineDoses: number;
  advancedAirway: boolean;
  lastEtco2: number | null;
  prompts: Prompt[];
}

const MIN = 60_000;
const fmt = (ms: number) => { const s = Math.max(0, Math.round(ms / 1000)); return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`; };

export function arrestState(events: TimelineEvent[], nowMs: number, population: 'adult' | 'paediatric' = 'adult'): ArrestState {
  const ev = [...events].sort((a, b) => a.tMs - b.tMs);
  let phase: ArrestState['phase'] = 'arrest';
  let lastRhythm: RhythmId | null = null;
  let lastRhythmMs: number | null = null;
  let lastCycleAnchor = 0; // CPR start or rhythm check
  let shocks = 0, lastShockMs: number | null = null;
  let epi = 0, lastEpi: number | null = null;
  let amio = 0, lastAmio: number | null = null;
  let lido = 0, lastLido: number | null = null;
  let advancedAirway = false;
  let lastEtco2: number | null = null, lastEtco2Ms: number | null = null;

  for (const e of ev) {
    switch (e.kind) {
      case 'cpr_start': lastCycleAnchor = e.tMs; if (phase === 'rosc') phase = 'arrest'; break;
      case 'rhythm_check': {
        lastRhythm = (e.data?.rhythm as RhythmId) ?? null; lastRhythmMs = e.tMs; lastCycleAnchor = e.tMs;
        if (lastRhythm && lastRhythm !== 'pulse' && phase === 'rosc') phase = 'arrest';
        break;
      }
      case 'shock': shocks++; lastShockMs = e.tMs; break;
      case 'drug': {
        const d = e.data?.drug;
        if (d === 'epinephrine') { epi++; lastEpi = e.tMs; }
        if (d === 'amiodarone') { amio++; lastAmio = e.tMs; }
        if (d === 'lidocaine') { lido++; lastLido = e.tMs; }
        break;
      }
      case 'airway': if (e.data?.advanced === true) advancedAirway = true; break;
      case 'etco2': if (typeof e.data?.mmHg === 'number') { lastEtco2 = e.data.mmHg as number; lastEtco2Ms = e.tMs; } break;
      case 'rosc': phase = 'rosc'; break;
      case 'termination': phase = 'ended'; break;
    }
  }
  const shockable = lastRhythm ? (RHYTHMS.find(r => r.id === lastRhythm)?.shockable ?? null) : null;
  const prompts: Prompt[] = [];
  const base = { phase, lastRhythm, shockable, shocks, epinephrineDoses: epi, lastEpinephrineMs: lastEpi, amiodaroneDoses: amio, lidocaineDoses: lido, advancedAirway, lastEtco2 };

  if (phase === 'ended') return { ...base, prompts };
  if (phase === 'rosc') {
    prompts.push({ id: 'post_rosc', level: 'info', text: 'ROSC documented — post-cardiac arrest care: ventilate 10–12/min to PETCO₂ 35–40, SpO₂ 92–98%, SBP >90 / MAP >65, 12-lead ECG, consider TTM if comatose.' });
    return { ...base, prompts };
  }

  // 1. Two-minute rhythm/pulse check cycle.
  const sinceCycle = nowMs - lastCycleAnchor;
  const toCheck = 2 * MIN - sinceCycle;
  prompts.push(toCheck > 0
    ? { id: 'rhythm_check', level: toCheck <= 15_000 ? 'upcoming' : 'info', text: `Rhythm / pulse check in ${fmt(toCheck)} — prepare, minimise pause (<10 s)`, secondsUntilDue: Math.round(toCheck / 1000) }
    : { id: 'rhythm_check', level: toCheck < -30_000 ? 'overdue' : 'due', text: `Rhythm / pulse check due (${fmt(-toCheck)} past 2-min cycle)`, secondsUntilDue: Math.round(toCheck / 1000) });

  if (lastRhythm === null) {
    prompts.unshift({ id: 'first_rhythm', level: 'due', text: 'Attach monitor/defibrillator — document first rhythm (shockable?)' });
  }

  if (population === 'paediatric') {
    prompts.push({ id: 'paeds_unconfigured', level: 'info', text: 'No approved paediatric arrest algorithm configured — drug and energy prompts are disabled. Follow the hospital paediatric protocol.' });
    return { ...base, prompts };
  }

  // 2. Shock prompt: shockable rhythm documented after the last shock.
  if (shockable && (lastShockMs === null || (lastRhythmMs !== null && lastRhythmMs > lastShockMs))) {
    prompts.unshift({ id: 'shock', level: 'due', text: `Shockable rhythm (${RHYTHMS.find(r => r.id === lastRhythm)?.label}) — shock: monophasic 360 J; biphasic per manufacturer (120–200 J). Resume CPR immediately.` });
  }

  // 3. Epinephrine.
  if (lastRhythm && lastRhythm !== 'pulse') {
    const indicatedNow = shockable === false || shocks >= 2;
    if (epi === 0) {
      if (indicatedNow) prompts.push({ id: 'epi', level: 'due', text: shockable === false ? 'Non-shockable: epinephrine 1 mg IV/IO as soon as possible' : 'Epinephrine 1 mg IV/IO (after 2nd shock), then every 3–5 min' });
    } else if (lastEpi !== null) {
      const since = nowMs - lastEpi;
      const level: PromptLevel = since < 3 * MIN ? 'upcoming' : since <= 5 * MIN ? 'due' : 'overdue';
      prompts.push({
        id: 'epi', level,
        text: level === 'upcoming' ? `Next epinephrine window opens in ${fmt(3 * MIN - since)} (last dose ${fmt(since)} ago; ${epi} given)`
          : `Epinephrine 1 mg due — last dose ${fmt(since)} ago (interval 3–5 min; ${epi} given)`,
        secondsUntilDue: Math.round((3 * MIN - since) / 1000),
      });
    }
  }

  // 4. Antiarrhythmic for shock-refractory VF/pVT.
  if (shockable) {
    if (amio === 0 && lido === 0 && shocks >= 3) {
      prompts.push({ id: 'antiarrhythmic', level: 'due', text: 'Refractory VF/pVT: amiodarone 300 mg IV/IO (or lidocaine 1–1.5 mg/kg)' });
    } else if (amio === 1 && lastAmio !== null && lastShockMs !== null && lastShockMs > lastAmio) {
      prompts.push({ id: 'antiarrhythmic', level: 'due', text: 'Amiodarone second dose 150 mg IV/IO (max 450 mg total)' });
    } else if (lido === 1 && amio === 0 && lastLido !== null && lastShockMs !== null && lastShockMs > lastLido) {
      prompts.push({ id: 'antiarrhythmic', level: 'due', text: 'Lidocaine second dose 0.5–0.75 mg/kg IV/IO' });
    }
  }

  // 5. Capnography.
  if (lastEtco2 !== null && lastEtco2Ms !== null) {
    if (lastEtco2 >= 40) prompts.push({ id: 'etco2', level: 'due', text: `PETCO₂ ${lastEtco2} mmHg (≥40) — possible ROSC: check pulse and arterial waveform` });
    else if (lastEtco2 < 10) {
      prompts.push({ id: 'etco2', level: 'due', text: `ETCO₂ ${lastEtco2} mmHg (<10) — improve CPR quality; check advanced airway placement` });
      if (advancedAirway && nowMs >= 20 * MIN) prompts.push({ id: 'termination_criterion', level: 'info', text: 'Intubated with ETCO₂ <10 mmHg after 20 min of CPR — handbook lists this as a factor in considering termination (team-leader decision).' });
    }
  }

  if (shockable === false || shocks >= 3) prompts.push({ id: 'hs_ts', level: 'info', text: `Review reversible causes (H's & T's): ${H_AND_T.join(', ')}` });

  const order: Record<PromptLevel, number> = { overdue: 0, due: 1, upcoming: 2, info: 3 };
  prompts.sort((a, b) => order[a.level] - order[b.level]);
  return { ...base, prompts };
}
