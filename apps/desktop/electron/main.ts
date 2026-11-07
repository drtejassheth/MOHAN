// MOHAN Electron main process. Security baseline per Electron security guidance [R1]:
// sandboxed renderer, context isolation, no Node in renderer, custom secure protocol, strict CSP,
// navigation/window/permission deny-by-default, sender validation on every IPC call,
// session token held only in main-process memory (never persisted, never exposed to the renderer).
import { app, BrowserWindow, ipcMain, Menu, net, protocol, session, type WebContents } from 'electron';
import { randomUUID } from 'node:crypto';
import path from 'node:path';
import { pathToFileURL } from 'node:url';
import { OPS, isTrustedSender, parseInvoke, toHttp, type ConnectionStatus, type InvokeResult } from './ipc-contract';

const SMOKE = process.argv.includes('--smoke-test');
const API_BASE = (() => {
  const raw = process.env.MOHAN_API_URL ?? 'http://127.0.0.1:4310';
  const u = new URL(raw);
  if (!['http:', 'https:'].includes(u.protocol)) throw new Error('MOHAN_API_URL must be http(s)');
  return u.origin;
})();
const RENDERER_DIR = path.join(__dirname, '..', 'renderer');
const CSP = [
  "default-src 'self'", "script-src 'self'", "style-src 'self'", "img-src 'self' data:", "font-src 'self'",
  "connect-src 'none'", "object-src 'none'", "base-uri 'none'", "frame-ancestors 'none'", "form-action 'none'",
].join('; ');

protocol.registerSchemesAsPrivileged([{ scheme: 'app', privileges: { standard: true, secure: true, supportFetchAPI: true } }]);

let token: string | null = null;
let mainWindow: BrowserWindow | null = null;
let status: ConnectionStatus = { connected: false, lastOkAt: null, lastCheckAt: new Date().toISOString(), error: 'not checked yet', health: null, apiBase: API_BASE };

async function callApi(op: Parameters<typeof toHttp>[0], args: unknown, needsAuth: boolean): Promise<InvokeResult> {
  const req = toHttp(op, args);
  const headers: Record<string, string> = { 'x-correlation-id': randomUUID(), 'x-mohan-client': `desktop/${app.getVersion()}`, ...req.headers };
  if (req.body !== undefined) headers['content-type'] = 'application/json';
  if (needsAuth) {
    if (!token) return { ok: false, status: 401, error: { code: 'unauthenticated', message: 'Not signed in' } };
    headers.authorization = `Bearer ${token}`;
  }
  let res: Response;
  try {
    res = await fetch(API_BASE + req.path, { method: req.method, headers, body: req.body !== undefined ? JSON.stringify(req.body) : undefined, signal: AbortSignal.timeout(15000) });
  } catch (e) {
    markDisconnected((e as Error).message);
    // Never report an unacknowledged write as saved.
    return { ok: false, status: 0, error: { code: 'network_unavailable', message: 'Server unreachable — not saved. Check connection and retry.', correlationId: headers['x-correlation-id'] } };
  }
  const text = await res.text();
  const body = text ? JSON.parse(text) : null;
  if (res.status === 401 && needsAuth) {
    token = null;
    mainWindow?.webContents.send('mohan:session-ended', body?.error?.message ?? 'Session ended');
  }
  if (!res.ok) return { ok: false, status: res.status, error: body?.error ?? { code: 'http_error', message: `HTTP ${res.status}` } };
  if (op === 'auth.login') {
    token = body.token;
    const { token: _hidden, ...rest } = body; // the renderer never receives the token
    return { ok: true, status: res.status, data: rest };
  }
  if (op === 'auth.logout') token = null;
  return { ok: true, status: res.status, data: body };
}

function markDisconnected(err: string) {
  status = { ...status, connected: false, lastCheckAt: new Date().toISOString(), error: err };
  mainWindow?.webContents.send('mohan:status', status);
}

async function pollHealth() {
  try {
    const res = await fetch(API_BASE + '/v1/health', { signal: AbortSignal.timeout(4000) });
    const health = await res.json();
    status = { connected: res.ok, lastOkAt: res.ok ? new Date().toISOString() : status.lastOkAt, lastCheckAt: new Date().toISOString(), error: res.ok ? null : `HTTP ${res.status}`, health, apiBase: API_BASE };
    mainWindow?.webContents.send('mohan:status', status);
  } catch (e) {
    markDisconnected((e as Error).message);
  }
}

function hardenContents(contents: WebContents) {
  contents.on('will-navigate', (e, url) => { if (!isTrustedSender(url)) e.preventDefault(); });
  contents.on('will-redirect', (e, url) => { if (!isTrustedSender(url)) e.preventDefault(); });
  contents.on('will-attach-webview', e => e.preventDefault());
  contents.setWindowOpenHandler(() => ({ action: 'deny' }));
}

function createWindow() {
  mainWindow = new BrowserWindow({
    width: 1366, height: 768, minWidth: 1024, minHeight: 640, show: false, title: 'MOHAN',
    backgroundColor: '#0f172a',
    webPreferences: {
      preload: path.join(__dirname, 'preload.cjs'),
      contextIsolation: true, sandbox: true, nodeIntegration: false, nodeIntegrationInSubFrames: false,
      webSecurity: true, allowRunningInsecureContent: false, spellcheck: false, devTools: !app.isPackaged,
    },
  });
  mainWindow.once('ready-to-show', () => { if (!SMOKE) mainWindow?.show(); });
  // Push connection status as soon as the page can receive it (and after any reload).
  mainWindow.webContents.on('did-finish-load', () => { void pollHealth(); });
  mainWindow.loadURL('app://mohan/index.html');
  mainWindow.on('closed', () => { mainWindow = null; });
}

app.on('web-contents-created', (_e, contents) => hardenContents(contents));

app.whenReady().then(async () => {
  // Serve the packaged renderer from a private, secure scheme with path-traversal protection and CSP.
  protocol.handle('app', async request => {
    const url = new URL(request.url);
    if (url.host !== 'mohan') return new Response('Not found', { status: 404 });
    const rel = decodeURIComponent(url.pathname === '/' ? '/index.html' : url.pathname);
    const file = path.normalize(path.join(RENDERER_DIR, rel));
    if (!file.startsWith(RENDERER_DIR + path.sep)) return new Response('Forbidden', { status: 403 });
    const res = await net.fetch(pathToFileURL(file).toString());
    const headers = new Headers(res.headers);
    headers.set('content-security-policy', CSP);
    headers.set('x-content-type-options', 'nosniff');
    return new Response(res.body, { status: res.status, headers });
  });

  session.defaultSession.setPermissionRequestHandler((_wc, _perm, cb) => cb(false));
  session.defaultSession.setPermissionCheckHandler(() => false);
  Menu.setApplicationMenu(Menu.buildFromTemplate([
    { role: 'appMenu' as const, visible: process.platform === 'darwin' },
    { label: 'Edit', submenu: [{ role: 'undo' }, { role: 'redo' }, { type: 'separator' }, { role: 'cut' }, { role: 'copy' }, { role: 'paste' }, { role: 'selectAll' }] },
    { label: 'View', submenu: [{ role: 'reload' }, { role: 'toggleDevTools', visible: !app.isPackaged }, { type: 'separator' }, { role: 'resetZoom' }, { role: 'zoomIn' }, { role: 'zoomOut' }] },
  ]));

  ipcMain.handle('mohan:invoke', async (event, msg): Promise<InvokeResult> => {
    if (!isTrustedSender(event.senderFrame?.url) || event.sender !== mainWindow?.webContents) {
      return { ok: false, status: 403, error: { code: 'untrusted_sender', message: 'Rejected' } };
    }
    const parsed = parseInvoke(msg);
    if (!parsed) return { ok: false, status: 400, error: { code: 'invalid_ipc', message: 'Operation not permitted or arguments invalid' } };
    return callApi(parsed.op, parsed.args, OPS[parsed.op].auth);
  });

  createWindow();
  void pollHealth();
  setInterval(pollHealth, 5000).unref();
  if (SMOKE) runSmokeTest();
});

app.on('window-all-closed', () => { token = null; app.quit(); });

// --smoke-test: verifies isolation from inside the real renderer, then exits with a JSON report.
function runSmokeTest() {
  const wc = mainWindow!.webContents;
  wc.once('did-finish-load', async () => {
    const report: Record<string, unknown> = {};
    try {
      report.isolation = await wc.executeJavaScript(`(async () => ({
        hasRequire: typeof require !== 'undefined', hasProcess: typeof process !== 'undefined',
        bridgeKeys: Object.keys(window.mohan || {}).sort(), origin: location.origin,
        cspBlocksFetch: await fetch('${API_BASE}/v1/health').then(() => false, () => true)
      }))()`);
      report.forgedOp = await wc.executeJavaScript(`window.mohan.invoke('admin.dropDatabase', {})`);
      report.badArgs = await wc.executeJavaScript(`window.mohan.invoke('tasks.transition', { id: 'not-a-uuid', to: 'x', expectedVersion: 1 })`);
      report.facilities = await wc.executeJavaScript(`window.mohan.invoke('auth.facilities', {})`);
      if (process.env.MOHAN_SMOKE_USER) {
        const creds = JSON.stringify({ username: process.env.MOHAN_SMOKE_USER, password: process.env.MOHAN_SMOKE_PASSWORD, facilityCode: 'FAC-01' });
        const login = await wc.executeJavaScript(`window.mohan.invoke('auth.login', ${creds})`);
        report.loginOk = login.ok;
        report.tokenVisibleToRenderer = JSON.stringify(login).includes('token"');
        report.me = (await wc.executeJavaScript(`window.mohan.invoke('me', {})`)).data?.roles;
        report.itemsCount = (await wc.executeJavaScript(`window.mohan.invoke('items.list', {})`)).data?.items?.length;
        // Reload: the UI must restore the main-process session, then open the Adm4a screen.
        wc.reload();
        await new Promise<void>(r => wc.once('did-finish-load', () => r()));
        await new Promise(r => setTimeout(r, 1500));
        // Optional scripted walk-through: MOHAN_SMOKE_STEPS='[{"click":"Medical"},{"wait":500},{"shot":"/path.png"}]'
        const steps: { click?: string; wait?: number; shot?: string; scroll?: string; eval?: string }[] = process.env.MOHAN_SMOKE_STEPS
          ? JSON.parse(process.env.MOHAN_SMOKE_STEPS)
          : [{ click: 'Administration' }, { wait: 300 }, { click: 'Adm4a' }];
        report.steps = [];
        for (const s of steps) {
          if (s.click) {
            const found = await wc.executeJavaScript(`(() => { const t = ${JSON.stringify(s.click)};
              const el = [...document.querySelectorAll('button, tr.clickable, [role=tab]')].find(b => b.textContent.trim().startsWith(t)) ||
                         [...document.querySelectorAll('button, tr.clickable, [role=tab]')].find(b => b.textContent.includes(t));
              if (el) el.click(); return !!el; })()`);
            (report.steps as unknown[]).push({ click: s.click, found });
            await new Promise(r => setTimeout(r, 400));
          }
          if (s.eval) { await wc.executeJavaScript(s.eval); await new Promise(r => setTimeout(r, 600)); }
          if (s.scroll) {
            await wc.executeJavaScript(`[...document.querySelectorAll('h3, h4')].find(h => h.textContent.includes(${JSON.stringify(s.scroll)}))?.scrollIntoView({ block: 'start' })`);
            await new Promise(r => setTimeout(r, 300));
          }
          if (s.wait) await new Promise(r => setTimeout(r, s.wait));
          if (s.shot) { const img = await wc.capturePage(); (await import('node:fs')).writeFileSync(s.shot, img.toPNG()); }
        }
      }
      await new Promise(r => setTimeout(r, 1500));
      report.title = await wc.executeJavaScript('document.title');
      report.renderedText = (await wc.executeJavaScript('document.body.innerText')).slice(0, 400);
      if (process.env.MOHAN_SMOKE_SCREENSHOT) {
        const img = await wc.capturePage();
        (await import('node:fs')).writeFileSync(process.env.MOHAN_SMOKE_SCREENSHOT, img.toPNG());
      }
    } catch (e) {
      report.error = (e as Error).message;
    }
    console.log('SMOKE_REPORT ' + JSON.stringify(report));
    app.exit(0);
  });
}
