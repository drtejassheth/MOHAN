import { useEffect, useRef, useState } from 'react';
import { errorText, fmtTime, invoke, type InvokeResult } from '../api';
import type { OpArgs, OpName } from '../../electron/ipc-contract';

export const newKey = () => crypto.randomUUID();

export function useTick(ms = 1000) {
  const [, set] = useState(0);
  useEffect(() => { const t = setInterval(() => set(x => x + 1), ms); return () => clearInterval(t); }, [ms]);
}

export function minutesSince(iso: string | null | undefined, offsetMs = 0) {
  if (!iso) return null;
  return Math.floor((Date.now() + offsetMs - Date.parse(iso)) / 60_000);
}
export const fmtDur = (min: number | null) => (min == null ? '—' : min < 60 ? `${min} min` : `${Math.floor(min / 60)} h ${min % 60} m`);
export const fmtClock = (ms: number) => {
  const s = Math.max(0, Math.floor(ms / 1000));
  const h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60), sec = s % 60;
  const mm = String(m).padStart(2, '0'), ss = String(sec).padStart(2, '0');
  return h > 0 ? `${h}:${mm}:${ss}` : `${mm}:${ss}`;
};
export const shortTime = (iso: string | null | undefined) =>
  iso ? new Date(iso).toLocaleTimeString('en-IN', { timeZone: 'Asia/Kolkata', hour: '2-digit', minute: '2-digit' }) : '—';

export function TriagePill({ cat }: { cat: string | null | undefined }) {
  if (!cat) return <span className="tri tri-none">NOT TRIAGED</span>;
  return <span className={`tri tri-${cat.toLowerCase()}`}>{cat}</span>;
}

const STATUS_TEXT: Record<string, [string, string]> = {
  approved: ['ok', 'Protocol approved'],
  in_review: ['warn', 'Protocol pending clinical-governance approval — verify against source before acting'],
  not_configured: ['bad', 'No approved protocol configured'],
  retired: ['bad', 'Protocol retired — do not use'],
  unknown: ['warn', 'Protocol status unknown'],
};
export function ContentBadge({ status, label }: { status: string | undefined; label?: string }) {
  const [cls, text] = STATUS_TEXT[status ?? 'unknown'] ?? STATUS_TEXT.unknown!;
  return <div className={`content-badge cb-${cls}`} role="note">{label ? <strong>{label}: </strong> : null}{text}</div>;
}

export interface EpisodeBundle {
  episode: any; patient: any; triage: any[]; movements: any[]; checklist: any[]; trauma: any[]; mtp: any[];
  burns: any[]; fluidPlans: any[]; fluids: any[]; sepsis: any[]; codes: any[]; tasks: any[]; content: { code: string; version: string; status: string }[];
}
export const statusOf = (b: EpisodeBundle | null, code: string, version = '1.0.0') =>
  b?.content.find(c => c.code === code && c.version === version)?.status;

export function PatientBanner({ b, extra }: { b: EpisodeBundle; extra?: React.ReactNode }) {
  const { patient: p, episode: e } = b;
  const mtpActive = b.mtp.some(m => !m.deactivatedAt);
  const codeActive = b.codes.some(c => c.status === 'active');
  return (
    <div className="pt-banner" aria-label="Patient banner">
      <div className="pt-main">
        <span className="pt-name">{p.label}</span>
        {p.provisional && <span className="badge badge-warn" title="Identity not yet verified">PROVISIONAL ID</span>}
        <span className="pt-meta">UHID <strong className="code">{p.uhid}</strong></span>
        <span className="pt-meta">{p.sex}, {p.ageYears != null ? `${p.ageIsEstimate ? '~' : ''}${p.ageYears} y` : 'age unknown'}</span>
        <span className="pt-meta">{e.episodeNo}</span>
      </div>
      <div className="pt-flags">
        <TriagePill cat={e.triageCategory} />
        <span className="badge">{e.area.toUpperCase()} · {e.status.replace('_', ' ')}</span>
        {e.mlc && <span className="badge badge-bad">MLC</span>}
        {mtpActive && <span className="badge badge-bad blink">MTP ACTIVE</span>}
        {codeActive && <span className="badge badge-bad blink">CODE IN PROGRESS</span>}
        {extra}
      </div>
    </div>
  );
}

/** Invoke with a uniform pending/error state. */
export function useAction() {
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const [ok, setOk] = useState<string | null>(null);
  const run = async <K extends OpName>(op: K, args: OpArgs<K>, okMsg?: string): Promise<InvokeResult | null> => {
    setBusy(true); setErr(null); setOk(null);
    const r = await invoke(op, args);
    setBusy(false);
    if (!r.ok) { setErr(errorText(r)); return r; }
    if (okMsg) setOk(okMsg);
    return r;
  };
  const Status = () => (
    <>
      {busy && <span className="save save-pending" role="status">Saving… (not yet confirmed)</span>}
      {ok && <span className="save save-ok" role="status">✓ {ok}</span>}
      {err && <span className="save save-fail" role="alert">✕ Not saved: {err}</span>}
    </>
  );
  return { run, busy, err, setErr, Status };
}

export function Toggle({ checked, onChange, label }: { checked: boolean; onChange: (v: boolean) => void; label: string }) {
  return <label className="check"><input type="checkbox" checked={checked} onChange={e => onChange(e.target.checked)} /> {label}</label>;
}

export function NumField({ label, value, onChange, unit, min, max, step }: { label: string; value: number | null; onChange: (v: number | null) => void; unit?: string; min?: number; max?: number; step?: number }) {
  return (
    <label className="num">{label}
      <span className="num-wrap">
        <input type="number" inputMode="decimal" value={value ?? ''} min={min} max={max} step={step ?? 'any'}
          onChange={e => onChange(e.target.value === '' ? null : Number(e.target.value))} />
        {unit && <span className="unit">{unit}</span>}
      </span>
    </label>
  );
}

export function usePoll(fn: () => void, ms: number, deps: unknown[]) {
  const ref = useRef(fn);
  ref.current = fn;
  useEffect(() => { ref.current(); const t = setInterval(() => ref.current(), ms); return () => clearInterval(t); }, deps); // eslint-disable-line
}

export const toLocalInput = (iso: string | null | undefined) => {
  if (!iso) return '';
  const d = new Date(iso);
  return new Date(d.getTime() - d.getTimezoneOffset() * 60_000).toISOString().slice(0, 16);
};
export const fromLocalInput = (v: string) => (v ? new Date(v).toISOString() : null);
export { fmtTime };
