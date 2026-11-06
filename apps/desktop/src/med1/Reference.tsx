import { CONTENT, H_AND_T, INJURY_PATHWAYS } from '@mohan/shared';
import { useEffect, useState } from 'react';
import { errorText, fmtTime, invoke } from '../api';
import type { Route } from '../App';
import { useAction } from './common';

const ACLS_DRUGS: [string, string, string][] = [
  ['Epinephrine', 'Arrest: 1 mg IV/IO every 3–5 min. Infusion (bradycardia/shock): 2–10 mcg/min. Anaphylaxis: 0.3–0.5 mg IM.', 'Distinguish 1:1000 vs 1:10 000 concentrations.'],
  ['Amiodarone', 'Pulseless VF/VT: 300 mg, then 150 mg (max 450 mg). VT with pulse: 150 mg over 10 min then infusion.', 'Hypotension, bradycardia; not via ET tube; avoid in 2nd/3rd-degree block.'],
  ['Lidocaine', 'Arrest: 1–1.5 mg/kg, then 0.5–0.75 mg/kg in 5–10 min; maintenance 1–4 mg/min.', 'Alternative when amiodarone unavailable; caution renal failure.'],
  ['Atropine', 'Symptomatic bradycardia: 0.5–1 mg IV, repeat every 3–5 min to max 3 mg.', 'Ineffective in denervated hearts; avoid in glaucoma/tachyarrhythmia.'],
  ['Adenosine', 'Stable narrow regular SVT: 6 mg rapid IV push + flush; 12 mg if needed.', 'Flushing, chest heaviness; caution asthma.'],
  ['Magnesium sulfate', 'Torsades: 1–2 g IV (push in arrest; over 5–60 min with pulse).', 'Caution renal failure.'],
  ['Dopamine', 'Bradycardia/shock: 2–20 mcg/kg/min titrated.', 'Fluid-resuscitate first.'],
  ['Procainamide', 'Stable wide-QRS tachycardia: 20–50 mg/min until response, hypotension, QRS +50% or 17 mg/kg.', 'Not with amiodarone; avoid long QT / CHF.'],
];

export function CodesHome({ setRoute, canRun }: { setRoute: (r: Route) => void; canRun: boolean }) {
  const [codes, setCodes] = useState<any[]>([]);
  const [err, setErr] = useState<string | null>(null);
  useEffect(() => { if (canRun) invoke('codes.list', {}).then(r => r.ok ? setCodes(r.data.codes) : setErr(errorText(r))); }, [canRun]);
  return (
    <>
      {canRun && <div className="card">
        <div className="card-head"><h3>Codes (last 7 days)</h3>
          <div className="actions"><button className="btn" onClick={() => setRoute({ kind: 'practice', population: 'adult' })}>Practice code (adult)</button></div></div>
        {err && <p className="alert alert-error">{err}</p>}
        <p className="small muted">Start a real code from the patient's ED episode (Code / ACLS tab) so every event is tied to the correct identity.</p>
        <table className="table"><thead><tr><th>Patient</th><th>Location</th><th>Started</th><th>Status</th><th>Scribe</th><th /></tr></thead><tbody>
          {codes.length === 0 && <tr><td colSpan={6} className="muted">No codes.</td></tr>}
          {codes.map(c => <tr key={c.id} className={c.status === 'active' ? 'row-bg' : ''}><td>{c.patientLabel} <span className="small muted">{c.uhid}</span></td><td>{c.location}</td><td>{fmtTime(c.startedAt)}</td>
            <td>{c.status === 'active' ? <span className="badge badge-bad blink">ACTIVE</span> : c.outcome?.replace('_', ' ')}</td><td>{c.scribe}</td>
            <td><button className="btn btn-sm" onClick={() => setRoute({ kind: 'code', id: c.id })}>Open</button></td></tr>)}
        </tbody></table>
      </div>}
      <AclsReference />
    </>
  );
}

export function AclsReference() {
  const algos = CONTENT.filter(c => c.ownerCode === 'Med1d');
  return (
    <div className="card">
      <h3>ACLS reference</h3>
      <p className="small muted">Structured from the supplied ACLS Provider Handbook (2020–2025; AHA/ILCOR 2020). Reference only — local approval status is shown in the Edu3d registry.</p>
      <div className="ref-grid">
        {algos.map(a => <div key={a.code} className="ref-card"><h4>{a.title}</h4><p className="small">{a.summary}</p></div>)}
        <div className="ref-card"><h4>Reversible causes — H's &amp; T's</h4><ul className="small cols-2">{H_AND_T.map(h => <li key={h}>{h}</li>)}</ul></div>
        <div className="ref-card"><h4>High-quality CPR</h4><ul className="small">
          <li>Rate 100–120/min, depth 5–6 cm, full recoil, minimal interruptions (&lt;10 s).</li>
          <li>30:2 without advanced airway; 1 breath every 6 s with advanced airway.</li>
          <li>ETCO₂ target 10–20 mmHg during CPR; &lt;10 → improve quality.</li>
          <li>Avoid hyperventilation.</li></ul></div>
      </div>
      <h4>Drugs</h4>
      <table className="table dense"><thead><tr><th>Drug</th><th>Dose (adult)</th><th>Cautions</th></tr></thead>
        <tbody>{ACLS_DRUGS.map(([d, dose, c]) => <tr key={d}><td><strong>{d}</strong></td><td>{dose}</td><td className="small">{c}</td></tr>)}</tbody></table>
    </div>
  );
}

export function TraumaReference() {
  return (
    <div className="card">
      <h3>Trauma injury pathways (STG Trauma)</h3>
      <div className="ref-grid">{INJURY_PATHWAYS.map(p => <div key={p.id} className="ref-card"><h4>{p.title} <span className="small muted">{p.chapter}</span></h4><ul className="small">{p.points.map(x => <li key={x}>{x}</li>)}</ul></div>)}</div>
    </div>
  );
}

// ---------------- Edu3d protocol registry ----------------
export function ContentRegistry({ canApprove }: { canApprove: boolean }) {
  const [data, setData] = useState<any>(null);
  const [form, setForm] = useState<Record<string, { note: string; reviewDue: string }>>({});
  const { run, Status } = useAction();
  const load = async () => { const r = await invoke('content.list', {}); if (r.ok) setData(r.data); };
  useEffect(() => { void load(); }, []);
  if (!data) return null;
  const owners = [...new Set<string>(data.items.map((i: any) => i.ownerCode))].sort();
  const oneYear = new Date(Date.now() + 365 * 86_400_000).toISOString().slice(0, 10);
  return (
    <div className="card">
      <div className="card-head"><h3>Clinical protocol registry</h3><Status /></div>
      <p className="small muted">Every calculator, score, checklist and algorithm used by the Medical ring, with its source, version and approval state. Unapproved content is shown as reference with a warning; a burn fluid plan cannot become an order until its protocol is approved here.</p>
      {owners.map(o => (
        <div key={o}>
          <h4 className="code">{o}</h4>
          {data.items.filter((i: any) => i.ownerCode === o).map((i: any) => {
            const k = `${i.code}@${i.version}`;
            const f = form[k] ?? { note: '', reviewDue: oneYear };
            return (
              <div key={k} className={`reg-item st-${i.status}`}>
                <div className="reg-head"><strong>{i.title}</strong> <span className="code small">{k}</span> <span className={`badge reg-${i.status}`}>{i.status.replace('_', ' ')}</span>
                  {i.approvedBy && <span className="small muted"> by {i.approvedBy} · review due {String(i.reviewDue).slice(0, 10)}</span>}</div>
                <p className="small">{i.summary}</p>
                {i.sources?.length > 0 && <p className="small muted">Source: {i.sources.map((s: any) => `${data.sources[s.doc].title} — p. ${s.pages}`).join('; ')}</p>}
                {i.reviewNotes?.map((n: string) => <p key={n} className="small review-note">⚠ {n}</p>)}
                {canApprove && i.status === 'in_review' && (
                  <div className="inline-form">
                    <label className="grow">Approval note (committee, date) <input value={f.note} onChange={e => setForm({ ...form, [k]: { ...f, note: e.target.value } })} /></label>
                    <label>Review due <input type="date" value={f.reviewDue} onChange={e => setForm({ ...form, [k]: { ...f, reviewDue: e.target.value } })} /></label>
                    <button className="btn btn-primary btn-sm" disabled={f.note.trim().length < 10} onClick={async () => { const r = await run('content.approve', { code: i.code, version: i.version, body: f }, `Approved ${k}`); if (r?.ok) await load(); }}>Approve</button>
                  </div>
                )}
                {canApprove && i.status === 'approved' && <button className="btn btn-sm" onClick={async () => { const note = prompt('Reason for retiring (min 10 characters)'); if (!note) return; const r = await run('content.retire', { code: i.code, version: i.version, body: { note } }, `Retired ${k}`); if (r?.ok) await load(); }}>Retire</button>}
              </div>
            );
          })}
        </div>
      ))}
      <h4>Sources</h4>
      <ul className="small">{Object.entries(data.sources).map(([k, s]: [string, any]) => <li key={k}><strong>{s.title}</strong> — {s.publisher} ({s.jurisdiction}). <em>{s.licence}</em></li>)}</ul>
    </div>
  );
}
