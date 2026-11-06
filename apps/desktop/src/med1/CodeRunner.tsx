import { ARREST_DRUGS, H_AND_T, RHYTHMS, arrestState, type CodeEventKind, type RhythmId } from '@mohan/shared';
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { errorText, invoke } from '../api';
import type { Route } from '../App';
import { ContentBadge, fmtClock, fmtTime, newKey, useTick } from './common';

interface Ev { id: string; kind: CodeEventKind; tOffsetMs: number; data: Record<string, any>; entryMode: 'live' | 'back_entry'; entryNote?: string; recordedBy?: string; voidedAt?: string | null; voidReason?: string | null; sync: 'saved' | 'pending' }

const KIND_LABEL: Record<string, string> = {
  cpr_start: 'CPR started', cpr_pause: 'CPR paused', rhythm_check: 'Rhythm check', shock: 'Shock', drug: 'Drug', airway: 'Airway', access: 'Access',
  etco2: 'ETCO₂', rosc: 'ROSC', reversible_cause: 'Reversible cause', note: 'Note', termination: 'Resuscitation stopped',
};
const describe = (e: Ev) => {
  const d = e.data;
  switch (e.kind) {
    case 'rhythm_check': return `Rhythm: ${RHYTHMS.find(r => r.id === d.rhythm)?.label ?? d.rhythm}`;
    case 'shock': return `Shock ${d.energyJ} J`;
    case 'drug': return `${ARREST_DRUGS.find(x => x.id === d.drug)?.label.split(' (')[0] ?? d.drug} — ${d.dose}`;
    case 'etco2': return `ETCO₂ ${d.mmHg} mmHg`;
    case 'airway': return `Airway: ${d.device}${d.advanced ? ' (advanced)' : ''}`;
    case 'access': return `Access: ${d.route}`;
    case 'reversible_cause': return `Cause addressed: ${d.cause}${d.note ? ` — ${d.note}` : ''}`;
    case 'note': return `Note: ${d.text}`;
    default: return KIND_LABEL[e.kind] ?? e.kind;
  }
};

const pendingKey = (id: string) => `mohan.code.${id}.pending`;
const loadPending = (id: string): Ev[] => { try { return JSON.parse(localStorage.getItem(pendingKey(id)) ?? '[]'); } catch { return []; } };
const savePending = (id: string, evs: Ev[]) => { try { localStorage.setItem(pendingKey(id), JSON.stringify(evs)); } catch { /* storage unavailable: queue kept in memory */ } };

export function CodeRunner({ id, practice, setRoute }: { id?: string; practice?: { population: 'adult' | 'paediatric' }; setRoute: (r: Route) => void }) {
  const live = !practice;
  const [data, setData] = useState<any>(null);
  const [server, setServer] = useState<Ev[]>([]);
  const [pending, setPending] = useState<Ev[]>(() => (id ? loadPending(id) : []));
  const [syncErr, setSyncErr] = useState<string | null>(null);
  const [actErr, setActErr] = useState<string | null>(null);
  const anchor = useRef<{ perf: number; elapsed: number } | null>(practice ? { perf: performance.now(), elapsed: 0 } : null);
  const [practiceEnded, setPracticeEnded] = useState(false);
  useTick(500);

  const load = useCallback(async () => {
    if (!id) return;
    const r = await invoke('codes.get', { id });
    if (!r.ok) { setSyncErr(errorText(r)); return; }
    setData(r.data);
    setServer(r.data.events.map((e: any) => ({ ...e, sync: 'saved' })));
    if (!anchor.current) {
      const s = r.data.session;
      // Monotonic clock: anchor once from server times, then advance with performance.now() (immune to wall-clock changes).
      anchor.current = { perf: performance.now(), elapsed: Date.parse(r.data.serverTime) - Date.parse(s.startedAt) };
    }
  }, [id]);
  useEffect(() => { void load(); }, [load]);

  const flush = useCallback(async () => {
    if (!id) return;
    const q = loadPending(id);
    if (!q.length) return;
    const r = await invoke('codes.events', { id, body: { events: q.map(({ id: eid, kind, tOffsetMs, data, entryMode, entryNote }) => ({ id: eid, kind, tOffsetMs, data, entryMode, ...(entryNote ? { entryNote } : {}) })) } });
    if (!r.ok) { setSyncErr(r.status === 0 ? 'Server unreachable — events are held on this workstation and will be sent automatically' : errorText(r)); return; }
    const done = new Set<string>([...r.data.accepted, ...r.data.duplicates]);
    const rest = loadPending(id).filter(e => !done.has(e.id));
    savePending(id, rest); setPending(rest); setSyncErr(null);
    await load();
  }, [id, load]);
  useEffect(() => { if (!live) return; void flush(); const t = setInterval(() => void flush(), 3000); return () => clearInterval(t); }, [live, flush]);

  const ended = live ? data?.session.status === 'ended' : practiceEnded;
  const elapsed = (() => {
    if (live && data?.session.status === 'ended') return Date.parse(data.session.endedAt) - Date.parse(data.session.startedAt);
    const a = anchor.current; return a ? a.elapsed + (performance.now() - a.perf) : 0;
  })();
  const isScribe = practice ? true : !!data?.youAreScribe;
  const population = practice?.population ?? data?.session.population ?? 'adult';

  const merged = useMemo(() => {
    const ids = new Set(server.map(e => e.id));
    return [...server, ...pending.filter(p => !ids.has(p.id))].sort((a, b) => a.tOffsetMs - b.tOffsetMs);
  }, [server, pending]);
  const state = arrestState(merged.filter(e => !e.voidedAt).map(e => ({ kind: e.kind, tMs: e.tOffsetMs, data: e.data })), elapsed, population);

  const add = (kind: CodeEventKind, d: Record<string, unknown> = {}, opts: { tOffsetMs?: number; entryMode?: 'live' | 'back_entry'; entryNote?: string } = {}) => {
    setActErr(null);
    if (!isScribe) { setActErr('Only the scribe documents events. Take over as scribe first.'); return; }
    if (ended && opts.entryMode !== 'back_entry') { setActErr('Code has ended — use back-entry for late documentation.'); return; }
    const ev: Ev = { id: newKey(), kind, tOffsetMs: Math.max(0, Math.round(opts.tOffsetMs ?? elapsed)), data: d as Record<string, any>, entryMode: opts.entryMode ?? 'live', entryNote: opts.entryNote, sync: practice ? 'saved' : 'pending', recordedBy: practice ? 'you (practice)' : undefined };
    if (practice) { setServer(s => [...s, ev]); return; }
    const next = [...loadPending(id!), ev];
    savePending(id!, next); setPending(next);
    void flush();
  };

  // Quick-entry state
  const [energy, setEnergy] = useState(200);
  const [etco2, setEtco2] = useState<number | ''>('');
  const [cause, setCause] = useState<string>(H_AND_T[0]);
  const [airway, setAirway] = useState({ device: 'Bag-valve-mask', advanced: false });
  const [note, setNote] = useState('');
  const [other, setOther] = useState({ drug: 'lidocaine', dose: '' });

  if (live && !data) return <p className="muted">{syncErr ?? 'Loading code…'}</p>;
  const patient = live ? data.patient : { label: 'PRACTICE MANIKIN', uhid: '—' };

  return (
    <section className={`code-runner ${practice ? 'practice' : ''}`}>
      {practice && <div className="practice-banner">PRACTICE / SIMULATION — NOT A REAL PATIENT — NOTHING IS SAVED OR SENT</div>}
      <div className="code-head">
        <div>
          <div className="code-patient">{patient.label} <span className="code">{patient.uhid}</span> {live && patient.provisional && <span className="badge badge-warn">PROVISIONAL ID</span>}</div>
          <div className="small">{population === 'adult' ? 'Adult' : 'Paediatric'} · {live ? data.session.location : 'practice'} · started {live ? fmtTime(data.session.startedAt) : 'just now'}</div>
        </div>
        <div className={`code-clock ${ended ? 'ended' : ''}`} aria-live="off">{fmtClock(elapsed)}<span>{ended ? 'ENDED' : 'elapsed'}</span></div>
        <div className="code-scribe">
          {live ? (isScribe ? <span className="badge badge-ok">You are the scribe</span> : <>
            <span className="badge">Scribe: {data.scribe.name}</span>
            {!ended && <button className="btn btn-sm" onClick={async () => { const reason = prompt('Reason for taking over as scribe (min 5 characters)'); if (!reason) return; const r = await invoke('codes.scribe', { id: id!, body: { reason } }); if (!r.ok) alert(errorText(r)); await load(); }}>Take over</button>}
          </>) : null}
          {live && <button className="link small" onClick={() => setRoute({ kind: 'episode', id: data.session.episodeId })}>← episode</button>}
        </div>
      </div>
      {live && <ContentBadge status={data.session.contentStatus} label={`Prompts: ${data.session.protocol}`} />}
      {pending.length > 0 && <div className="alert alert-error" role="alert">⏳ {pending.length} event{pending.length > 1 ? 's' : ''} NOT YET SAVED on the server{syncErr ? ` — ${syncErr}` : ' — sending…'}</div>}
      {syncErr && !pending.length && <div className="alert alert-error">{syncErr}</div>}
      {actErr && <div className="alert alert-error">{actErr}</div>}

      <div className="code-grid">
        <div className="card prompts">
          <h3>Prompts <span className="small muted">reminders only — nothing is recorded until you press a button</span></h3>
          {state.prompts.map(p => <div key={p.id} className={`prompt prompt-${p.level}`}>{p.text}</div>)}
          <div className="counters small">Shocks {state.shocks} · Epinephrine {state.epinephrineDoses} · Amiodarone {state.amiodaroneDoses} · Lidocaine {state.lidocaineDoses} · Last rhythm {state.lastRhythm ? RHYTHMS.find(r => r.id === state.lastRhythm)?.label : '—'}{state.advancedAirway ? ' · advanced airway' : ''}</div>
        </div>

        {!ended && isScribe && <div className="card actions-card">
          <div className="qa-row"><button className="qa qa-cpr" onClick={() => add('cpr_start')}>CPR START</button><button className="qa" onClick={() => add('cpr_pause')}>CPR pause</button>
            <button className="qa qa-rosc" onClick={() => { if (confirm('Document ROSC (pulse and BP present)?')) add('rosc'); }}>ROSC</button></div>
          <div className="qa-label">Rhythm check result</div>
          <div className="qa-row">{RHYTHMS.map(r => <button key={r.id} className={`qa ${r.shockable ? 'qa-shockable' : ''}`} onClick={() => add('rhythm_check', { rhythm: r.id as RhythmId })}>{r.label}</button>)}</div>
          <div className="qa-label">Defibrillation</div>
          <div className="qa-row">
            {[120, 150, 200, 360].map(j => <button key={j} className={`qa-sm ${energy === j ? 'on' : ''}`} onClick={() => setEnergy(j)}>{j} J</button>)}
            <button className="qa qa-shock" onClick={() => add('shock', { energyJ: energy })}>⚡ SHOCK DELIVERED {energy} J</button>
          </div>
          <div className="qa-label">Drugs (record only when given)</div>
          <div className="qa-row">
            <button className="qa qa-drug" onClick={() => add('drug', { drug: 'epinephrine', dose: '1 mg IV/IO' })}>Epinephrine 1 mg</button>
            <button className="qa qa-drug" onClick={() => add('drug', { drug: 'amiodarone', dose: state.amiodaroneDoses === 0 ? '300 mg IV/IO' : '150 mg IV/IO' })}>Amiodarone {state.amiodaroneDoses === 0 ? '300' : '150'} mg</button>
            <select aria-label="Other drug" value={other.drug} onChange={e => setOther({ ...other, drug: e.target.value })}>{ARREST_DRUGS.filter(d => !['epinephrine', 'amiodarone'].includes(d.id)).map(d => <option key={d.id} value={d.id}>{d.label}</option>)}</select>
            <input aria-label="Dose with units" placeholder="dose + units, e.g. 100 mg IV" value={other.dose} onChange={e => setOther({ ...other, dose: e.target.value })} />
            <button className="qa-sm" disabled={!other.dose.trim()} onClick={() => { add('drug', { drug: other.drug, dose: other.dose.trim() }); setOther({ ...other, dose: '' }); }}>Record</button>
          </div>
          <div className="qa-label">Airway · access · capnography · causes</div>
          <div className="qa-row">
            <select aria-label="Airway device" value={airway.device} onChange={e => setAirway({ device: e.target.value, advanced: ['Endotracheal tube', 'LMA / supraglottic'].includes(e.target.value) })}>{['Bag-valve-mask', 'OPA', 'NPA', 'LMA / supraglottic', 'Endotracheal tube'].map(d => <option key={d}>{d}</option>)}</select>
            <button className="qa-sm" onClick={() => add('airway', airway)}>Airway placed</button>
            <button className="qa-sm" onClick={() => add('access', { route: 'IV' })}>IV access</button>
            <button className="qa-sm" onClick={() => add('access', { route: 'IO' })}>IO access</button>
            <input aria-label="ETCO2 mmHg" type="number" placeholder="ETCO₂" value={etco2} onChange={e => setEtco2(e.target.value === '' ? '' : Number(e.target.value))} style={{ width: 80 }} />
            <button className="qa-sm" disabled={etco2 === ''} onClick={() => { add('etco2', { mmHg: etco2 }); setEtco2(''); }}>Record ETCO₂</button>
          </div>
          <div className="qa-row">
            <select aria-label="Reversible cause" value={cause} onChange={e => setCause(e.target.value)}>{H_AND_T.map(h => <option key={h}>{h}</option>)}</select>
            <button className="qa-sm" onClick={() => add('reversible_cause', { cause })}>Cause addressed</button>
            <input className="grow" aria-label="Note" placeholder="Free-text note" value={note} onChange={e => setNote(e.target.value)} />
            <button className="qa-sm" disabled={!note.trim()} onClick={() => { add('note', { text: note.trim() }); setNote(''); }}>Add note</button>
          </div>
        </div>}

        <div className="card timeline">
          <h3>Event timeline</h3>
          <table className="table dense"><tbody>
            {merged.length === 0 && <tr><td className="muted">No events documented yet.</td></tr>}
            {merged.map(e => (
              <tr key={e.id} className={e.voidedAt ? 'row-voided' : ''}>
                <td className="code">{fmtClock(e.tOffsetMs)}</td>
                <td>{describe(e)}{e.entryMode === 'back_entry' && <span className="badge badge-warn">back-entry: {e.entryNote}</span>}{e.voidedAt && <div className="small">VOIDED: {e.voidReason}</div>}</td>
                <td className="small">{e.sync === 'pending' ? <span className="text-danger">⏳ not saved</span> : <span className="muted">✓ {e.recordedBy ?? ''}</span>}</td>
                <td>{live && isScribe && e.sync === 'saved' && !e.voidedAt && <button className="btn btn-sm" onClick={async () => {
                  const reason = prompt('Why is this entry wrong? (min 5 characters — entry is kept, marked void)'); if (!reason) return;
                  const r = await invoke('codes.void', { id: id!, eventId: e.id, body: { reason } }); if (!r.ok) alert(errorText(r)); await load();
                }}>Void</button>}</td>
              </tr>
            ))}
          </tbody></table>
        </div>
      </div>

      {isScribe && <BackEntry onAdd={(kind, d, offset, noteText) => add(kind, d, { tOffsetMs: offset, entryMode: 'back_entry', entryNote: noteText })} />}

      {live && !ended && isScribe && <EndCode id={id!} version={data.session.version} onDone={load} />}
      {practice && !practiceEnded && <div className="actions"><button className="btn" onClick={() => setPracticeEnded(true)}>End practice</button><button className="btn" onClick={() => setRoute({ kind: 'sub', code: 'Med1d' })}>Exit</button></div>}
      {ended && <Summary events={merged} elapsed={elapsed} outcome={live ? data.session.outcome : 'practice'} />}
      {live && ended && <Debrief id={id!} existing={data.debrief} onDone={load} />}
    </section>
  );
}

function BackEntry({ onAdd }: { onAdd: (k: CodeEventKind, d: Record<string, unknown>, offset: number, note: string) => void }) {
  const [open, setOpen] = useState(false);
  const [f, setF] = useState({ at: '', kind: 'drug', detail: '', note: '' });
  if (!open) return <button className="link small" onClick={() => setOpen(true)}>+ Back-enter an event from paper / memory (actual time + reason)</button>;
  const parse = (): number | null => { const m = /^(\d{1,3}):([0-5]\d)$/.exec(f.at.trim()); return m ? (Number(m[1]) * 60 + Number(m[2])) * 1000 : null; };
  const build = (): Record<string, unknown> | null => {
    switch (f.kind) {
      case 'drug': { const [drug, ...dose] = f.detail.split(':'); return ARREST_DRUGS.some(x => x.id === drug) && dose.join(':').trim() ? { drug, dose: dose.join(':').trim() } : null; }
      case 'shock': return Number(f.detail) > 0 ? { energyJ: Number(f.detail) } : null;
      case 'rhythm_check': return RHYTHMS.some(r => r.id === f.detail) ? { rhythm: f.detail } : null;
      case 'access': return ['IV', 'IO'].includes(f.detail) ? { route: f.detail } : null;
      default: return f.detail.trim() ? { text: f.detail.trim() } : null;
    }
  };
  const hint: Record<string, string> = { drug: 'drug:dose — e.g. epinephrine:1 mg IV', shock: 'energy in J — e.g. 200', rhythm_check: 'vf | pvt | pea | asystole | pulse', access: 'IV or IO', note: 'text' };
  const off = parse(); const d = build();
  return (
    <div className="card inline-form">
      <label>Actual time (mm:ss from start) <input value={f.at} onChange={e => setF({ ...f, at: e.target.value })} placeholder="03:30" size={6} /></label>
      <label>Event <select value={f.kind} onChange={e => setF({ ...f, kind: e.target.value })}>{Object.keys(hint).map(k => <option key={k} value={k}>{KIND_LABEL[k] ?? k}</option>)}</select></label>
      <label className="grow">Detail <input value={f.detail} onChange={e => setF({ ...f, detail: e.target.value })} placeholder={hint[f.kind]} /></label>
      <label className="grow">Why entered late (required) <input value={f.note} onChange={e => setF({ ...f, note: e.target.value })} /></label>
      <button className="btn" disabled={off == null || !d || f.note.trim().length < 3} onClick={() => { onAdd(f.kind as CodeEventKind, d!, off!, f.note.trim()); setF({ at: '', kind: f.kind, detail: '', note: '' }); }}>Add back-entry</button>
      <button className="link small" onClick={() => setOpen(false)}>close</button>
    </div>
  );
}

function EndCode({ id, version, onDone }: { id: string; version: number; onDone: () => Promise<void> }) {
  const [outcome, setOutcome] = useState('');
  return (
    <div className="card inline-form">
      <label>End code — outcome <select value={outcome} onChange={e => setOutcome(e.target.value)}><option value="">choose…</option>
        <option value="rosc_sustained">Sustained ROSC</option><option value="death">Death (resuscitation stopped)</option><option value="transferred_ongoing">Transferred with CPR ongoing</option><option value="stopped_other">Stopped — other</option></select></label>
      <button className="btn btn-danger" disabled={!outcome} onClick={async () => {
        if (!confirm('End this code? Further entries will require back-entry with a reason.')) return;
        const r = await invoke('codes.end', { id, body: { outcome, expectedVersion: version } }); if (!r.ok) alert(errorText(r)); await onDone();
      }}>End code</button>
    </div>
  );
}

function Summary({ events, elapsed, outcome }: { events: Ev[]; elapsed: number; outcome: string }) {
  const valid = events.filter(e => !e.voidedAt);
  return (
    <div className="card print-area">
      <div className="card-head"><h3>Code summary</h3><button className="btn" onClick={() => window.print()}>Print</button></div>
      <p>Duration {fmtClock(elapsed)} · outcome <strong>{outcome.replace('_', ' ')}</strong> · {valid.filter(e => e.kind === 'shock').length} shocks · {valid.filter(e => e.kind === 'drug').length} drug doses · {events.filter(e => e.voidedAt).length} voided entries</p>
      <ol className="small">{valid.map(e => <li key={e.id}>{fmtClock(e.tOffsetMs)} — {describe(e)}{e.entryMode === 'back_entry' ? ' (back-entered)' : ''}</li>)}</ol>
    </div>
  );
}

function Debrief({ id, existing, onDone }: { id: string; existing: any; onDone: () => Promise<void> }) {
  const [f, setF] = useState({ wentWell: existing?.wentWell ?? '', toImprove: existing?.toImprove ?? '', actions: existing?.actions ?? '' });
  const [msg, setMsg] = useState<string | null>(null);
  return (
    <div className="card">
      <h3>Debrief {existing && <span className="small muted">saved {fmtTime(existing.recordedAt)}</span>}</h3>
      <div className="three-col">
        <label>What went well <textarea rows={3} value={f.wentWell} onChange={e => setF({ ...f, wentWell: e.target.value })} /></label>
        <label>To improve <textarea rows={3} value={f.toImprove} onChange={e => setF({ ...f, toImprove: e.target.value })} /></label>
        <label>Actions / owners <textarea rows={3} value={f.actions} onChange={e => setF({ ...f, actions: e.target.value })} /></label>
      </div>
      <button className="btn" onClick={async () => { const r = await invoke('codes.debrief', { id, body: f }); setMsg(r.ok ? 'Saved' : errorText(r)); await onDone(); }}>Save debrief</button> {msg && <span className="small">{msg}</span>}
    </div>
  );
}
