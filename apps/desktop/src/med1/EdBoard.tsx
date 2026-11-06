import { useState } from 'react';
import { invoke } from '../api';
import type { Route } from '../App';
import { TriagePill, fmtDur, minutesSince, newKey, shortTime, useAction, usePoll, useTick } from './common';

const TARGET_MIN: Record<string, number> = { RED: 0, YELLOW: 30, GREEN: 60 };
const CARE_LABEL: Record<string, string> = { tertiary_immediate: 'Burn: tertiary NOW', tertiary: 'Burn: tertiary', secondary: 'Burn: secondary', primary: 'Burn: primary' };

export function EdBoard({ setRoute, canRegister, filter }: { setRoute: (r: Route) => void; canRegister: boolean; filter?: 'trauma' | 'burn' }) {
  const [rows, setRows] = useState<any[]>([]);
  const [offset, setOffset] = useState(0);
  const [recent, setRecent] = useState(false);
  const [showReg, setShowReg] = useState(false);
  const [lastLoad, setLastLoad] = useState<string | null>(null);
  const [err, setErr] = useState<string | null>(null);
  useTick(15_000);
  usePoll(async () => {
    const r = await invoke('ed.board', recent ? { include: 'recent' } : {});
    if (r.ok) { setRows(r.data.episodes); setOffset(Date.parse(r.data.serverTime) - Date.now()); setLastLoad(new Date().toISOString()); setErr(null); }
    else setErr(r.error.message);
  }, 15_000, [recent]);

  const shown = filter ? rows.filter(r => r.presentation === filter) : rows;
  const counts = { RED: 0, YELLOW: 0, GREEN: 0, none: 0 } as Record<string, number>;
  rows.filter(r => r.status !== 'departed').forEach(r => { counts[r.triageCategory ?? 'none']!++; });

  return (
    <div className="card">
      <div className="card-head">
        <h3>{filter === 'trauma' ? 'Trauma patients in ED' : filter === 'burn' ? 'Burn patients in ED' : 'Emergency department board'}</h3>
        <div className="actions">
          <span className="tri tri-red">RED {counts.RED}</span><span className="tri tri-yellow">YELLOW {counts.YELLOW}</span>
          <span className="tri tri-green">GREEN {counts.GREEN}</span><span className="tri tri-none">UNTRIAGED {counts.none}</span>
          <label className="check"><input type="checkbox" checked={recent} onChange={e => setRecent(e.target.checked)} /> show departed (24 h)</label>
          {canRegister && <button className="btn btn-primary" onClick={() => setShowReg(v => !v)}>{showReg ? 'Close' : '+ Register arrival'}</button>}
        </div>
      </div>
      <p className="muted small">Refreshes every 15 s · last update {shortTime(lastLoad)} {err && <span className="text-danger">· refresh failed: {err} — data may be stale</span>}</p>
      {showReg && <RegisterForm onDone={(id) => { setShowReg(false); setRoute({ kind: 'episode', id }); }} />}
      <table className="table board">
        <thead><tr><th>Triage</th><th>Patient</th><th>Complaint</th><th>Arrived · waiting</th><th>Area / status</th><th>Doctor</th><th>Flags</th></tr></thead>
        <tbody>
          {shown.length === 0 && <tr><td colSpan={7} className="muted">No patients.</td></tr>}
          {shown.map(r => {
            const waited = minutesSince(r.arrivalAt, offset);
            const untreated = ['waiting', 'triaged'].includes(r.status);
            const breach = untreated && r.triageCategory && waited != null && waited > TARGET_MIN[r.triageCategory]!;
            return (
              <tr key={r.id} className={`clickable ${r.status === 'departed' ? 'row-dim' : ''}`} onClick={() => setRoute({ kind: 'episode', id: r.id })}>
                <td><TriagePill cat={r.triageCategory} /></td>
                <td>
                  <strong>{r.patientLabel}</strong> {r.provisional && <span className="badge badge-warn">PROV</span>}
                  <div className="small muted">{r.uhid} · {r.sex}, {r.ageYears != null ? `${r.ageIsEstimate ? '~' : ''}${r.ageYears} y` : 'age ?'}</div>
                </td>
                <td>{r.complaint}<div className="small muted">{r.presentation.replace('_', ' ')} · {r.arrivalMode.replace('_', ' ')}</div></td>
                <td>{shortTime(r.arrivalAt)} · <span className={breach ? 'text-danger strong' : ''}>{fmtDur(waited)}{breach ? ' ⚠ over target' : ''}</span></td>
                <td><span className="badge">{r.area}</span> <span className="small">{r.status.replace('_', ' ')}</span>{r.disposition && <div className="small">→ {r.disposition.replace('_', ' ')}</div>}</td>
                <td>{r.doctor ?? <span className="muted">unassigned</span>}</td>
                <td><div className="flags-wrap">
                  {r.activeCodeId && <span className="badge badge-bad blink">CODE</span>}
                  {r.mtpActive && <span className="badge badge-bad">MTP</span>}
                  {r.mlc && <span className="badge badge-bad">MLC</span>}
                  {r.burnCareLevel && CARE_LABEL[r.burnCareLevel] && <span className="badge badge-warn">{CARE_LABEL[r.burnCareLevel]}</span>}
                  {r.openTasks > 0 && <span className="badge">{r.openTasks} task{r.openTasks > 1 ? 's' : ''}</span>}
                </div></td>
              </tr>
            );
          })}
        </tbody>
      </table>
    </div>
  );
}

function RegisterForm({ onDone }: { onDone: (episodeId: string) => void }) {
  const blank = { known: false, givenName: '', familyName: '', sexAdmin: 'unknown', ageYears: '' as string, ageIsEstimate: true, arrivalMode: 'walk_in', presentation: 'medical', complaint: '', mlc: false, massCasualty: false };
  const [f, setF] = useState(blank);
  const [key, setKey] = useState(newKey);
  const { run, busy, Status } = useAction();
  const set = (patch: Partial<typeof blank>) => { setF({ ...f, ...patch }); setKey(newKey()); };

  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    const body: Record<string, unknown> = {
      known: f.known, sexAdmin: f.sexAdmin, ageIsEstimate: f.ageIsEstimate, arrivalMode: f.arrivalMode, presentation: f.presentation,
      complaint: f.complaint, mlc: f.mlc, massCasualty: f.massCasualty,
    };
    if (f.ageYears !== '') body.ageYears = Number(f.ageYears);
    if (f.known) { body.givenName = f.givenName; if (f.familyName) body.familyName = f.familyName; }
    const r = await run('ed.register', { idempotencyKey: key, body }, 'Registered');
    if (r?.ok) onDone(r.data.episodeId);
  };

  return (
    <form className="reg-form" onSubmit={submit}>
      <div className="seg" role="radiogroup" aria-label="Identity">
        <button type="button" className={!f.known ? 'on' : ''} onClick={() => set({ known: false, givenName: '', familyName: '' })}>Unknown / unidentified</button>
        <button type="button" className={f.known ? 'on' : ''} onClick={() => set({ known: true })}>Known name</button>
      </div>
      <div className="inline-form">
        {f.known && <>
          <label>Given name <input value={f.givenName} onChange={e => set({ givenName: e.target.value })} required /></label>
          <label>Family name <input value={f.familyName} onChange={e => set({ familyName: e.target.value })} /></label>
        </>}
        <label>Sex <select value={f.sexAdmin} onChange={e => set({ sexAdmin: e.target.value })}><option value="unknown">unknown</option><option>male</option><option>female</option><option>other</option></select></label>
        <label>Age (y) <input type="number" min={0} max={129} step="any" value={f.ageYears} onChange={e => set({ ageYears: e.target.value })} size={5} /></label>
        <label className="check"><input type="checkbox" checked={f.ageIsEstimate} onChange={e => set({ ageIsEstimate: e.target.checked })} /> age estimated</label>
        <label>Arrival <select value={f.arrivalMode} onChange={e => set({ arrivalMode: e.target.value })}>{['walk_in', 'ambulance', 'police', 'referred', 'other'].map(x => <option key={x} value={x}>{x.replace('_', ' ')}</option>)}</select></label>
        <label>Presentation <select value={f.presentation} onChange={e => set({ presentation: e.target.value })}>
          <option value="medical">medical</option><option value="trauma">trauma</option><option value="burn">burn</option><option value="cardiac_arrest">cardiac arrest</option></select></label>
        <label className="grow">Presenting complaint <input value={f.complaint} onChange={e => set({ complaint: e.target.value })} minLength={2} required /></label>
        <label className="check"><input type="checkbox" checked={f.mlc} onChange={e => set({ mlc: e.target.checked })} /> Medico-legal case</label>
        <label className="check"><input type="checkbox" checked={f.massCasualty} onChange={e => set({ massCasualty: e.target.checked })} /> Mass casualty</label>
        <button className="btn btn-primary" disabled={busy}>Register &amp; open</button>
        <Status />
      </div>
      <p className="small muted">Registration never requires payment or insurance. Unknown patients receive a temporary alias and a provisional UHID; identity is reconciled later by records staff — never by automatic merge.</p>
    </form>
  );
}
