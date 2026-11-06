import {
  BURN_FLAGS, BURN_SEPSIS_CRITERIA, DEPTH_LABEL, FLUID_PROTOCOLS, LB_AGE_BANDS, RULE_OF_NINES, burnCareLevel, computeTbsa, lbAgeBand,
  lundBrowderRegions, type BurnDepth, type LbAgeBand, type RegionEntry, type TbsaMethod,
} from '@mohan/shared';
import { useMemo, useState } from 'react';
import { ChecklistPanel } from './Episode';
import { ContentBadge, NumField, fmtTime, fromLocalInput, shortTime, statusOf, toLocalInput, useAction, type EpisodeBundle } from './common';

const CARE_TEXT: Record<string, string> = {
  tertiary_immediate: 'IMMEDIATE tertiary burn care', tertiary: 'Tertiary burn care (after stabilisation)', secondary: 'Secondary-level care',
  primary: 'Primary-level care', clinical_judgement: 'Complete assessment',
};
const DEPTHS: BurnDepth[] = ['superficial_partial', 'deep_partial', 'full_thickness', 'superficial'];
const SHORT_DEPTH: Record<BurnDepth, string> = { superficial: 'Erythema', superficial_partial: 'Sup. partial', deep_partial: 'Deep partial', full_thickness: 'Full' };

export function BurnsPanel({ b, perms, reload }: { b: EpisodeBundle; perms: Set<string>; reload: () => Promise<void> }) {
  const last = b.burns[0];
  const age = last?.ageYears ?? b.patient.ageYears ?? null;
  const [injuryAt, setInjuryAt] = useState(toLocalInput(last?.injuryAt));
  const [mechanism, setMechanism] = useState<string>(last?.mechanism ?? 'flame');
  const [ageYears, setAgeYears] = useState<number | null>(age);
  const [weightKg, setWeightKg] = useState<number | null>(last?.weightKg ?? null);
  const [method, setMethod] = useState<TbsaMethod>(last?.method ?? (age != null && age < 16 ? 'lund_browder' : 'rule_of_nines'));
  const [band, setBand] = useState<LbAgeBand>(last?.ageBand ?? (age != null ? lbAgeBand(age) : 'adult'));
  const [entries, setEntries] = useState<Record<string, RegionEntry>>(() => Object.fromEntries((last?.regions ?? []).map((r: RegionEntry) => [r.regionId, r])));
  const [palms, setPalms] = useState<{ count: number; depth: BurnDepth }>(last?.palms ?? { count: 0, depth: 'superficial_partial' });
  const [flags, setFlags] = useState<string[]>((last?.flags ?? []).filter((f: string) => BURN_FLAGS.some(x => x.id === f)));
  const [dressing, setDressing] = useState<boolean>(last?.regularDressing ?? true);
  const [depthBrush, setDepthBrush] = useState<BurnDepth>('superficial_partial');
  const assess = useAction();
  const can = perms.has('Med1c:burn.assess') && b.episode.status !== 'departed';

  const regions = method === 'rule_of_nines' ? RULE_OF_NINES : lundBrowderRegions(band);
  const regionEntries = Object.values(entries).filter(e => regions.some(r => r.id === e.regionId));
  const tbsa = useMemo(() => computeTbsa({ method, ageBand: band, regions: regionEntries, palms: palms.count > 0 ? palms : null }), [method, band, JSON.stringify(regionEntries), JSON.stringify(palms)]); // eslint-disable-line
  const care = burnCareLevel({ ageYears, tbsa, flags: [...flags, ...(mechanism === 'chemical' ? ['chemical'] : []), ...(['electrical', 'lightning'].includes(mechanism) ? ['electrical'] : [])], regularDressingAvailable: dressing });

  const toggle = (id: string) => setEntries(cur => {
    const n = { ...cur };
    if (n[id]) delete n[id]; else n[id] = { regionId: id, fraction: 1, depth: depthBrush };
    return n;
  });

  const record = async () => {
    const body: Record<string, unknown> = { mechanism, method, regions: regionEntries, flags, regularDressing: dressing };
    if (injuryAt) body.injuryAt = fromLocalInput(injuryAt);
    if (ageYears != null) body.ageYears = ageYears;
    if (weightKg != null) body.weightKg = weightKg;
    if (method === 'lund_browder') body.ageBand = band;
    if (palms.count > 0) body.palms = palms;
    const r = await assess.run('burns.assess', { id: b.episode.id, body }, 'Burn assessment recorded');
    if (r?.ok) await reload();
  };

  return (
    <>
      <div className="two-col wide-left">
        <div className="card">
          <h3>Burn assessment</h3>
          <ContentBadge status={statusOf(b, 'calc.burn-tbsa')} label="TBSA (Burns STG pp. 23–24)" />
          <div className="inline-form">
            <label>Time of burn <input type="datetime-local" value={injuryAt} onChange={e => setInjuryAt(e.target.value)} /></label>
            <label>Mechanism <select value={mechanism} onChange={e => setMechanism(e.target.value)}>{['flame', 'scald', 'contact', 'chemical', 'electrical', 'lightning', 'radiation', 'other'].map(m => <option key={m}>{m}</option>)}</select></label>
            <NumField label="Age" unit="y" value={ageYears} onChange={x => { setAgeYears(x); if (x != null) setBand(lbAgeBand(x)); }} />
            <NumField label="Weight (pre-dressing)" unit="kg" value={weightKg} onChange={setWeightKg} />
          </div>
          <div className="inline-form">
            <div className="seg"><button className={method === 'rule_of_nines' ? 'on' : ''} onClick={() => setMethod('rule_of_nines')}>Rule of Nines (adult)</button><button className={method === 'lund_browder' ? 'on' : ''} onClick={() => setMethod('lund_browder')}>Lund–Browder</button></div>
            {method === 'lund_browder' && <label>Age band <select value={band} onChange={e => setBand(e.target.value as LbAgeBand)}>{LB_AGE_BANDS.map(x => <option key={x}>{x}</option>)}</select></label>}
            {method === 'rule_of_nines' && ageYears != null && ageYears < 16 && <span className="badge badge-warn">Child — Lund–Browder recommended (STG)</span>}
          </div>
          <div className="seg" aria-label="Depth to apply when selecting regions">
            <span className="small strong">Paint depth:</span>
            {DEPTHS.map(d => <button key={d} type="button" className={`depth-${d} ${depthBrush === d ? 'on' : ''}`} onClick={() => setDepthBrush(d)}>{SHORT_DEPTH[d]}</button>)}
          </div>
          <div className="region-grid">
            {regions.map(r => {
              const e = entries[r.id];
              return (
                <div key={r.id} className={`region ${e ? `sel depth-${e.depth}` : ''}`}>
                  <button type="button" className="region-btn" aria-pressed={!!e} onClick={() => toggle(r.id)}>{r.label}<span className="small"> {r.pct}%</span></button>
                  {e && <div className="region-ctl">
                    <select aria-label={`${r.label} portion`} value={e.fraction} onChange={x => setEntries({ ...entries, [r.id]: { ...e, fraction: Number(x.target.value) } })}>
                      {[1, 0.75, 0.5, 0.25].map(f => <option key={f} value={f}>{f === 1 ? 'all' : `${f * 100}%`}</option>)}</select>
                    <select aria-label={`${r.label} depth`} value={e.depth} onChange={x => setEntries({ ...entries, [r.id]: { ...e, depth: x.target.value as BurnDepth } })}>
                      {DEPTHS.map(d => <option key={d} value={d}>{SHORT_DEPTH[d]}</option>)}</select>
                  </div>}
                </div>
              );
            })}
          </div>
          <div className="inline-form">
            <NumField label="Patchy areas — patient palms (1% each)" value={palms.count} onChange={x => setPalms({ ...palms, count: x ?? 0 })} min={0} max={100} />
            <label>Palm depth <select value={palms.depth} onChange={x => setPalms({ ...palms, depth: x.target.value as BurnDepth })}>{DEPTHS.map(d => <option key={d} value={d}>{SHORT_DEPTH[d]}</option>)}</select></label>
            <span className="small muted">Use palms only for areas outside the regions ticked above (each area counted once).</span>
          </div>
          <fieldset><legend>Red flags</legend>
            <div className="flag-grid">{BURN_FLAGS.map(f => <label key={f.id} className="check"><input type="checkbox" checked={flags.includes(f.id)} onChange={e => setFlags(e.target.checked ? [...flags, f.id] : flags.filter(x => x !== f.id))} /> {f.label}</label>)}</div>
            <label className="check"><input type="checkbox" checked={dressing} onChange={e => setDressing(e.target.checked)} /> Regular dressing facility available</label>
          </fieldset>
          {can && <div className="actions"><button className="btn btn-primary" disabled={assess.busy || tbsa.errors.length > 0} onClick={record}>Record assessment</button><assess.Status /></div>}
        </div>
        <div>
          <div className={`card tbsa-card care-${care.level}`}>
            <div className="tbsa-big">{tbsa.tbsa}<span>% TBSA</span></div>
            <div className="small">Superficial partial {tbsa.byDepth.superficial_partial}% · Deep partial {tbsa.byDepth.deep_partial}% · Full {tbsa.byDepth.full_thickness}%{tbsa.byDepth.superficial ? ` · erythema ${tbsa.byDepth.superficial}% (not counted)` : ''}</div>
            {tbsa.errors.map(e => <p key={e} className="alert alert-error">{e}</p>)}
            <h4>{CARE_TEXT[care.level]}</h4>
            <p className="small">{care.headline}</p>
            <ul className="small">{care.reasons.map(r => <li key={r}>{r}</li>)}</ul>
            <ContentBadge status={statusOf(b, 'rule.burn-care-level')} label="Care level (STG pp. 19–21, 36)" />
            <p className="small muted">Live preview — record the assessment to use it for fluid calculation.</p>
          </div>
          {b.burns.length > 0 && <div className="card"><h4>Recorded assessments</h4>{b.burns.map(x => (
            <div key={x.id} className="hist small">{shortTime(x.recordedAt)} · {x.recordedBy} · <strong>{x.tbsa}%</strong> ({x.method.replace(/_/g, ' ')}) · {CARE_TEXT[x.careLevel]}</div>
          ))}</div>}
        </div>
      </div>
      {last && <FluidPanel b={b} perms={perms} reload={reload} />}
      <DepthReference />
      <ChecklistPanel b={b} codes={['checklist.burn-primary']} perms={perms} reload={reload} />
      {last && <SepsisPanel b={b} perms={perms} reload={reload} />}
    </>
  );
}

function FluidPanel({ b, perms, reload }: { b: EpisodeBundle; perms: Set<string>; reload: () => Promise<void> }) {
  const last = b.burns[0];
  const [population, setPopulation] = useState<'adult' | 'paediatric' | ''>('');
  const [protocol, setProtocol] = useState('');
  const [maint, setMaint] = useState<'' | 'dns_2500_per_day' | 'dns_50_per_kg_day'>('');
  const [weight, setWeight] = useState<number | null>(last.weightKg ?? null);
  const [authNote, setAuthNote] = useState('');
  const [fl, setFl] = useState({ kind: 'resuscitation', fluid: 'Ringer lactate', volumeMl: null as number | null, startedAt: toLocalInput(new Date().toISOString()) });
  const calc = useAction(); const auth = useAction(); const give = useAction();
  const current = b.fluidPlans.find(p => p.status === 'estimate' && p.assessmentId === last.id);
  const order = b.fluidPlans.find(p => p.status === 'authorized');
  const protos = FLUID_PROTOCOLS.filter(p => population && (p.population === population || p.population === 'both'));
  const givenTotal = b.fluids.filter(f => !f.voidedAt).reduce((s, f) => s + f.volumeMl, 0);
  const open = b.episode.status !== 'departed';

  const R = ({ plan }: { plan: any }) => {
    const r = plan.result;
    return (
      <div className="fluid-result">
        <div className="fr-grid">
          <div><span>RL first 24 h</span><strong>{r.rl24} mL</strong><small>{r.mlPerKgPerPct} mL × {plan.inputs.weightKg} kg × {r.tbsaUsed}%</small></div>
          <div><span>First 8 h (from burn)</span><strong>{r.firstHalf} mL</strong><small>{r.remainingFirstHalf != null ? `${r.remainingFirstHalf} mL still due (${plan.inputs.priorResuscitationMl} mL given)` : '—'}</small></div>
          <div><span>Rate now → hour 8</span><strong>{r.rateFirstWindow != null ? `${r.rateFirstWindow} mL/h` : '—'}</strong><small>{r.hoursSinceBurn != null ? `${r.hoursSinceBurn} h since burn` : 'time of burn unknown'}</small></div>
          <div><span>Hours 8–24</span><strong>{r.rateSecondWindow != null ? `${r.rateSecondWindow} mL/h` : '—'}</strong><small>{r.secondHalf} mL</small></div>
          <div><span>Maintenance</span><strong>{r.maintenance24 != null ? `${r.maintenance24} mL/day` : '—'}</strong><small>{r.maintenanceLabel ?? 'not part of this formula'}</small></div>
          <div><span>Urine target</span><strong>{r.urineTargetMlPerHour[0] === r.urineTargetMlPerHour[1] ? r.urineTargetMlPerHour[0] : r.urineTargetMlPerHour.join('–')} mL/h</strong><small>titrate hourly</small></div>
        </div>
        <p className="small"><strong>{r.indicated ? 'IV resuscitation indicated.' : 'Formula threshold not met.'}</strong> {r.indicationText}. Second 24 h: {r.second24.rl != null ? `RL ${r.second24.rl} mL` : ''} {r.second24.maintenance ?? ''}</p>
        <ul className="warn-list">{r.warnings.map((w: string) => <li key={w}>{w}</li>)}</ul>
        <p className="small muted">{plan.protocolCode}@{plan.protocolVersion} · calculated {fmtTime(plan.inputs.calculatedAt)} by {plan.createdBy}</p>
      </div>
    );
  };

  return (
    <div className="card">
      <h3>Fluid resuscitation</h3>
      <p className="small muted">Three separate records: <strong>estimate</strong> (calculation) → <strong>order</strong> (doctor authorizes an approved protocol) → <strong>administration</strong> (what was actually given). Response is judged on hourly urine output.</p>
      {order && <div className="order-box"><h4>✔ Authorized order — {order.authorizedBy}, {fmtTime(order.authorizedAt)}{order.authorizationNote ? ` · “${order.authorizationNote}”` : ''}</h4><R plan={order} /></div>}
      {open && perms.has('Med1c:burn.assess') && (
        <div className="inline-form">
          <div className="seg" aria-label="Population"><span className="small strong">Population (explicit):</span>
            <button className={population === 'adult' ? 'on' : ''} onClick={() => { setPopulation('adult'); setProtocol(''); }}>Adult</button>
            <button className={population === 'paediatric' ? 'on' : ''} onClick={() => { setPopulation('paediatric'); setProtocol(''); }}>Paediatric</button></div>
          <label>Protocol <select value={protocol} onChange={e => setProtocol(e.target.value)} disabled={!population}><option value="">choose…</option>
            {protos.map(p => <option key={p.code} value={p.code}>{p.label} — {statusOf(b, p.code) === 'approved' ? 'approved' : 'pending approval'}</option>)}</select></label>
          {protocol === 'calc.burn-fluid.stg-in.modified-brooke' && <label>DNS maintenance <select value={maint} onChange={e => setMaint(e.target.value as typeof maint)}><option value="">choose…</option><option value="dns_2500_per_day">2500 mL/day (STG text)</option><option value="dns_50_per_kg_day">50 mL/kg/day (STG table)</option></select></label>}
          <NumField label="Weight" unit="kg" value={weight} onChange={setWeight} />
          <button className="btn btn-primary" disabled={calc.busy || !protocol || !population} onClick={async () => {
            const body: Record<string, unknown> = { assessmentId: last.id, protocol, population };
            if (weight != null) body.weightKg = weight;
            if (maint) body.adultMaintenance = maint;
            const r = await calc.run('burns.estimate', { id: b.episode.id, body }, 'Estimate calculated');
            if (r?.ok) await reload();
          }}>Calculate estimate</button>
          <calc.Status />
        </div>
      )}
      {current && <div className="estimate-box">
        <h4>Current estimate (not an order)</h4>
        <ContentBadge status={statusOf(b, current.protocolCode, current.protocolVersion)} label={current.protocolCode} />
        <R plan={current} />
        {perms.has('Med1c:fluid.authorize') && open && <div className="inline-form">
          <label className="grow">Authorization note {current.result.indicated ? '(optional)' : '(required — threshold not met)'} <input value={authNote} onChange={e => setAuthNote(e.target.value)} /></label>
          <button className="btn btn-primary" disabled={auth.busy || statusOf(b, current.protocolCode, current.protocolVersion) !== 'approved'} onClick={async () => {
            const r = await auth.run('burns.authorize', { planId: current.id, body: authNote ? { note: authNote } : {} }, 'Fluid order authorized');
            if (r?.ok) { setAuthNote(''); await reload(); }
          }}>Authorize as order</button>
          <auth.Status />
          {statusOf(b, current.protocolCode, current.protocolVersion) !== 'approved' && <span className="small text-danger">Blocked: protocol not yet approved by clinical governance (Edu3d).</span>}
        </div>}
      </div>}
      <h4>Fluid administration (total recorded {givenTotal} mL)</h4>
      {open && perms.has('Med1c:fluid.record') && <div className="inline-form">
        <label>Type <select value={fl.kind} onChange={e => setFl({ ...fl, kind: e.target.value })}>{['resuscitation', 'maintenance', 'bolus', 'other'].map(k => <option key={k}>{k}</option>)}</select></label>
        <label>Fluid <input value={fl.fluid} onChange={e => setFl({ ...fl, fluid: e.target.value })} /></label>
        <NumField label="Volume" unit="mL" value={fl.volumeMl} onChange={x => setFl({ ...fl, volumeMl: x })} />
        <label>Started <input type="datetime-local" value={fl.startedAt} onChange={e => setFl({ ...fl, startedAt: e.target.value })} /></label>
        <button className="btn" disabled={give.busy || !fl.volumeMl} onClick={async () => {
          const r = await give.run('burns.fluid', { id: b.episode.id, body: { kind: fl.kind, fluid: fl.fluid, volumeMl: Math.round(fl.volumeMl!), startedAt: fromLocalInput(fl.startedAt) } }, 'Recorded');
          if (r?.ok) { setFl({ ...fl, volumeMl: null }); await reload(); }
        }}>Record given</button>
        <give.Status />
      </div>}
      <table className="table dense"><tbody>{b.fluids.map(f => (
        <tr key={f.id} className={f.voidedAt ? 'row-dim' : ''}><td>{shortTime(f.startedAt)}</td><td>{f.kind}</td><td>{f.fluid}</td><td>{f.volumeMl} mL</td><td className="small">{f.recordedBy}</td>
          <td>{f.voidedAt ? <span className="small">voided: {f.voidReason}</span> : open && perms.has('Med1c:fluid.record') && <button className="btn btn-sm" onClick={async () => {
            const reason = prompt('Reason for voiding this entry (min 5 characters)'); if (!reason) return;
            const r = await give.run('burns.fluidVoid', { fluidId: f.id, body: { reason } }, 'Voided'); if (r?.ok) await reload();
          }}>Void</button>}</td></tr>
      ))}</tbody></table>
    </div>
  );
}

function SepsisPanel({ b, perms, reload }: { b: EpisodeBundle; perms: Set<string>; reload: () => Promise<void> }) {
  const [sel, setSel] = useState<string[]>([]);
  const { run, busy, Status } = useAction();
  const last = b.sepsis[0];
  return (
    <div className="card">
      <h3>Burn sepsis screen {last && <span className={`badge ${last.suspected ? 'badge-bad' : ''}`}>{last.suspected ? 'SEPSIS SUSPECTED' : `${last.counted}/6`} · {shortTime(last.recordedAt)}</span>}</h3>
      <ContentBadge status={statusOf(b, 'screen.burn-sepsis')} label="Burns STG pp. 45–46 (≥3 criteria)" />
      <div className="flag-grid">{BURN_SEPSIS_CRITERIA.map(c => <label key={c.id} className="check"><input type="checkbox" checked={sel.includes(c.id)} onChange={e => setSel(e.target.checked ? [...sel, c.id] : sel.filter(x => x !== c.id))} /> {c.label}</label>)}</div>
      {perms.has('Med1c:burn.assess') && b.episode.status !== 'departed' && <div className="actions"><button className="btn" disabled={busy} onClick={async () => { const r = await run('burns.sepsis', { id: b.episode.id, body: { criteria: sel } }, 'Screen recorded'); if (r?.ok) await reload(); }}>Record screen</button><Status /></div>}
      {last?.notes?.length > 0 && <p className="small muted">{last.notes.join('; ')}</p>}
      <p className="small muted">If suspected: cultures, source identification, empirical broad-spectrum antibiotics per local antibiogram, review at 48–72 h. No routine systemic prophylaxis for uninfected acute burns.</p>
    </div>
  );
}

function DepthReference() {
  return (
    <details className="card">
      <summary><strong>Depth reference (Burns STG Table 1)</strong></summary>
      <table className="table dense"><thead><tr><th>Depth</th><th>Appearance</th><th>Sensation</th><th>Healing</th></tr></thead><tbody>
        <tr><td>{DEPTH_LABEL.superficial}</td><td>Red, blanching, dry, no blisters</td><td>Very tender</td><td>3–5 days, no scar</td></tr>
        <tr><td>{DEPTH_LABEL.superficial_partial}</td><td>Pink/red, moist, blisters, blanching</td><td>Tender</td><td>2–3 weeks, minimal scar</td></tr>
        <tr><td>{DEPTH_LABEL.deep_partial}</td><td>Waxy, mottled white–pink, sluggish blanching</td><td>Reduced</td><td>4–8 weeks, scarring; often grafting</td></tr>
        <tr><td>{DEPTH_LABEL.full_thickness}</td><td>Dry, leathery, white/brown/charred, thrombosed veins</td><td>Painless</td><td>Excision &amp; grafting</td></tr>
      </tbody></table>
    </details>
  );
}
