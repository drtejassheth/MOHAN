import {
  CHECKLISTS, GCS_EYE, GCS_MOTOR, GCS_VERBAL, GCS_VERBAL_UNDER4, INJURY_PATHWAYS, RESUSCITATION_RESPONSE, TRAUMA_RED_FLAGS, gcs as calcGcs,
  shockClass, type TriageSuggestion,
} from '@mohan/shared';
import { useCallback, useEffect, useRef, useState } from 'react';
import { invoke } from '../api';
import type { Me, Route } from '../App';
import { BurnsPanel } from './Burns';
import {
  ContentBadge, NumField, PatientBanner, TriagePill, fromLocalInput, fmtTime, shortTime, statusOf, toLocalInput, useAction, type EpisodeBundle,
} from './common';

type Tab = 'triage' | 'abcde' | 'trauma' | 'burns' | 'code' | 'flow';

export function EpisodeView({ id, me, setRoute }: { id: string; me: Me; setRoute: (r: Route) => void }) {
  const [b, setB] = useState<EpisodeBundle | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [tab, setTab] = useState<Tab>('triage');
  const perms = new Set(me.permissions);
  const load = useCallback(async () => {
    const r = await invoke('ed.episode', { id });
    if (r.ok) { setB(r.data); setErr(null); } else setErr(r.error.message);
  }, [id]);
  useEffect(() => { void load(); }, [load]);
  const first = useRef(true);
  useEffect(() => {
    if (!b || !first.current) return;
    first.current = false;
    setTab(b.episode.presentation === 'burn' ? 'burns' : b.episode.presentation === 'cardiac_arrest' ? 'code' : b.episode.triageCategory ? (b.episode.presentation === 'trauma' ? 'trauma' : 'abcde') : 'triage');
  }, [b]);

  if (err) return <div className="card alert alert-error">{err}</div>;
  if (!b) return <p className="muted">Loading…</p>;
  const closed = b.episode.status === 'departed';
  const tabs: [Tab, string][] = [['triage', 'Triage'], ['abcde', 'ABCDE'], ['trauma', 'Trauma'], ['burns', 'Burns'], ['code', 'Code / ACLS'], ['flow', 'Flow & disposition']];
  return (
    <section>
      <button className="link small" onClick={() => setRoute({ kind: 'sub', code: 'Med1a' })}>← ED board</button>
      <PatientBanner b={b} />
      {closed && <p className="alert alert-info">Episode ended {fmtTime(b.episode.departedAt)} — read-only.</p>}
      <div className="tabs" role="tablist">
        {tabs.map(([t, label]) => <button key={t} role="tab" aria-selected={tab === t} className={tab === t ? 'on' : ''} onClick={() => setTab(t)}>{label}</button>)}
      </div>
      {tab === 'triage' && <TriagePanel b={b} perms={perms} reload={load} />}
      {tab === 'abcde' && <ChecklistPanel b={b} codes={['checklist.abcde-ed']} perms={perms} reload={load} />}
      {tab === 'trauma' && <TraumaPanel b={b} perms={perms} reload={load} />}
      {tab === 'burns' && <BurnsPanel b={b} perms={perms} reload={load} />}
      {tab === 'code' && <CodePanel b={b} perms={perms} setRoute={setRoute} reload={load} />}
      {tab === 'flow' && <FlowPanel b={b} perms={perms} reload={load} />}
    </section>
  );
}

// ---------------- Triage ----------------
const GENERAL_FLAGS = new Set(['compromised_airway', 'laboured_breathing', 'deteriorating_in_yellow']);

function TriagePanel({ b, perms, reload }: { b: EpisodeBundle; perms: Set<string>; reload: () => Promise<void> }) {
  const presentation = ['trauma', 'burn'].includes(b.episode.presentation) ? 'trauma' : 'medical';
  const [v, setV] = useState<Record<string, number | null>>({ spo2: null, sbp: null, hr: null, rr: null, gcs: null, temp: null });
  const [flags, setFlags] = useState<string[]>([]);
  const [obs, setObs] = useState<boolean | null>(null);
  const [preview, setPreview] = useState<TriageSuggestion | null>(null);
  const [final, setFinal] = useState<string | null>(null);
  const [reason, setReason] = useState('');
  const { run, busy, Status } = useAction();
  const canTriage = perms.has('Med1a:triage.record') && b.episode.status !== 'departed';

  useEffect(() => {
    const t = setTimeout(async () => {
      const r = await invoke('ed.triagePreview', { body: { presentation, ageYears: b.patient.ageYears, vitals: v, redFlags: flags, needsObservation: obs } });
      if (r.ok) { setPreview(r.data); if (r.data.suggested) setFinal(r.data.suggested); }
    }, 250);
    return () => clearTimeout(t);
  }, [JSON.stringify(v), flags.join(), obs]); // eslint-disable-line

  const overriding = preview?.suggested && final && final !== preview.suggested;
  const submit = async () => {
    if (!final) return;
    const body: Record<string, unknown> = { vitals: Object.fromEntries(Object.entries(v).filter(([, x]) => x != null)), redFlags: flags, needsObservation: obs, finalCategory: final };
    if (overriding || reason) body.overrideReason = reason;
    const r = await run('ed.triage', { id: b.episode.id, body }, `Triage ${final} recorded`);
    if (r?.ok) { await reload(); setReason(''); }
  };

  const flagList = TRAUMA_RED_FLAGS.filter(f => presentation === 'trauma' || GENERAL_FLAGS.has(f.id));
  return (
    <div className="two-col wide-left">
      <div className="card">
        <h3>Triage assessment</h3>
        <ContentBadge status={statusOf(b, 'triage.ed-instability')} label="ED triage (STG Trauma pp. 6–7)" />
        {canTriage ? <>
          <div className="vitals">
            <NumField label="SpO₂" unit="%" value={v.spo2!} onChange={x => setV({ ...v, spo2: x })} min={0} max={100} />
            <NumField label="Systolic BP" unit="mmHg" value={v.sbp!} onChange={x => setV({ ...v, sbp: x })} />
            <NumField label="Pulse" unit="/min" value={v.hr!} onChange={x => setV({ ...v, hr: x })} />
            <NumField label="Resp. rate" unit="/min" value={v.rr!} onChange={x => setV({ ...v, rr: x })} />
            <NumField label="GCS" unit="3–15" value={v.gcs!} onChange={x => setV({ ...v, gcs: x })} min={3} max={15} step={1} />
            <NumField label="Temp" unit="°C" value={v.temp!} onChange={x => setV({ ...v, temp: x })} />
          </div>
          <fieldset><legend>{presentation === 'trauma' ? 'Red criteria (trauma)' : 'Airway / breathing red criteria'}</legend>
            <div className="flag-grid">{flagList.map(f => (
              <label key={f.id} className="check"><input type="checkbox" checked={flags.includes(f.id)} onChange={e => setFlags(e.target.checked ? [...flags, f.id] : flags.filter(x => x !== f.id))} /> {f.label}</label>
            ))}</div>
          </fieldset>
          {presentation === 'trauma' && (
            <div className="seg" role="radiogroup" aria-label="Needs investigation or observation">
              <span className="small strong">Stable ABCD — needs investigation/observation?</span>
              {([[true, 'Yes'], [false, 'No (minor injury)'], [null, 'Not stated']] as const).map(([val, l]) => (
                <button key={String(val)} type="button" className={obs === val ? 'on' : ''} onClick={() => setObs(val)}>{l}</button>
              ))}
            </div>
          )}
          {preview && (
            <div className={`suggest suggest-${(preview.suggested ?? 'none').toLowerCase()}`}>
              <div><strong>Protocol suggestion:</strong> {preview.suggested ? <TriagePill cat={preview.suggested} /> : <em>{preview.status === 'incomplete' ? 'Incomplete — assessor decides' : 'Clinical assessment required'}</em>}</div>
              <ul>{preview.reasons.map(r => <li key={r}>{r}</li>)}</ul>
              {preview.missing.length > 0 && <p className="small"><strong>Missing (not assumed normal):</strong> {preview.missing.join(', ')}</p>}
            </div>
          )}
          <div className="seg" role="radiogroup" aria-label="Final triage category">
            <span className="small strong">Final category:</span>
            {(['RED', 'YELLOW', 'GREEN'] as const).map(c => <button key={c} type="button" className={`tri-btn tri-${c.toLowerCase()} ${final === c ? 'on' : ''}`} onClick={() => setFinal(c)}>{c}</button>)}
          </div>
          {(overriding || (!preview?.suggested && final)) && (
            <label className="grow">{overriding ? `Reason for assigning ${final} instead of ${preview!.suggested} (required)` : 'Clinical rationale (recommended)'}
              <input value={reason} onChange={e => setReason(e.target.value)} minLength={overriding ? 5 : 0} /></label>
          )}
          <div className="actions"><button className="btn btn-primary" disabled={busy || !final || (!!overriding && reason.trim().length < 5)} onClick={submit}>Record triage</button><Status /></div>
          <p className="small muted">Target: RED immediate · YELLOW within 30 min · GREEN within 60 min. Triage and stabilisation never wait for payment.</p>
        </> : <p className="muted">{b.episode.status === 'departed' ? 'Episode closed.' : 'Your role cannot record triage.'}</p>}
      </div>
      <div className="card">
        <h3>Triage history</h3>
        {b.triage.length === 0 && <p className="muted">Not yet triaged.</p>}
        {b.triage.map(t => (
          <div key={t.id} className="hist">
            <div><TriagePill cat={t.finalCategory} /> <span className="small">{shortTime(t.observedAt)} · {t.assessedBy}</span></div>
            <div className="small">Suggested: {t.suggested ?? '—'} ({t.suggestionStatus.replace('_', ' ')}){t.overrideReason && <> · <strong>Override:</strong> {t.overrideReason}</>}</div>
            <div className="small muted">{Object.entries(t.inputs.vitals ?? {}).map(([k, x]) => `${k} ${x}`).join(' · ') || 'no vitals'}</div>
          </div>
        ))}
      </div>
    </div>
  );
}

// ---------------- Checklists ----------------
export function ChecklistPanel({ b, codes, perms, reload }: { b: EpisodeBundle; codes: string[]; perms: Set<string>; reload: () => Promise<void> }) {
  const { run, Status } = useAction();
  const state = new Map(b.checklist.map(c => [`${c.checklistCode}:${c.itemId}`, c]));
  const closed = b.episode.status === 'departed';
  return (
    <>
      {codes.map(code => {
        const def = CHECKLISTS.find(c => c.code === code)!;
        const perm = def.ownerCode === 'Med1b' ? 'Med1b:trauma.record' : def.ownerCode === 'Med1c' ? 'Med1c:burn.assess' : 'Med1a:episode.update';
        const can = perms.has(perm) && !closed;
        return (
          <div key={code} className="card">
            <div className="card-head"><h3>{def.title}</h3><Status /></div>
            <ContentBadge status={statusOf(b, code)} />
            <div className="checklist-grid">
              {def.sections.map(s => (
                <div key={s.id} className="ck-section">
                  <h4>{s.title}</h4>
                  {s.items.map(i => {
                    const cur = state.get(`${code}:${i.id}`);
                    return (
                      <div key={i.id} className={`ck-item ck-${cur?.state ?? 'none'}`}>
                        <div>{i.text}{cur && <div className="small muted">{cur.state.replace('_', ' ')} · {cur.recordedBy} · {shortTime(cur.recordedAt)}</div>}</div>
                        {can && <div className="ck-actions">
                          {(['done', 'not_applicable', 'not_done'] as const).map(st => (
                            <button key={st} className={`btn btn-sm ${cur?.state === st ? 'btn-primary' : ''}`} aria-pressed={cur?.state === st}
                              onClick={async () => { const r = await run('ed.checklist', { id: b.episode.id, body: { checklistCode: code, itemId: i.id, state: st } }); if (r?.ok) await reload(); }}>
                              {st === 'done' ? '✓ Done' : st === 'not_applicable' ? 'N/A' : 'Not done'}
                            </button>
                          ))}
                        </div>}
                      </div>
                    );
                  })}
                </div>
              ))}
            </div>
          </div>
        );
      })}
    </>
  );
}

// ---------------- Trauma ----------------
function TraumaPanel({ b, perms, reload }: { b: EpisodeBundle; perms: Set<string>; reload: () => Promise<void> }) {
  const last = b.trauma[0];
  const [f, setF] = useState({
    mechanism: last?.mechanism ?? '', injuryAt: toLocalInput(last?.injuryAt), injuryPlace: last?.injuryPlace ?? '', occupational: last?.occupational ?? false,
    e: (last?.gcsE ?? '') as string, v: (last?.gcsV ?? '') as string, m: (last?.gcsM ?? '') as string, under4: false, loss: null as number | null, bd: null as number | null, hr: null as number | null,
    response: '' as string, pathways: (last?.pathways ?? []) as string[], notes: '',
  });
  const { run, busy, Status } = useAction();
  const mtpAct = useAction();
  const [mtpReason, setMtpReason] = useState('');
  const can = perms.has('Med1b:trauma.record') && b.episode.status !== 'departed';
  const gcsComplete = f.e !== '' && f.v !== '' && f.m !== '';
  const gc = (() => { if (!gcsComplete) return null; try { return calcGcs({ e: f.e === 'NT' ? 'NT' : Number(f.e), v: f.v === 'NT' ? 'NT' : Number(f.v), m: f.m === 'NT' ? 'NT' : Number(f.m) }); } catch { return null; } })();
  const sh = shockClass({ estimatedLossPct: f.loss, baseDeficit: f.bd, hr: f.hr });
  const activeMtp = b.mtp.find(m => !m.deactivatedAt);
  const verbal = f.under4 ? GCS_VERBAL_UNDER4 : GCS_VERBAL;

  const submit = async () => {
    const body: Record<string, unknown> = {
      mechanism: f.mechanism, occupational: f.occupational, pathways: f.pathways,
      gcs: { e: f.e === 'NT' ? 'NT' : Number(f.e), v: f.v === 'NT' ? 'NT' : Number(f.v), m: f.m === 'NT' ? 'NT' : Number(f.m), childUnder4: f.under4 },
      shock: { estimatedLossPct: f.loss, baseDeficit: f.bd, hr: f.hr },
    };
    if (f.injuryAt) body.injuryAt = fromLocalInput(f.injuryAt);
    if (f.injuryPlace) body.injuryPlace = f.injuryPlace;
    if (f.response) body.response = f.response;
    if (f.notes) body.notes = f.notes;
    const r = await run('ed.trauma', { id: b.episode.id, body }, 'Trauma assessment recorded');
    if (r?.ok) await reload();
  };

  return (
    <>
      <div className={`card mtp-card ${activeMtp ? 'mtp-on' : ''}`}>
        <div className="card-head">
          <h3>Massive transfusion protocol {activeMtp ? <span className="badge badge-bad blink">ACTIVE since {shortTime(activeMtp.activatedAt)}</span> : <span className="badge">not active</span>}</h3>
          <mtpAct.Status />
        </div>
        {perms.has('Med1b:mtp.activate') && b.episode.status !== 'departed' ? (
          <div className="inline-form">
            <label className="grow">{activeMtp ? 'Deactivation reason' : 'Activation reason'} <input value={mtpReason} onChange={e => setMtpReason(e.target.value)} placeholder={activeMtp ? 'e.g. haemorrhage controlled' : 'e.g. class III shock, transient responder'} /></label>
            {activeMtp
              ? <button className="btn" disabled={mtpReason.trim().length < 5} onClick={async () => { const r = await mtpAct.run('ed.mtpDeactivate', { id: b.episode.id, body: { reason: mtpReason } }, 'MTP deactivated'); if (r?.ok) { setMtpReason(''); await reload(); } }}>Deactivate MTP</button>
              : <button className="btn btn-danger" disabled={mtpReason.trim().length < 5} onClick={async () => {
                  if (!confirm('Activate the MASSIVE TRANSFUSION PROTOCOL? The blood bank (Med4c) receives an emergency task immediately.')) return;
                  const r = await mtpAct.run('ed.mtpActivate', { id: b.episode.id, body: { reason: mtpReason } }, 'MTP activated — blood bank notified'); if (r?.ok) { setMtpReason(''); await reload(); }
                }}>ACTIVATE MTP</button>}
          </div>
        ) : <p className="small muted">MTP activation requires doctor privileges.</p>}
        <p className="small muted">STG: initiate for class III/IV shock; if crossmatched blood unavailable, O-neg PRBCs for females of reproductive age, O-pos for others, AB plasma. ATLS 11: balanced 1:1:1 transfusion, minimise crystalloid. Activation creates the request; it does not mean blood has been issued.</p>
      </div>

      <div className="two-col wide-left">
        <div className="card">
          <h3>Trauma assessment</h3>
          <ContentBadge status={statusOf(b, 'calc.hemorrhagic-shock-class')} label="Shock class / GCS (STG Trauma pp. 22–24, 34)" />
          {can ? <>
            <div className="inline-form">
              <label className="grow">Mechanism <input value={f.mechanism} onChange={e => setF({ ...f, mechanism: e.target.value })} placeholder="e.g. RTA — two-wheeler vs truck" /></label>
              <label>Injury time <input type="datetime-local" value={f.injuryAt} onChange={e => setF({ ...f, injuryAt: e.target.value })} /></label>
              <label>Place <input value={f.injuryPlace} onChange={e => setF({ ...f, injuryPlace: e.target.value })} /></label>
              <label className="check"><input type="checkbox" checked={f.occupational} onChange={e => setF({ ...f, occupational: e.target.checked })} /> Occupational injury</label>
            </div>
            <fieldset><legend>Glasgow Coma Scale {gc ? <strong>— {gc.text}{gc.severity ? ` (${gc.severity})` : ''}</strong> : <em>— not assessed (no default is assumed)</em>}{last && <span className="small muted"> · pre-filled from {shortTime(last.recordedAt)} — re-assess</span>}</legend>
              <div className="inline-form">
                <label>Eye <select value={f.e} onChange={e => setF({ ...f, e: e.target.value })}><option value="">— select —</option>{GCS_EYE.map(([n, l]) => <option key={n} value={n}>{n} {l}</option>)}<option value="NT">NT non-testable</option></select></label>
                <label>Verbal <select value={f.v} onChange={e => setF({ ...f, v: e.target.value })}><option value="">— select —</option>{verbal.map(([n, l]) => <option key={n} value={n}>{n} {l}</option>)}<option value="NT">NT non-testable</option></select></label>
                <label>Motor <select value={f.m} onChange={e => setF({ ...f, m: e.target.value })}><option value="">— select —</option>{GCS_MOTOR.map(([n, l]) => <option key={n} value={n}>{n} {l}</option>)}<option value="NT">NT non-testable</option></select></label>
                <label className="check"><input type="checkbox" checked={f.under4} onChange={e => setF({ ...f, under4: e.target.checked })} /> Child &lt;4 y (modified verbal)</label>
              </div>
            </fieldset>
            <fieldset><legend>Haemorrhagic shock {sh.shockClass && <strong>— Class {['', 'I', 'II', 'III', 'IV'][sh.shockClass]} · blood: {sh.bloodProducts}</strong>}</legend>
              <div className="inline-form">
                <NumField label="Est. blood loss" unit="%" value={f.loss} onChange={x => setF({ ...f, loss: x })} />
                <NumField label="Base deficit" unit="mEq/L" value={f.bd} onChange={x => setF({ ...f, bd: x })} />
                <NumField label="Heart rate" unit="/min" value={f.hr} onChange={x => setF({ ...f, hr: x })} />
                <label>Response to resuscitation <select value={f.response} onChange={e => setF({ ...f, response: e.target.value })}>
                  <option value="">not yet assessed</option>{Object.entries(RESUSCITATION_RESPONSE).map(([k, r]) => <option key={k} value={k}>{r.label}</option>)}</select></label>
              </div>
              <ul className="small">{sh.criteria.map(c => <li key={c}>{c}</li>)}</ul>
              {f.response && <p className="small"><strong>{RESUSCITATION_RESPONSE[f.response as keyof typeof RESUSCITATION_RESPONSE].label}:</strong> blood loss {RESUSCITATION_RESPONSE[f.response as keyof typeof RESUSCITATION_RESPONSE].loss}; {RESUSCITATION_RESPONSE[f.response as keyof typeof RESUSCITATION_RESPONSE].blood}; surgery {RESUSCITATION_RESPONSE[f.response as keyof typeof RESUSCITATION_RESPONSE].surgery}.</p>}
              {sh.mtpIndicated && !activeMtp && <p className="alert alert-error">Class III/IV pattern — STG advises initiating the massive haemorrhage protocol (doctor decision above).</p>}
            </fieldset>
            <fieldset><legend>Injury pathways</legend>
              <div className="flag-grid">{INJURY_PATHWAYS.map(p => (
                <label key={p.id} className="check"><input type="checkbox" checked={f.pathways.includes(p.id)} onChange={e => setF({ ...f, pathways: e.target.checked ? [...f.pathways, p.id] : f.pathways.filter(x => x !== p.id) })} /> {p.title}</label>
              ))}</div>
            </fieldset>
            <label className="grow">Notes <textarea value={f.notes} onChange={e => setF({ ...f, notes: e.target.value })} rows={2} /></label>
            <div className="actions"><button className="btn btn-primary" disabled={busy || f.mechanism.trim().length < 3 || !gcsComplete} onClick={submit}>Record trauma assessment</button><Status /></div>
          </> : <p className="muted">Read-only.</p>}
          {b.trauma.length > 0 && <>
            <h4>Previous assessments</h4>
            {b.trauma.map(t => <div key={t.id} className="hist small">{shortTime(t.recordedAt)} · {t.recordedBy} · GCS E{t.gcsE} V{t.gcsV} M{t.gcsM}{t.gcsTotal ? ` = ${t.gcsTotal}` : ''} · shock {t.shockClass ? `class ${t.shockClass}` : '—'}{t.response ? ` · ${t.response}` : ''} · {t.mechanism}</div>)}
          </>}
        </div>
        <div>
          {(f.pathways.length ? INJURY_PATHWAYS.filter(p => f.pathways.includes(p.id)) : INJURY_PATHWAYS.slice(0, 2)).map(p => (
            <div key={p.id} className="card ref-card"><h4>{p.title} <span className="muted small">STG {p.chapter}</span></h4><ul>{p.points.map(x => <li key={x}>{x}</li>)}</ul></div>
          ))}
        </div>
      </div>
      <ChecklistPanel b={b} codes={['checklist.xabcde-trauma', 'checklist.trauma-transfer']} perms={perms} reload={reload} />
    </>
  );
}

// ---------------- Code ----------------
function CodePanel({ b, perms, setRoute, reload }: { b: EpisodeBundle; perms: Set<string>; setRoute: (r: Route) => void; reload: () => Promise<void> }) {
  const [population, setPopulation] = useState<'adult' | 'paediatric'>(b.patient.ageYears != null && b.patient.ageYears < 12 ? 'paediatric' : 'adult');
  const [location, setLocation] = useState('ED resuscitation bay');
  const { run, busy, Status } = useAction();
  const active = b.codes.find(c => c.status === 'active');
  return (
    <div className="card">
      <h3>Resuscitation (code)</h3>
      {active ? (
        <div className="alert alert-error">Code in progress since {shortTime(active.startedAt)} — <button className="btn btn-danger" onClick={() => setRoute({ kind: 'code', id: active.id })}>Open code runner</button></div>
      ) : perms.has('Med1d:code.run') && b.episode.status !== 'departed' ? (
        <div className="inline-form">
          <div className="seg"><button className={population === 'adult' ? 'on' : ''} onClick={() => setPopulation('adult')}>Adult</button><button className={population === 'paediatric' ? 'on' : ''} onClick={() => setPopulation('paediatric')}>Paediatric</button></div>
          <label className="grow">Location <input value={location} onChange={e => setLocation(e.target.value)} /></label>
          <button className="btn btn-danger big" disabled={busy} onClick={async () => {
            const r = await run('codes.start', { body: { episodeId: b.episode.id, population, location } });
            if (r?.ok) { await reload(); setRoute({ kind: 'code', id: r.data.id }); }
          }}>▶ START CODE</button>
          <Status />
        </div>
      ) : <p className="muted">Read-only.</p>}
      {population === 'paediatric' && !active && <p className="alert alert-info">No approved paediatric arrest algorithm is configured — the runner will time cycles and record events but show no paediatric drug/energy prompts.</p>}
      {b.codes.length > 0 && <table className="table"><thead><tr><th>Started</th><th>Status</th><th>Outcome</th><th /></tr></thead><tbody>
        {b.codes.map(c => <tr key={c.id}><td>{fmtTime(c.startedAt)}</td><td>{c.status}</td><td>{c.outcome ?? '—'}</td><td><button className="btn btn-sm" onClick={() => setRoute({ kind: 'code', id: c.id })}>Open</button></td></tr>)}
      </tbody></table>}
    </div>
  );
}

// ---------------- Flow & disposition ----------------
function FlowPanel({ b, perms, reload }: { b: EpisodeBundle; perms: Set<string>; reload: () => Promise<void> }) {
  const e = b.episode;
  const [clin, setClin] = useState<{ id: string; name: string }[]>([]);
  const [area, setArea] = useState(e.area);
  const [doc, setDoc] = useState<string>(e.assignedDoctorId ?? '');
  const [reason, setReason] = useState('');
  const [disp, setDisp] = useState('admit');
  const [note, setNote] = useState('');
  const { run, busy, Status } = useAction();
  useEffect(() => { invoke('ed.clinicians', {}).then(r => r.ok && setClin(r.data.clinicians)); }, []);
  const can = perms.has('Med1a:episode.update') && e.status !== 'departed';
  const move = async (body: Record<string, unknown>, msg: string) => {
    const r = await run('ed.move', { id: e.id, body: { expectedVersion: e.version, ...body, ...(reason ? { reason } : {}) } }, msg);
    if (r?.ok) { setReason(''); await reload(); }
  };
  return (
    <div className="two-col">
      <div className="card">
        <div className="card-head"><h3>Patient flow</h3><Status /></div>
        {can ? <>
          <div className="inline-form">
            <label>Area <select value={area} onChange={x => setArea(x.target.value)}>{['triage', 'red', 'yellow', 'green', 'resus', 'observation'].map(a => <option key={a}>{a}</option>)}</select></label>
            <button className="btn" disabled={busy || area === e.area} onClick={() => move({ area }, `Moved to ${area}`)}>Move</button>
            <label>Doctor <select value={doc} onChange={x => setDoc(x.target.value)}><option value="">unassigned</option>{clin.map(c => <option key={c.id} value={c.id}>{c.name}</option>)}</select></label>
            <button className="btn" disabled={busy || doc === (e.assignedDoctorId ?? '')} onClick={() => move({ assignedDoctorId: doc || null }, 'Doctor assigned')}>Assign</button>
          </div>
          <div className="inline-form">
            <label className="grow">Reason / note (required to treat before triage) <input value={reason} onChange={x => setReason(x.target.value)} /></label>
            {['waiting', 'triaged'].includes(e.status) && <button className="btn btn-primary" disabled={busy} onClick={() => move({ toTreatment: true }, 'Treatment started')}>Start treatment</button>}
            {!e.mlc && <button className="btn" disabled={busy || reason.trim().length < 5} onClick={async () => { const r = await run('ed.mlc', { id: e.id, body: { reason } }, 'Marked MLC — MRD task created'); if (r?.ok) { setReason(''); await reload(); } }}>Mark medico-legal</button>}
          </div>
        </> : <p className="muted">Read-only.</p>}
        <h4>Disposition</h4>
        {e.disposition ? <p><strong>{e.disposition.replace('_', ' ')}</strong> — {e.dispositionNote} <span className="small muted">({fmtTime(e.dispositionAt)})</span></p> :
          perms.has('Med1a:disposition.record') && e.status !== 'departed' ? (
            <div className="inline-form">
              <label>Decision <select value={disp} onChange={x => setDisp(x.target.value)}>{['admit', 'to_ot', 'transfer_out', 'discharge', 'lama', 'absconded', 'death'].map(d => <option key={d} value={d}>{d.replace('_', ' ')}</option>)}</select></label>
              <label className="grow">Clinical note <input value={note} onChange={x => setNote(x.target.value)} /></label>
              <button className="btn btn-primary" disabled={busy || note.trim().length < 3} onClick={async () => { const r = await run('ed.disposition', { id: e.id, body: { expectedVersion: e.version, disposition: disp, note } }, 'Disposition recorded'); if (r?.ok) { setNote(''); await reload(); } }}>Record decision</button>
            </div>
          ) : <p className="muted small">Doctor records the disposition.</p>}
        {e.status === 'disposition_decided' && can && (
          <div className="actions"><button className="btn btn-primary" disabled={busy} onClick={async () => { if (!confirm('Confirm the patient has physically left the ED? This starts bay cleaning.')) return; const r = await run('ed.depart', { id: e.id, body: { expectedVersion: e.version } }, 'Departed'); if (r?.ok) await reload(); }}>Confirm actual departure</button>
            <span className="small muted">Decision and physical departure are separate facts — cleaning starts only after departure.</span></div>
        )}
      </div>
      <div className="card">
        <h3>Cross-ring tasks for this patient</h3>
        {b.tasks.length === 0 ? <p className="muted">None.</p> : <table className="table dense"><tbody>{b.tasks.map(t => (
          <tr key={t.id}><td className="code">{t.originCode}→{t.targetCode}</td><td>{t.title}</td><td><span className={`badge prio-${t.priority}`}>{t.priority}</span></td><td><span className={`badge st-${t.status}`}>{t.status.replace('_', ' ')}</span></td></tr>
        ))}</tbody></table>}
        <h3>Movement history</h3>
        <table className="table dense"><tbody>{b.movements.map((m, i) => (
          <tr key={i}><td className="small">{shortTime(m.at)}</td><td>{m.field}</td><td>{m.from ?? '—'} → <strong>{m.to ?? '—'}</strong></td><td className="small">{m.actor}{m.reason ? ` · ${m.reason}` : ''}</td></tr>
        ))}</tbody></table>
      </div>
    </div>
  );
}
