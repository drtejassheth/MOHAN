import { ITEM_TYPES, TASK_REASON_REQUIRED, TASK_TRANSITIONS, type TaskState } from '@mohan/shared';
import { useCallback, useEffect, useMemo, useState } from 'react';
import { errorText, fmtTime, invoke } from './api';
import type { Me, Ring, Route, Sub } from './App';
import { EdBoard } from './med1/EdBoard';
import { CodesHome, ContentRegistry, TraumaReference } from './med1/Reference';
import { ChevronIcon, RingIcon } from './ui/Icons';

/** Subdivisions with working screens (some delivered ahead of their catalogue phase). */
const IMPLEMENTED = new Set(['Adm3a', 'Adm3c', 'Adm3d', 'Adm4a', 'Med1a', 'Med1b', 'Med1c', 'Med1d', 'Edu3d']);

const allSubs = (rings: Ring[]) => rings.flatMap(r => r.divisions.flatMap(d => d.subdivisions));
const newKey = () => crypto.randomUUID();
type SaveState = { kind: 'idle' } | { kind: 'saving' } | { kind: 'saved'; msg: string } | { kind: 'failed'; msg: string };

function SaveStatus({ s }: { s: SaveState }) {
  if (s.kind === 'idle') return null;
  if (s.kind === 'saving') return <span className="save save-pending" role="status">Saving… (not yet confirmed)</span>;
  if (s.kind === 'saved') return <span className="save save-ok" role="status">✓ {s.msg}</span>;
  return <span className="save save-fail" role="alert">✕ Not saved: {s.msg}</span>;
}

function phaseLabel(phase: number, code?: string) {
  if (phase <= 1) return 'Phase 1 · foundation available';
  return code && IMPLEMENTED.has(code) ? `Working (partial) · catalogue Phase ${phase}, delivered early` : `Planned · Phase ${phase}`;
}

// ---------------- Home / ring ----------------
const greeting = () => { const h = Number(new Date().toLocaleString('en-IN', { timeZone: 'Asia/Kolkata', hour: 'numeric', hour12: false })); return h < 12 ? 'Good morning' : h < 17 ? 'Good afternoon' : 'Good evening'; };

function EdSnapshot({ setRoute }: { setRoute: (r: Route) => void }) {
  const [rows, setRows] = useState<any[] | null>(null);
  useEffect(() => {
    const load = () => invoke('ed.board', {}).then(r => r.ok && setRows(r.data.episodes));
    void load(); const t = setInterval(load, 20_000); return () => clearInterval(t);
  }, []);
  if (!rows) return null;
  const count = (f: (r: any) => boolean) => rows.filter(f).length;
  const tiles: [string, number, string, string][] = [
    ['RED', count(r => r.triageCategory === 'RED'), 'Immediate', 'stat-red'],
    ['YELLOW', count(r => r.triageCategory === 'YELLOW'), 'Within 30 min', 'stat-yellow'],
    ['GREEN', count(r => r.triageCategory === 'GREEN'), 'Within 60 min', 'stat-green'],
    ['Untriaged', count(r => !r.triageCategory), 'Awaiting triage', 'stat-none'],
    ['Active codes', count(r => !!r.activeCodeId), 'Resuscitation', 'stat-alert'],
    ['MTP active', count(r => r.mtpActive), 'Blood bank alerted', 'stat-alert'],
  ];
  return (
    <button className="card ed-snapshot" onClick={() => setRoute({ kind: 'sub', code: 'Med1a' })} aria-label="Open the emergency board">
      <div className="card-head"><h3><span className="live-dot" aria-hidden="true" />Emergency department · live</h3><span className="small muted">{rows.length} in department · open board <ChevronIcon /></span></div>
      <div className="stat-row">{tiles.map(([label, n, sub, cls]) => (
        <div key={label} className={`stat ${cls} ${n > 0 ? 'has' : ''}`}><strong>{n}</strong><span>{label}</span><small>{sub}</small></div>
      ))}</div>
    </button>
  );
}

export function Home({ me, rings, setRoute }: { me: Me; rings: Ring[]; setRoute: (r: Route) => void }) {
  const [notes, setNotes] = useState<any[]>([]);
  useEffect(() => { invoke('notifications.list', {}).then(r => r.ok && setNotes(r.data.notifications)); }, []);
  const mine = allSubs(rings).filter(s => s.canView);
  const perms = new Set(me.permissions);
  return (
    <section>
      <div className="hero">
        <div>
          <p className="eyebrow">Command centre · {me.facility.code}</p>
          <h1>{greeting()}, {me.user.displayName.split(' ').slice(0, 2).join(' ')}</h1>
          <p className="muted">Four process rings · sixteen divisions · one connected hospital network.</p>
        </div>
        <div className="hero-stats">
          <div><strong>{mine.length}</strong><span>queues you can open</span></div>
          <div><strong>{IMPLEMENTED.size}</strong><span>modules live</span></div>
          <div><strong>{notes.length}</strong><span>notifications</span></div>
        </div>
      </div>
      {perms.has('Med1a:board.view') && <EdSnapshot setRoute={setRoute} />}
      <div className="ring-grid">
        {rings.map(r => {
          const subs = r.divisions.flatMap(d => d.subdivisions);
          const avail = subs.filter(s => s.canView).length;
          return (
            <button key={r.code} className={`card ring-card ring-${r.code}`} onClick={() => setRoute({ kind: 'ring', code: r.code })}>
              <div className="ring-card-head"><span className="ring-chip"><RingIcon code={r.code} /></span><div><h2>{r.name}</h2><span className="nav-code">{r.code} ring</span></div></div>
              <ol>{r.divisions.map(d => <li key={d.code}><span className="nav-code">{d.code}</span>{d.name}</li>)}</ol>
              <div className="meter" aria-label={`${avail} of 16 queues available`}><span style={{ width: `${(avail / 16) * 100}%` }} /></div>
              <p className="muted small">{avail} of 16 queues available to you</p>
            </button>
          );
        })}
      </div>
      <div className="two-col">
        <div className="card">
          <h3>Your work queues</h3>
          {mine.length === 0 ? <p className="muted">No queues assigned to your role.</p> : (
            <ul className="link-list queue-list">{mine.map(s => <li key={s.code}><button className="link" onClick={() => setRoute({ kind: 'sub', code: s.code })}><span className="nav-code">{s.code}</span>{s.name}</button></li>)}</ul>
          )}
        </div>
        <div className="card">
          <h3>Recent notifications</h3>
          {notes.length === 0 ? <p className="muted">Nothing outstanding.</p> : (
            <ul className="link-list">{notes.slice(0, 8).map(n => <li key={n.id}><span className="nav-code">{n.targetCode}</span>{n.title} <span className="muted small">{fmtTime(n.createdAt)}</span></li>)}</ul>
          )}
        </div>
      </div>
    </section>
  );
}

export function RingView({ ring, setRoute }: { ring: Ring; setRoute: (r: Route) => void }) {
  return (
    <section className={`ring-${ring.code}`}>
      <div className="page-head">
        <span className="ring-chip big-chip"><RingIcon code={ring.code} /></span>
        <div><p className="eyebrow">{ring.code} ring</p><h1>{ring.name}</h1></div>
      </div>
      <div className="div-grid">
        {ring.divisions.map(d => (
          <div key={d.code} className="card div-card">
            <div className="div-card-head"><span className="nav-code">{d.code}</span><div><h2>{d.name}</h2><p className="formal">{d.formalName}</p></div></div>
            <div className="sub-list">
              {d.subdivisions.map(s => (
                <button key={s.code} className="sub-row" onClick={() => setRoute({ kind: 'sub', code: s.code })} title={s.formalName}>
                  <span className="nav-code">{s.code}</span>
                  <span className="sub-name">{s.name}</span>
                  <span className={`badge ${s.phase <= 1 || IMPLEMENTED.has(s.code) ? 'badge-ok' : 'badge-muted'}`}>{s.phase <= 1 || IMPLEMENTED.has(s.code) ? 'Live' : `Phase ${s.phase}`}</span>
                  <span className={`badge ${s.canWork ? 'badge-ok' : s.canView ? '' : 'badge-muted'}`}>{s.canWork ? 'work' : s.canView ? 'view' : 'no access'}</span>
                  <ChevronIcon />
                </button>
              ))}
            </div>
          </div>
        ))}
      </div>
    </section>
  );
}

// ---------------- Subdivision ----------------
export function SubdivisionView({ me, rings, code, refreshMe, setRoute }: { me: Me; rings: Ring[]; code: string; refreshMe: () => Promise<void>; setRoute: (r: Route) => void }) {
  const sub = allSubs(rings).find(s => s.code === code)!;
  const ring = rings.find(r => r.code === code.slice(0, 3))!;
  const div = ring.divisions.find(d => d.code === code.slice(0, 4))!;
  const perms = new Set(me.permissions);
  return (
    <section className={`ring-${ring.code}`}>
      <nav className="crumbs" aria-label="Breadcrumb">
        <button className="link" onClick={() => setRoute({ kind: 'ring', code: ring.code })}>{ring.name}</button><ChevronIcon />
        <span>{div.name}</span>
      </nav>
      <div className="page-head">
        <span className="ring-chip big-chip"><RingIcon code={ring.code} /></span>
        <div>
          <p className="eyebrow">{sub.code}</p>
          <h1>{sub.name}</h1>
          <p className="formal">{sub.formalName}</p>
        </div>
        <span className={`badge status-badge ${sub.phase <= 1 || IMPLEMENTED.has(sub.code) ? 'badge-ok' : 'badge-muted'}`}>{phaseLabel(sub.phase, sub.code)}</span>
      </div>
      {code === 'Adm4a' && perms.has('Adm4a:item.read') && <ItemsScreen canCreate={perms.has('Adm4a:item.create')} />}
      {code === 'Adm3d' && perms.has('Adm3d:audit.read') && <AuditScreen />}
      {code === 'Adm3a' && <BreakGlassScreen perms={perms} refreshMe={refreshMe} />}
      {code === 'Med2a' && <ChartLookup refreshMe={refreshMe} />}
      {code === 'Adm3c' && perms.has('Adm3c:outbox.read') && <OutboxScreen />}
      {code === 'Med1a' && perms.has('Med1a:board.view') && <EdBoard setRoute={setRoute} canRegister={perms.has('Med1a:episode.register')} />}
      {code === 'Med1b' && perms.has('Med1a:board.view') && <><EdBoard setRoute={setRoute} canRegister={false} filter="trauma" /><TraumaReference /></>}
      {code === 'Med1c' && perms.has('Med1a:board.view') && <EdBoard setRoute={setRoute} canRegister={false} filter="burn" />}
      {code === 'Med1d' && <CodesHome setRoute={setRoute} canRun={perms.has('Med1d:code.run')} />}
      {code === 'Edu3d' && perms.has('Edu3d:content.read') && <ContentRegistry canApprove={perms.has('Edu3d:content.approve')} />}
      {!IMPLEMENTED.has(sub.code) && sub.phase > 1 && (
        <div className="card notice">
          <strong>Module not yet built.</strong> {sub.code} is scheduled for Phase {sub.phase}. Until then this screen only shows the
          cross-ring task queue routed to {sub.code}, so work requested of this subdivision is still visible and accountable.
        </div>
      )}
      {sub.canView || perms.has('Adm3c:task.read_all') ? <TaskQueue sub={sub} rings={rings} /> : (
        <div className="card notice">Your role has no access to the {sub.code} queue.</div>
      )}
    </section>
  );
}

// ---------------- Cross-ring tasks ----------------
function TaskQueue({ sub, rings }: { sub: Sub; rings: Ring[] }) {
  const [tasks, setTasks] = useState<any[]>([]);
  const [err, setErr] = useState<string | null>(null);
  const [reasons, setReasons] = useState<Record<string, string>>({});
  const workable = useMemo(() => allSubs(rings).filter(s => s.canWork), [rings]);
  const load = useCallback(async () => {
    const r = await invoke('tasks.list', { targetCode: sub.code });
    if (r.ok) { setTasks(r.data.tasks); setErr(null); } else setErr(errorText(r));
  }, [sub.code]);
  useEffect(() => { void load(); }, [load]);

  const move = async (t: any, to: TaskState) => {
    const reason = reasons[t.id]?.trim();
    if (TASK_REASON_REQUIRED.includes(to) && !reason) return setErr(`Enter a reason before marking the task ${to}.`);
    const r = await invoke('tasks.transition', { id: t.id, to, expectedVersion: t.version, reason: reason || undefined });
    if (!r.ok) setErr(errorText(r)); else setErr(null);
    await load();
  };

  return (
    <div className="card">
      <div className="card-head"><h3>Task queue routed to {sub.code}</h3><button className="btn" onClick={load}>Refresh</button></div>
      {err && <p className="alert alert-error" role="alert">{err}</p>}
      {workable.length > 0 && <NewTaskForm target={sub.code} origins={workable} onCreated={load} />}
      <table className="table">
        <thead><tr><th>Title</th><th>From</th><th>Priority</th><th>Status</th><th>Updated</th><th>Action</th></tr></thead>
        <tbody>
          {tasks.length === 0 && <tr><td colSpan={6} className="muted">No tasks.</td></tr>}
          {tasks.map(t => (
            <tr key={t.id}>
              <td>{t.title}</td>
              <td className="code">{t.originCode}</td>
              <td><span className={`badge prio-${t.priority}`}>{t.priority}</span></td>
              <td><span className={`badge st-${t.status}`}>{t.status.replace('_', ' ')}</span> <span className="muted small">v{t.version}</span></td>
              <td className="small">{fmtTime(t.updatedAt)}</td>
              <td>
                {sub.canWork && TASK_TRANSITIONS[t.status as TaskState].length > 0 && (
                  <div className="actions">
                    {TASK_TRANSITIONS[t.status as TaskState].map(to => (
                      <button key={to} className={`btn btn-sm ${['failed', 'cancelled'].includes(to) ? 'btn-danger' : ''}`} onClick={() => move(t, to)}>{to.replace('_', ' ')}</button>
                    ))}
                    <input className="reason" placeholder="reason (for fail/cancel)" aria-label="Reason" value={reasons[t.id] ?? ''}
                      onChange={e => setReasons({ ...reasons, [t.id]: e.target.value })} />
                  </div>
                )}
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

function NewTaskForm({ target, origins, onCreated }: { target: string; origins: Sub[]; onCreated: () => void }) {
  const [f, setF] = useState({ originCode: origins[0]!.code, title: '', priority: 'routine' });
  const [key, setKey] = useState(newKey);
  const [save, setSave] = useState<SaveState>({ kind: 'idle' });
  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    setSave({ kind: 'saving' });
    // The same key is reused if the user retries after a failure, so a lost response cannot create a duplicate.
    const r = await invoke('tasks.create', { idempotencyKey: key, task: { ...f, targetCode: target } });
    if (!r.ok) return setSave({ kind: 'failed', msg: errorText(r) });
    setSave({ kind: 'saved', msg: 'Task created' });
    setKey(newKey()); setF({ ...f, title: '' }); onCreated();
  };
  return (
    <form className="inline-form" onSubmit={submit}>
      <label>From <select value={f.originCode} onChange={e => setF({ ...f, originCode: e.target.value })}>{origins.map(o => <option key={o.code} value={o.code}>{o.code}</option>)}</select></label>
      <label className="grow">New task <input value={f.title} onChange={e => setF({ ...f, title: e.target.value })} placeholder={`Request work from ${target}`} minLength={3} required /></label>
      <label>Priority <select value={f.priority} onChange={e => setF({ ...f, priority: e.target.value })}><option>routine</option><option>urgent</option><option>emergency</option></select></label>
      <button className="btn btn-primary" disabled={save.kind === 'saving'}>Create</button>
      <SaveStatus s={save} />
    </form>
  );
}

// ---------------- Adm4a item master ----------------
function ItemsScreen({ canCreate }: { canCreate: boolean }) {
  const blank = { code: '', name: '', itemType: 'consumable', baseUnit: '', storage: '', reorderLevel: '' };
  const [items, setItems] = useState<any[]>([]);
  const [f, setF] = useState(blank);
  const [key, setKey] = useState(newKey);
  const [save, setSave] = useState<SaveState>({ kind: 'idle' });
  const load = useCallback(async () => { const r = await invoke('items.list', {}); if (r.ok) setItems(r.data.items); }, []);
  useEffect(() => { void load(); }, [load]);

  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    setSave({ kind: 'saving' });
    const item = Object.fromEntries(Object.entries(f).filter(([, v]) => v !== ''));
    const r = await invoke('items.create', { idempotencyKey: key, item });
    if (!r.ok) return setSave({ kind: 'failed', msg: errorText(r) });
    setSave({ kind: 'saved', msg: `Saved ${r.data.code}${r.status === 201 ? '' : ''}` });
    setKey(newKey()); setF(blank); await load();
  };
  const set = (k: keyof typeof blank) => (e: React.ChangeEvent<HTMLInputElement | HTMLSelectElement>) => { setF({ ...f, [k]: e.target.value }); setKey(newKey()); };

  return (
    <div className="card">
      <h3>Item master</h3>
      {canCreate && (
        <form className="inline-form" onSubmit={submit}>
          <label>Code <input value={f.code} onChange={set('code')} placeholder="SYR-5ML" required /></label>
          <label className="grow">Name <input value={f.name} onChange={set('name')} required /></label>
          <label>Type <select value={f.itemType} onChange={set('itemType')}>{ITEM_TYPES.map(t => <option key={t}>{t}</option>)}</select></label>
          <label>Unit <input value={f.baseUnit} onChange={set('baseUnit')} placeholder="ea" required size={6} /></label>
          <label>Reorder at <input value={f.reorderLevel} onChange={set('reorderLevel')} inputMode="decimal" size={7} /></label>
          <button className="btn btn-primary" disabled={save.kind === 'saving'}>Add item</button>
          <SaveStatus s={save} />
        </form>
      )}
      <table className="table">
        <thead><tr><th>Code</th><th>Name</th><th>Type</th><th>Unit</th><th>Reorder</th><th>Status</th></tr></thead>
        <tbody>{items.map(i => <tr key={i.id}><td className="code">{i.code}</td><td>{i.name}</td><td>{i.itemType}</td><td>{i.baseUnit}</td><td>{i.reorderLevel ?? '—'}</td><td>{i.status}</td></tr>)}</tbody>
      </table>
    </div>
  );
}

// ---------------- Adm3d audit ----------------
function AuditScreen() {
  const [events, setEvents] = useState<any[]>([]);
  const [verify, setVerify] = useState<any>(null);
  const load = useCallback(async () => { const r = await invoke('audit.list', { limit: 200 }); if (r.ok) setEvents(r.data.events); }, []);
  useEffect(() => { void load(); }, [load]);
  return (
    <div className="card">
      <div className="card-head">
        <h3>Audit trail</h3>
        <div className="actions">
          <button className="btn" onClick={async () => { const r = await invoke('audit.verify', {}); setVerify(r.ok ? r.data : { ok: false, error: errorText(r) }); }}>Verify hash chain</button>
          <button className="btn" onClick={load}>Refresh</button>
        </div>
      </div>
      {verify && <p className={`alert ${verify.ok ? 'alert-info' : 'alert-error'}`}>{verify.ok ? `✓ Chain intact — ${verify.checked} events verified` : `✕ Chain BROKEN at event ${verify.firstBrokenId ?? '?'} ${verify.error ?? ''}`}</p>}
      <table className="table dense">
        <thead><tr><th>#</th><th>Time</th><th>Actor</th><th>Action</th><th>Resource</th><th>Outcome</th><th>Reason</th></tr></thead>
        <tbody>{events.map(e => (
          <tr key={e.id} className={e.breakGlassId ? 'row-bg' : e.outcome === 'denied' ? 'row-denied' : ''}>
            <td>{e.id}</td><td className="small">{fmtTime(e.occurredAt)}</td><td>{e.actorName ?? e.actorType}</td>
            <td className="code">{e.action}{e.breakGlassId ? ' ⚑BG' : ''}</td><td className="small">{e.resourceType ?? ''} {e.resourceId?.slice(0, 13) ?? ''}</td>
            <td><span className={`badge out-${e.outcome}`}>{e.outcome}</span></td><td className="small">{e.reason ?? e.details?.permission ?? ''}</td>
          </tr>))}
        </tbody>
      </table>
    </div>
  );
}

// ---------------- Adm3a break-glass ----------------
function BreakGlassScreen({ perms, refreshMe }: { perms: Set<string>; refreshMe: () => Promise<void> }) {
  const [f, setF] = useState({ patientRef: '', reason: '', minutes: 30 });
  const [save, setSave] = useState<SaveState>({ kind: 'idle' });
  const [grants, setGrants] = useState<any[]>([]);
  const [review, setReview] = useState<Record<string, { outcome: string; note: string }>>({});
  const loadReviews = useCallback(async () => { const r = await invoke('breakGlass.reviews', {}); if (r.ok) setGrants(r.data.grants); }, []);
  useEffect(() => { if (perms.has('Adm3a:breakglass.review')) void loadReviews(); }, [perms, loadReviews]);

  return (
    <>
      {perms.has('Adm3a:breakglass.request') && (
        <form className="card bg-card" onSubmit={async e => {
          e.preventDefault();
          if (!confirm(`Activate emergency access to ${f.patientRef} for ${f.minutes} minutes? This is audited and will be reviewed.`)) return;
          setSave({ kind: 'saving' });
          const r = await invoke('breakGlass.request', f);
          if (!r.ok) return setSave({ kind: 'failed', msg: errorText(r) });
          setSave({ kind: 'saved', msg: `Emergency access active until ${fmtTime(r.data.expiresAt)}` });
          await refreshMe();
        }}>
          <h3>Break-glass emergency access</h3>
          <p className="muted">Use only when a patient needs care now and you lack routine access. Scoped to one patient, max 60 minutes, reviewed afterwards.</p>
          <div className="inline-form">
            <label>Patient ref <input value={f.patientRef} onChange={e => setF({ ...f, patientRef: e.target.value })} placeholder="PT-SYN-0001" pattern="[A-Za-z0-9-]{1,64}" required /></label>
            <label>Minutes <input type="number" min={5} max={60} value={f.minutes} onChange={e => setF({ ...f, minutes: Number(e.target.value) })} /></label>
            <label className="grow">Reason <input value={f.reason} onChange={e => setF({ ...f, reason: e.target.value })} minLength={10} required /></label>
            <button className="btn btn-danger" disabled={save.kind === 'saving'}>Activate</button>
            <SaveStatus s={save} />
          </div>
        </form>
      )}
      {perms.has('Adm3a:breakglass.review') && (
        <div className="card">
          <h3>Break-glass review queue</h3>
          <table className="table">
            <thead><tr><th>User</th><th>Patient</th><th>Reason</th><th>Granted</th><th>Actions logged</th><th>Review</th></tr></thead>
            <tbody>{grants.map(g => (
              <tr key={g.id}>
                <td>{g.user}</td><td className="code">{g.patientRef}</td><td className="small">{g.reason}</td><td className="small">{fmtTime(g.grantedAt)}</td><td>{g.auditedActions}</td>
                <td>{g.reviewOutcome ? <span className="badge">{g.reviewOutcome}</span> : (
                  <div className="actions">
                    <select aria-label="Outcome" value={review[g.id]?.outcome ?? 'appropriate'} onChange={e => setReview({ ...review, [g.id]: { note: review[g.id]?.note ?? '', outcome: e.target.value } })}>
                      <option>appropriate</option><option>inappropriate</option><option>needs_followup</option>
                    </select>
                    <input placeholder="note" aria-label="Review note" value={review[g.id]?.note ?? ''} onChange={e => setReview({ ...review, [g.id]: { outcome: review[g.id]?.outcome ?? 'appropriate', note: e.target.value } })} />
                    <button className="btn btn-sm" onClick={async () => {
                      const v = review[g.id] ?? { outcome: 'appropriate', note: '' };
                      const r = await invoke('breakGlass.review', { id: g.id, outcome: v.outcome, note: v.note });
                      if (!r.ok) alert(errorText(r));
                      await loadReviews();
                    }}>Submit</button>
                  </div>)}
                </td>
              </tr>))}
            </tbody>
          </table>
        </div>
      )}
    </>
  );
}

function ChartLookup({ refreshMe }: { refreshMe: () => Promise<void> }) {
  const [ref, setRef] = useState('');
  const [out, setOut] = useState<string | null>(null);
  return (
    <form className="card" onSubmit={async e => {
      e.preventDefault();
      const r = await invoke('chart.open', { patientRef: ref });
      setOut(r.ok ? `${r.data.note}${r.data.viaBreakGlass ? ' — opened via BREAK-GLASS.' : ''}` : errorText(r));
      await refreshMe();
    }}>
      <h3>Open patient chart (access-policy check only)</h3>
      <div className="inline-form">
        <label>Patient ref <input value={ref} onChange={e => setRef(e.target.value)} placeholder="PT-SYN-0001" pattern="[A-Za-z0-9-]{1,64}" required /></label>
        <button className="btn">Open</button>
      </div>
      {out && <p className="alert alert-info">{out}</p>}
    </form>
  );
}

// ---------------- Adm3c outbox ----------------
function OutboxScreen() {
  const [data, setData] = useState<any>(null);
  const load = useCallback(async () => { const r = await invoke('outbox.list', {}); if (r.ok) setData(r.data); }, []);
  useEffect(() => { void load(); }, [load]);
  if (!data) return null;
  return (
    <div className="card">
      <div className="card-head"><h3>Event outbox</h3><button className="btn" onClick={load}>Refresh</button></div>
      <p>Pending {data.status.pending} · retrying {data.status.retrying} · <strong className={data.status.deadLettered ? 'text-danger' : ''}>failed {data.status.deadLettered}</strong> · oldest pending {data.status.oldestPendingSeconds}s</p>
      <table className="table dense">
        <thead><tr><th>Type</th><th>From → To</th><th>Recorded</th><th>Delivered</th><th>Attempts</th><th>Error</th></tr></thead>
        <tbody>{data.events.map((e: any) => (
          <tr key={e.eventId} className={e.deadLetteredAt ? 'row-denied' : ''}>
            <td className="code">{e.type}</td><td className="code">{e.originCode} → {e.targetCode ?? '—'}</td><td className="small">{fmtTime(e.recordedAt)}</td>
            <td className="small">{e.publishedAt ? fmtTime(e.publishedAt) : e.deadLetteredAt ? 'FAILED' : 'pending'}</td><td>{e.attempts}</td><td className="small">{e.lastError ?? ''}</td>
          </tr>))}
        </tbody>
      </table>
    </div>
  );
}
