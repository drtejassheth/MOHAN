// Draws MOHAN's app icon and writes every file the app and the installers need:
//   packaging/mac/MOHAN.icns              (Mac app)
//   packaging/windows/mohan.ico           (Windows program, installer and shortcuts)
//   crates/mohan-desktop/assets/icon-128.rgba   (window / taskbar icon, raw RGBA)
// Run on a Mac with Google Chrome installed:  node packaging/make-icons.mjs
// The drawing is the logo from crates/mohan-desktop/src/icons.rs (LogoMark) on a dark tile.
import { spawn, execFileSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..');
const CHROME = process.env.CHROME || '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome';

const LOGO = `
  <path d="M20 2.5 35.2 11.2v17.6L20 37.5 4.8 28.8V11.2Z" fill="none" stroke="url(#lg)" stroke-width="2.2" stroke-linejoin="round"/>
  <circle cx="20" cy="12.5" r="3" fill="#fb7185"/><circle cx="27.5" cy="20" r="3" fill="#2dd4bf"/>
  <circle cx="20" cy="27.5" r="3" fill="#60a5fa"/><circle cx="12.5" cy="20" r="3" fill="#c084fc"/>
  <path d="M20 15.5v9M15.5 20h9" stroke="url(#lg)" stroke-width="1.6" stroke-linecap="round"/>`;
// Mac icons sit on an 824-px tile inside a 1024 canvas; Windows icons fill the canvas.
const svg = (inset, radius, scale) => `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024">
  <defs>
    <linearGradient id="bg" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#18244a"/><stop offset="1" stop-color="#090e1d"/></linearGradient>
    <linearGradient id="lg" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#22d3ee"/><stop offset=".55" stop-color="#818cf8"/><stop offset="1" stop-color="#f472b6"/></linearGradient>
  </defs>
  <rect x="${inset}" y="${inset}" width="${1024 - 2 * inset}" height="${1024 - 2 * inset}" rx="${radius}" fill="url(#bg)"/>
  <rect x="${inset + 3}" y="${inset + 3}" width="${1018 - 2 * inset}" height="${1018 - 2 * inset}" rx="${radius - 3}" fill="none" stroke="#fff" stroke-opacity=".09" stroke-width="6"/>
  <g transform="translate(${512 - 20 * scale} ${512 - 20 * scale}) scale(${scale})">${LOGO}</g>
</svg>`;
const MAC = svg(100, 186, 14.5);
const WIN = svg(20, 216, 18);

// ---- render in headless Chrome (canvas gives PNG and raw pixels at each size) ----
const profile = mkdtempSync(join(tmpdir(), 'mohan-icons-'));
const chrome = spawn(CHROME, ['--headless=new', '--remote-debugging-port=9337', `--user-data-dir=${profile}`, '--no-first-run', 'about:blank'], { stdio: 'ignore' });
const sleep = ms => new Promise(r => setTimeout(r, ms));
let page;
for (let i = 0; i < 50 && !page; i++) {
  await sleep(200);
  try { page = (await (await fetch('http://127.0.0.1:9337/json')).json()).find(t => t.type === 'page'); } catch {}
}
if (!page) { chrome.kill(); throw new Error('Chrome did not start'); }
const ws = new WebSocket(page.webSocketDebuggerUrl);
await new Promise(r => ws.addEventListener('open', r, { once: true }));
let id = 0; const pending = new Map();
ws.addEventListener('message', e => { const m = JSON.parse(e.data); pending.get(m.id)?.(m); pending.delete(m.id); });
const evaluate = expr => new Promise((res, rej) => { const i = ++id; pending.set(i, m => m.result?.exceptionDetails ? rej(new Error(JSON.stringify(m.result.exceptionDetails))) : res(m.result.result.value)); ws.send(JSON.stringify({ id: i, method: 'Runtime.evaluate', params: { expression: expr, awaitPromise: true, returnByValue: true } })); });
// One size per call keeps each answer small.
const render = async (svgText, sizes) => {
  const out = {};
  for (const s of sizes) {
    out[s] = await evaluate(`(async () => {
      const img = new Image();
      await new Promise((ok, bad) => { img.onload = ok; img.onerror = () => bad(new Error('the drawing did not load')); img.src = 'data:image/svg+xml;base64,' + btoa(${JSON.stringify(svgText)}); });
      const c = document.createElement('canvas'); c.width = c.height = ${s};
      const x = c.getContext('2d'); x.imageSmoothingQuality = 'high'; x.drawImage(img, 0, 0, ${s}, ${s});
      let bin = '';
      if (${s} <= 128) { const d = x.getImageData(0, 0, ${s}, ${s}).data; for (let i = 0; i < d.length; i += 0x8000) bin += String.fromCharCode.apply(null, d.subarray(i, i + 0x8000)); }
      return { png: c.toDataURL('image/png').split(',')[1], rgba: btoa(bin) };
    })()`);
    process.stdout.write(` ${s}`);
  }
  return out;
};
const b64 = s => Buffer.from(s, 'base64');
console.log('drawing…');
const mac = await render(MAC, [16, 32, 64, 128, 256, 512, 1024]);
const win = await render(WIN, [16, 24, 32, 48, 64, 128, 256]);
ws.close(); chrome.kill(); await sleep(300); rmSync(profile, { recursive: true, force: true });

// ---- Mac: .icns through iconutil ----
const iconset = join(mkdtempSync(join(tmpdir(), 'mohan-iconset-')), 'MOHAN.iconset');
mkdirSync(iconset);
for (const [name, size] of [['16x16', 16], ['16x16@2x', 32], ['32x32', 32], ['32x32@2x', 64], ['128x128', 128], ['128x128@2x', 256], ['256x256', 256], ['256x256@2x', 512], ['512x512', 512], ['512x512@2x', 1024]]) {
  writeFileSync(join(iconset, `icon_${name}.png`), b64(mac[size].png));
}
execFileSync('/usr/bin/iconutil', ['-c', 'icns', iconset, '-o', join(ROOT, 'packaging/mac/MOHAN.icns')]);
rmSync(dirname(iconset), { recursive: true, force: true });

// ---- Windows: .ico (plain bitmaps for the small sizes, PNG for 256) ----
const bmpEntry = (rgba, s) => {
  const head = Buffer.alloc(40);
  head.writeUInt32LE(40, 0); head.writeInt32LE(s, 4); head.writeInt32LE(s * 2, 8); head.writeUInt16LE(1, 12); head.writeUInt16LE(32, 14); head.writeUInt32LE(s * s * 4, 20);
  const px = Buffer.alloc(s * s * 4);
  const rowBytes = Math.ceil(s / 32) * 4, mask = Buffer.alloc(rowBytes * s);
  for (let y = 0; y < s; y++) for (let x = 0; x < s; x++) {
    const i = (y * s + x) * 4, o = ((s - 1 - y) * s + x) * 4; // bottom-up, BGRA
    px[o] = rgba[i + 2]; px[o + 1] = rgba[i + 1]; px[o + 2] = rgba[i]; px[o + 3] = rgba[i + 3];
    if (rgba[i + 3] === 0) mask[(s - 1 - y) * rowBytes + (x >> 3)] |= 0x80 >> (x & 7);
  }
  return Buffer.concat([head, px, mask]);
};
const entries = [16, 24, 32, 48, 64, 128, 256].map(s => ({ s, data: s === 256 ? b64(win[s].png) : bmpEntry(b64(win[s].rgba), s) }));
const dir = Buffer.alloc(6 + 16 * entries.length);
dir.writeUInt16LE(1, 2); dir.writeUInt16LE(entries.length, 4);
let offset = dir.length;
entries.forEach((e, n) => {
  const o = 6 + 16 * n;
  dir[o] = e.s === 256 ? 0 : e.s; dir[o + 1] = e.s === 256 ? 0 : e.s;
  dir.writeUInt16LE(1, o + 4); dir.writeUInt16LE(32, o + 6); dir.writeUInt32LE(e.data.length, o + 8); dir.writeUInt32LE(offset, o + 12);
  offset += e.data.length;
});
writeFileSync(join(ROOT, 'packaging/windows/mohan.ico'), Buffer.concat([dir, ...entries.map(e => e.data)]));

// ---- window icon: raw RGBA, 128 × 128 ----
writeFileSync(join(ROOT, 'crates/mohan-desktop/assets/icon-128.rgba'), b64(win[128].rgba));
writeFileSync(join(ROOT, 'packaging/icon.png'), b64(mac[512].png));
console.log('icons written');
