const fs = require('fs');
const os = require('os');
const path = require('path');

function loadPlaywright() {
  const candidates = [
    process.env.PLAYWRIGHT_CORE,
    '/usr/lib/node_modules/playwright-core',
    'playwright-core',
  ].filter(Boolean);
  for (const candidate of candidates) {
    try {
      return require(candidate);
    } catch {}
  }
  throw new Error('No encuentro playwright-core. Definí PLAYWRIGHT_CORE.');
}

function resolveChrome() {
  if (process.env.CHROME_PATH) return process.env.CHROME_PATH;
  const base = path.join(os.homedir(), '.cache/ms-playwright');
  if (fs.existsSync(base)) {
    const dirs = fs.readdirSync(base)
      .filter((name) => name.startsWith('chromium-'))
      .sort()
      .reverse();
    for (const dir of dirs) {
      for (const rel of ['chrome-linux64/chrome', 'chrome-linux/chrome']) {
        const candidate = path.join(base, dir, rel);
        if (fs.existsSync(candidate)) return candidate;
      }
    }
  }
  throw new Error('No encuentro Chromium de Playwright. Definí CHROME_PATH.');
}

const { chromium } = loadPlaywright();
const chromePath = resolveChrome();

if (process.argv[2] === '--check') {
  console.log('playwright-core: ok');
  console.log('chromium:', chromePath);
  process.exit(0);
}

const outDir = process.argv[2];
if (!outDir) {
  console.error('Uso: capture_ws.js <directorio_salida>');
  process.exit(2);
}

const HOST_MATCH = process.env.WS_HOST_MATCH || 'dvr163.com';
const MAX_BYTES = Number(process.env.WS_MAX_BYTES || 4 * 1024 * 1024 * 1024);
const MAX_MS = Number(process.env.WS_MAX_MS || 2 * 60 * 60 * 1000);

fs.mkdirSync(outDir, { recursive: true, mode: 0o700 });
fs.chmodSync(outDir, 0o700);

const binPath = path.join(outDir, 'frames.bin');
const metaPath = path.join(outDir, 'frames.jsonl');
const binFd = fs.openSync(binPath, 'w', 0o600);
const metaFd = fs.openSync(metaPath, 'w', 0o600);
fs.chmodSync(binPath, 0o600);
fs.chmodSync(metaPath, 0o600);

let seq = 0;
let saved = 0;
let recvBytes = 0;
let sentBytes = 0;
let wsCount = 0;
let stopping = false;

function safeUrl(raw) {
  try {
    const u = new URL(raw);
    const keys = [...new URLSearchParams(u.search).keys()];
    return `${u.protocol}//${u.hostname}${u.pathname} q=[${keys.join(',')}]`;
  } catch {
    return '<ws>';
  }
}

function saveFrame(ws, dir, frame) {
  if (stopping) return;
  let parsed;
  try {
    parsed = new URL(ws.url());
  } catch {
    return;
  }
  if (!parsed.hostname.includes(HOST_MATCH)) return;

  const payload = frame.payload;
  const isBinary = Buffer.isBuffer(payload);
  const buf = isBinary ? payload : Buffer.from(payload || '', 'utf8');
  if (!buf.length) return;
  if (saved + buf.length > MAX_BYTES) return;

  const header = Buffer.alloc(10);
  header.writeUInt32BE(buf.length, 0);
  header.writeUInt8(dir === 'recv' ? 0 : 1, 4);
  header.writeUInt8(isBinary ? 1 : 0, 5);
  header.writeUInt32BE(seq, 6);
  fs.writeSync(binFd, header);
  fs.writeSync(binFd, buf);

  fs.writeSync(metaFd, JSON.stringify({
    seq,
    ts: Date.now(),
    dir,
    binary: isBinary,
    len: buf.length,
    host: parsed.hostname,
    path: parsed.pathname,
    qkeys: [...new URLSearchParams(parsed.search).keys()],
  }) + '\n');

  if (dir === 'recv') recvBytes += buf.length;
  else sentBytes += buf.length;
  saved += buf.length;
  seq++;
}

function attachWs(ws) {
  wsCount++;
  console.log('WS_OPEN', safeUrl(ws.url()));
  ws.on('framesent', (frame) => saveFrame(ws, 'sent', frame));
  ws.on('framereceived', (frame) => saveFrame(ws, 'recv', frame));
  ws.on('socketerror', (err) => {
    console.log('WS_ERROR', safeUrl(ws.url()), String(err).slice(0, 120));
  });
  ws.on('close', () => console.log('WS_CLOSE', safeUrl(ws.url())));
}

function attachPage(page) {
  page.on('websocket', attachWs);
}

(async () => {
  const profileDir = fs.mkdtempSync(path.join(os.tmpdir(), 'cam-chrome-'));
  fs.chmodSync(profileDir, 0o700);
  console.log('PROFILE', profileDir);

  const context = await chromium.launchPersistentContext(profileDir, {
    headless: false,
    executablePath: chromePath,
    args: ['--no-sandbox', '--disable-dev-shm-usage'],
    viewport: null,
  });

  context.on('page', attachPage);
  for (const page of context.pages()) attachPage(page);

  const page = context.pages()[0] || (await context.newPage());
  await page.goto('https://v.dvr163.com/');
  console.log('READY');

  const stats = setInterval(() => {
    console.log(`STATS frames=${seq} saved=${saved} recv=${recvBytes} sent=${sentBytes} ws=${wsCount}`);
  }, 5000);

  const stop = async (reason) => {
    if (stopping) return;
    stopping = true;
    console.log('STOPPING', reason);
    clearInterval(stats);
    try {
      await Promise.race([
        context.close(),
        new Promise((resolve) => setTimeout(resolve, 5000)),
      ]);
    } catch {}
    try { fs.closeSync(binFd); } catch {}
    try { fs.closeSync(metaFd); } catch {}
    try { fs.rmSync(profileDir, { recursive: true, force: true }); } catch {}
    console.log(`DONE frames=${seq} saved=${saved} recv=${recvBytes} sent=${sentBytes}`);
    process.exit(0);
  };

  process.on('SIGINT', () => stop('SIGINT'));
  process.on('SIGTERM', () => stop('SIGTERM'));
  setTimeout(() => stop('MAX_MS'), MAX_MS);
})().catch((err) => {
  console.error('FATAL', err && err.message ? err.message : String(err));
  try { fs.closeSync(binFd); } catch {}
  try { fs.closeSync(metaFd); } catch {}
  process.exit(1);
});
