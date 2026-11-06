// GCS (score.gcs v1.0.0, STG Trauma pp. 34, 54), haemorrhagic shock class (calc.hemorrhagic-shock-class
// v1.0.0, STG Trauma pp. 22–24; STP EHS Nepal p. 20) and initial oxygen (calc.oxygen-initial v1.0.0, STP p. 18).

export type GcsComponent = number | 'NT';
export interface GcsInput { e: GcsComponent; v: GcsComponent; m: GcsComponent; childUnder4?: boolean }
export interface GcsResult { total: number | null; text: string; severity: 'mild' | 'moderate' | 'severe' | null; note?: string }

export const GCS_EYE = [[4, 'Spontaneous'], [3, 'To sound'], [2, 'To pressure'], [1, 'None']] as const;
export const GCS_VERBAL = [[5, 'Oriented'], [4, 'Confused'], [3, 'Words'], [2, 'Sounds'], [1, 'None']] as const;
export const GCS_VERBAL_UNDER4 = [[5, 'Appropriate words / social smile, fixes and follows'], [4, 'Cries but consolable'], [3, 'Persistently irritable'], [2, 'Restless, agitated'], [1, 'None']] as const;
export const GCS_MOTOR = [[6, 'Obeys commands'], [5, 'Localizing'], [4, 'Normal flexion'], [3, 'Abnormal flexion'], [2, 'Extension'], [1, 'None']] as const;

export function gcs(input: GcsInput): GcsResult {
  const ok = (x: GcsComponent, max: number) => x === 'NT' || (Number.isInteger(x) && x >= 1 && x <= max);
  if (!ok(input.e, 4) || !ok(input.v, 5) || !ok(input.m, 6)) throw new Error('GCS component out of range');
  const text = `E${input.e} V${input.v} M${input.m}`;
  if (input.e === 'NT' || input.v === 'NT' || input.m === 'NT') {
    return { total: null, text, severity: null, note: 'Non-testable component — total not calculated; report components.' };
  }
  const total = (input.e as number) + (input.v as number) + (input.m as number);
  return { total, text: `${text} = ${total}`, severity: total <= 8 ? 'severe' : total <= 12 ? 'moderate' : 'mild' };
}

export type ShockClass = 1 | 2 | 3 | 4;
export interface ShockInput {
  estimatedLossPct?: number | null;
  baseDeficit?: number | null; // mEq/L, expressed as the (negative) base excess value, e.g. -8
  hr?: number | null;
}
export interface ShockResult { shockClass: ShockClass | null; criteria: string[]; bloodProducts: string; mtpIndicated: boolean }

export function shockClass(input: ShockInput): ShockResult {
  const criteria: string[] = [];
  let cls = 0;
  const bump = (c: number, why: string) => { criteria.push(`Class ${['', 'I', 'II', 'III', 'IV'][c]}: ${why}`); cls = Math.max(cls, c); };
  const l = input.estimatedLossPct;
  if (typeof l === 'number' && Number.isFinite(l)) bump(l > 40 ? 4 : l > 30 ? 3 : l >= 15 ? 2 : 1, `estimated blood loss ${l}%`);
  const bd = input.baseDeficit;
  if (typeof bd === 'number' && Number.isFinite(bd)) bump(bd <= -10 ? 4 : bd < -6 ? 3 : bd < -2 ? 2 : 1, `base deficit ${bd} mEq/L`);
  const hr = input.hr;
  if (typeof hr === 'number' && Number.isFinite(hr)) bump(hr > 140 ? 4 : hr > 120 ? 3 : hr >= 100 ? 2 : 1, `heart rate ${hr}/min (STP band)`);
  if (!cls) return { shockClass: null, criteria: ['Insufficient data — record blood-loss estimate, base deficit or heart rate'], bloodProducts: 'Assess', mtpIndicated: false };
  const c = cls as ShockClass;
  return {
    shockClass: c, criteria,
    bloodProducts: ['', 'Monitor', 'Possible', 'Yes', 'Massive transfusion protocol'][c]!,
    mtpIndicated: c >= 3,
  };
}

export const RESUSCITATION_RESPONSE = {
  rapid: { label: 'Rapid response', loss: 'Minimal (<15%)', blood: 'Low need — type & crossmatch', surgery: 'Possibly' },
  transient: { label: 'Transient response', loss: 'Moderate and ongoing (15–40%)', blood: 'Moderate to high — type-specific', surgery: 'Likely; shift to OT / radiology suite' },
  none: { label: 'Minimal or no response', loss: 'Severe (>40%)', blood: 'Immediate — emergency blood release', surgery: 'Highly likely; shift to OT / radiology suite' },
} as const;

export interface OxygenResult { required: boolean; reasons: string[]; flow: string | null; device: string | null; note: string }
export function initialOxygen(rr: number | null | undefined, spo2RoomAir: number | null | undefined): OxygenResult {
  const reasons: string[] = [];
  if (typeof rr === 'number' && rr > 20) reasons.push(`RR ${rr}/min (>20)`);
  if (typeof spo2RoomAir === 'number' && spo2RoomAir < 94) reasons.push(`SpO₂ ${spo2RoomAir}% on room air (<94)`);
  const note = 'Target SpO₂ 94%; reassess within 5 minutes. Chronic CO₂ retainers may need a lower target per local protocol.';
  if (!reasons.length) {
    const missing = rr == null || spo2RoomAir == null;
    return { required: false, reasons: [missing ? 'RR and room-air SpO₂ are both needed' : 'No oxygen criterion met'], flow: null, device: null, note };
  }
  if (typeof rr !== 'number') return { required: true, reasons, flow: null, device: null, note: 'Record RR to choose flow/device. ' + note };
  const [flow, device] = rr > 40 ? ['10–15 L/min', 'Non-rebreathing mask'] : rr > 30 ? ['6–10 L/min', 'Face mask'] : ['1–5 L/min', 'Nasal prongs'];
  return { required: true, reasons, flow, device, note };
}
