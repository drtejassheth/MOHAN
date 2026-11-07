import { useCallback, useEffect, useState } from 'react';
import { errorText, fmtTime, invoke, type ConnectionStatus } from './api';
import { Home, RingView, SubdivisionView } from './screens';
import { EpisodeView } from './med1/Episode';
import { CodeRunner } from './med1/CodeRunner';
import { HomeIcon, LogoMark, LogoutIcon, MoonIcon, RingIcon, SunIcon } from './ui/Icons';

export interface Me {
  user: { id: string; username: string; displayName: string };
  facility: { id: string; code: string };
  roles: string[];
  permissions: string[];
  breakGlass: { id: string; patientRef: string; expiresAt: string }[];
  identityProvider: string;
}
export interface Sub { code: string; name: string; formalName: string; phase: number; canView: boolean; canWork: boolean }
export interface Division { code: string; name: string; formalName: string; subdivisions: Sub[] }
export interface Ring { code: string; name: string; divisions: Division[] }
export type Route = { kind: 'home' } | { kind: 'ring'; code: string } | { kind: 'sub'; code: string }
  | { kind: 'episode'; id: string } | { kind: 'code'; id: string } | { kind: 'practice'; population: 'adult' | 'paediatric' };

type Theme = 'dark' | 'light';
const readTheme = (): Theme => { try { return localStorage.getItem('mohan.theme') === 'light' ? 'light' : 'dark'; } catch { return 'dark'; } };
export function useTheme() {
  const [theme, setTheme] = useState<Theme>(readTheme);
  useEffect(() => {
    document.documentElement.dataset.theme = theme;
    try { localStorage.setItem('mohan.theme', theme); } catch { /* per-viewer convenience only */ }
  }, [theme]);
  return [theme, () => setTheme(t => (t === 'dark' ? 'light' : 'dark'))] as const;
}

function ThemeToggle({ theme, toggle }: { theme: Theme; toggle: () => void }) {
  return (
    <button className="icon-btn" onClick={toggle} aria-label={`Switch to ${theme === 'dark' ? 'light' : 'dark'} theme`} title={theme === 'dark' ? 'Light theme' : 'Dark theme'}>
      {theme === 'dark' ? <SunIcon /> : <MoonIcon />}
    </button>
  );
}

function Clock() {
  const [now, setNow] = useState(() => new Date());
  useEffect(() => { const t = setInterval(() => setNow(new Date()), 15_000); return () => clearInterval(t); }, []);
  return <span className="clock">{now.toLocaleTimeString('en-IN', { timeZone: 'Asia/Kolkata', hour: '2-digit', minute: '2-digit' })}<small>{now.toLocaleDateString('en-IN', { timeZone: 'Asia/Kolkata', weekday: 'short', day: 'numeric', month: 'short' })}</small></span>;
}

const initials = (name: string) => name.split(/\s+/).filter(w => /^[A-Za-z]/.test(w)).slice(0, 2).map(w => w[0]!.toUpperCase()).join('');

export function App() {
  const [theme, toggleTheme] = useTheme();
  const [status, setStatus] = useState<ConnectionStatus | null>(null);
  const [me, setMe] = useState<Me | null>(null);
  const [rings, setRings] = useState<Ring[]>([]);
  const [notice, setNotice] = useState<string | null>(null);
  const [route, setRoute] = useState<Route>({ kind: 'home' });

  useEffect(() => window.mohan.onStatus(setStatus), []);
  // Don't depend on the first status push arriving after (re)load: ask once directly.
  useEffect(() => {
    invoke('health', {}).then(r => setStatus(cur => cur ?? (r.ok
      ? { connected: true, lastOkAt: new Date().toISOString(), lastCheckAt: new Date().toISOString(), error: null, health: r.data, apiBase: '' }
      : { connected: false, lastOkAt: null, lastCheckAt: new Date().toISOString(), error: r.error.message, health: null, apiBase: '' })));
  }, []);
  useEffect(() => window.mohan.onSessionEnded(reason => { setMe(null); setNotice(`Signed out: ${reason}`); }), []);

  const refreshMe = useCallback(async () => {
    const [m, c] = await Promise.all([invoke('me', {}), invoke('catalog', {})]);
    if (m.ok && c.ok) { setMe(m.data); setRings(c.data.rings); }
  }, []);

  // Restore an existing main-process session after a window reload (token never leaves main).
  useEffect(() => { void refreshMe(); }, [refreshMe]);

  const logout = async () => { await invoke('auth.logout', {}); setMe(null); setRoute({ kind: 'home' }); };

  return (
    <div className="app">
      <div className="env-banner" role="note">DEVELOPMENT BUILD · SYNTHETIC DATA ONLY · DEV-LOCAL IDENTITY — NOT FOR PATIENT CARE</div>
      {!me ? (
        <Login status={status} notice={notice} theme={theme} toggleTheme={toggleTheme} onLoggedIn={async () => { setNotice(null); await refreshMe(); }} />
      ) : (
        <Shell me={me} rings={rings} status={status} route={route} setRoute={setRoute} onLogout={logout} refreshMe={refreshMe} theme={theme} toggleTheme={toggleTheme} />
      )}
    </div>
  );
}

function StatusPill({ status }: { status: ConnectionStatus | null }) {
  if (!status) return <span className="pill pill-unknown">◌ Checking server…</span>;
  if (!status.connected) {
    return (
      <span className="pill pill-down" role="status" title={status.error ?? ''}>
        ✕ DISCONNECTED · last OK {fmtTime(status.lastOkAt)} · changes will NOT be saved
      </span>
    );
  }
  const ob = status.health?.outbox;
  const degraded = status.health?.status === 'degraded';
  return (
    <span className={`pill ${degraded ? 'pill-warn' : 'pill-ok'}`} role="status">
      <span className="pulse-dot" aria-hidden="true" />{degraded ? 'Degraded' : 'Online'} · {status.health?.database.kind === 'pglite' ? 'dev DB' : 'DB'} · sync {fmtTime(status.lastOkAt).split(', ').pop()}
      {ob ? ` · queue ${ob.pending}${ob.deadLettered ? ` · ${ob.deadLettered} FAILED` : ''}` : ''}
    </span>
  );
}

function Login({ status, notice, onLoggedIn, theme, toggleTheme }: { status: ConnectionStatus | null; notice: string | null; onLoggedIn: () => Promise<void>; theme: Theme; toggleTheme: () => void }) {
  const [facilities, setFacilities] = useState<{ code: string; name: string }[]>([]);
  const [form, setForm] = useState({ username: '', password: '', facilityCode: '' });
  const [err, setErr] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    if (!status?.connected || facilities.length) return;
    invoke('auth.facilities', {}).then(r => {
      if (r.ok) { setFacilities(r.data.facilities); setForm(f => ({ ...f, facilityCode: f.facilityCode || r.data.facilities[0]?.code || '' })); }
    });
  }, [status?.connected, facilities.length]);

  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    setBusy(true); setErr(null);
    const r = await invoke('auth.login', form);
    setBusy(false);
    setForm(f => ({ ...f, password: '' }));
    if (!r.ok) return setErr(errorText(r));
    await onLoggedIn();
  };

  return (
    <main className="login">
      <div className="login-orbs" aria-hidden="true"><span /><span /><span /></div>
      <div className="login-theme"><ThemeToggle theme={theme} toggle={toggleTheme} /></div>
      <form className="card login-card" onSubmit={submit} aria-labelledby="login-title">
        <div className="login-brand"><LogoMark size={52} />
          <div><h1 id="login-title">MOHAN</h1><p className="muted">Multi-Operative Hospital Administration Network</p></div>
        </div>
        <div className="login-rings" aria-hidden="true">{['Med', 'Mnt', 'Adm', 'Edu'].map(c => <span key={c} className={`ring-chip ring-${c}`}><RingIcon code={c} /></span>)}</div>
        <StatusPill status={status} />
        {notice && <p className="alert alert-info">{notice}</p>}
        <label>Facility
          <select value={form.facilityCode} onChange={e => setForm({ ...form, facilityCode: e.target.value })} required>
            {facilities.map(f => <option key={f.code} value={f.code}>{f.code} — {f.name}</option>)}
          </select>
        </label>
        <label>Username
          <input autoFocus autoComplete="username" value={form.username} onChange={e => setForm({ ...form, username: e.target.value })} required />
        </label>
        <label>Password
          <input type="password" autoComplete="current-password" value={form.password} onChange={e => setForm({ ...form, password: e.target.value })} required />
        </label>
        {err && <p className="alert alert-error" role="alert">{err}</p>}
        <button className="btn btn-primary" disabled={busy || !status?.connected}>{busy ? 'Signing in…' : 'Sign in'}</button>
        <p className="muted small">Development sign-in. Production uses the hospital identity provider (OIDC + MFA).</p>
      </form>
    </main>
  );
}

function Shell(props: { me: Me; rings: Ring[]; status: ConnectionStatus | null; route: Route; setRoute: (r: Route) => void; onLogout: () => void; refreshMe: () => Promise<void>; theme: Theme; toggleTheme: () => void }) {
  const { me, rings, status, route, setRoute, onLogout, refreshMe, theme, toggleTheme } = props;
  const [opened, setOpened] = useState<Set<string>>(new Set());
  const toggleDiv = (code: string) => setOpened(c => { const n = new Set(c); if (n.has(code)) n.delete(code); else n.add(code); return n; });
  const activeRing = route.kind === 'ring' ? route.code : route.kind === 'sub' ? route.code.slice(0, 3) : route.kind === 'home' ? null : 'Med';
  return (
    <>
      <header className="topbar">
        <button className="brand" onClick={() => setRoute({ kind: 'home' })} aria-label="MOHAN home"><LogoMark /><span className="wordmark">MOHAN<small>Hospital Network</small></span></button>
        <span className="facility" title="Current facility">{me.facility.code}</span>
        <StatusPill status={status} />
        <span className="spacer" />
        <Clock />
        <span className="user-chip" title={me.roles.join(', ')}>
          <span className="avatar" aria-hidden="true">{initials(me.user.displayName) || '•'}</span>
          <span className="user-text">{me.user.displayName}<small>{me.roles.map(r => r.replace(/_/g, ' ')).join(', ') || 'no role'}</small></span>
        </span>
        <ThemeToggle theme={theme} toggle={toggleTheme} />
        <button className="icon-btn" onClick={onLogout} aria-label="Sign out" title="Sign out"><LogoutIcon /></button>
      </header>
      {me.breakGlass.length > 0 && (
        <div className="bg-banner" role="alert">
          BREAK-GLASS ACTIVE for {me.breakGlass.map(b => `${b.patientRef} until ${fmtTime(b.expiresAt)}`).join('; ')} — every action is flagged for review
        </div>
      )}
      <div className="layout">
        <nav className="sidenav" aria-label="Process rings">
          <button className={`nav-item ${route.kind === 'home' ? 'active' : ''}`} onClick={() => setRoute({ kind: 'home' })}><span className="nav-icon"><HomeIcon /></span>Command centre</button>
          <div className="nav-section">Process rings</div>
          {rings.map(r => (
            <div key={r.code} className={`nav-ring ring-${r.code}`}>
              <button className={`nav-item ${activeRing === r.code ? 'active' : ''}`} onClick={() => setRoute({ kind: 'ring', code: r.code })} aria-expanded={activeRing === r.code}>
                <span className="nav-icon"><RingIcon code={r.code} /></span>{r.name}<span className="nav-code">{r.code}</span>
              </button>
              {activeRing === r.code && r.divisions.map(d => {
                // Only the division you are working in is expanded by default; others open on click.
                const open = opened.has(d.code) || (route.kind === 'sub' && route.code.startsWith(d.code));
                return (
                  <div key={d.code} className="nav-div">
                    <button className={`nav-div-title ${open ? 'open' : ''}`} onClick={() => toggleDiv(d.code)} aria-expanded={open} title={d.formalName}>
                      <span className="nav-code">{d.code}</span>{d.name}
                    </button>
                    {open && d.subdivisions.map(s => (
                      <button key={s.code} className={`nav-sub ${route.kind === 'sub' && route.code === s.code ? 'active' : ''} ${s.canView ? '' : 'dim'}`}
                        onClick={() => setRoute({ kind: 'sub', code: s.code })} title={`${s.code} · ${s.formalName}`}>
                        <span className="nav-code">{s.code.slice(-2)}</span>{s.name}
                      </button>
                    ))}
                  </div>
                );
              })}
            </div>
          ))}
        </nav>
        <main className="content">
          {route.kind === 'home' && <Home me={me} rings={rings} setRoute={setRoute} />}
          {route.kind === 'ring' && <RingView ring={rings.find(r => r.code === route.code)!} setRoute={setRoute} />}
          {route.kind === 'sub' && <SubdivisionView key={route.code} me={me} rings={rings} code={route.code} refreshMe={refreshMe} setRoute={setRoute} />}
          {route.kind === 'episode' && <EpisodeView key={route.id} id={route.id} me={me} setRoute={setRoute} />}
          {route.kind === 'code' && <CodeRunner key={route.id} id={route.id} setRoute={setRoute} />}
          {route.kind === 'practice' && <CodeRunner key="practice" practice={{ population: route.population }} setRoute={setRoute} />}
        </main>
      </div>
    </>
  );
}
