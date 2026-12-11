import { spawn } from 'node:child_process';
import { mkdir, readdir, rm, writeFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import { dirname, resolve } from 'node:path';
import { chromium } from 'playwright-core';
import { captureData } from './capture-data.mjs';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '../..');
const output = resolve(root, 'site/src/assets/shots');
const presets = ['default', 'amoled', 'tokyo', 'catppuccin', 'nord', 'atom', 'keepassxc', 'dracula', 'gruvbox'];
const onlyArg = process.argv.slice(2).find((arg) => arg.startsWith('--only='));
const only = onlyArg?.slice(7) ?? '';
if (onlyArg && !only) throw new Error('--only requires a filename prefix');
const names = [];
for (const locale of ['en', 'pt-br']) for (const mode of ['light', 'dark']) {
  for (const kind of ['hero', 'search', 'totp', 'health']) names.push(`${kind}-${locale}-${mode}.webp`);
  for (const preset of presets) names.push(`theme-${preset}-${locale}-${mode}.webp`);
}
const selected = names.filter((name) => name.startsWith(only));
if (!selected.length) throw new Error(`No captures match ${only}`);
const server = spawn('./node_modules/.bin/vite', ['--port', '1427', '--strictPort'], {
  cwd: resolve(root, 'apps/desktop'), stdio: ['ignore', 'pipe', 'pipe'],
});
let serverError = '';
let serverReady = false;
server.stdout.on('data', (chunk) => { serverError += chunk; if (chunk.toString().includes('Local:')) serverReady = true; });
server.stderr.on('data', (chunk) => { serverError += chunk; });
server.on('error', (error) => { serverError += error.message; });
let stopped = false;
const stop = () => { if (!stopped) { stopped = true; server.kill('SIGTERM'); } };
process.on('SIGINT', () => { stop(); process.exit(130); });
process.on('SIGTERM', () => { stop(); process.exit(143); });
let browser;
try {
  for (let attempt = 0; ; attempt++) {
    if (server.exitCode !== null || server.signalCode || serverError.includes('EADDRINUSE')) throw new Error(`Vite failed: ${serverError}`);
    if (serverReady) {
      try {
        const response = await fetch('http://localhost:1427/');
        if (response.ok) break;
      } catch {}
    }
    if (attempt >= 100) throw new Error(`Vite did not start: ${serverError}`);
    await new Promise((done) => setTimeout(done, 100));
  }
  browser = await chromium.launch(process.env.CHROME_PATH ? { executablePath: process.env.CHROME_PATH } : { channel: 'chrome' });
  await mkdir(output, { recursive: true });
  const own = /^(?:hero|search|totp|health)-(?:en|pt-br)-(?:light|dark)\.webp$|^theme-(?:default|amoled|tokyo|catppuccin|nord|atom|keepassxc|dracula|gruvbox)-(?:en|pt-br)-(?:light|dark)\.webp$/;
  for (const file of await readdir(output)) if (own.test(file) && file.startsWith(only)) await rm(resolve(output, file));

  for (const name of selected) {
    const parts = name.slice(0, -5).split('-');
    const themeShot = parts[0] === 'theme';
    const preset = themeShot ? parts[1] : 'default';
    const mode = parts.at(-1);
    const locale = name.includes('-pt-br-') ? 'pt-br' : 'en';
    const lang = locale === 'en' ? 'en' : 'pt-BR';
    const entries = captureData(locale);
    const context = await browser.newContext({ viewport: { width: 1280, height: 800 }, deviceScaleFactor: themeShot ? 1.5 : 2, reducedMotion: 'reduce', colorScheme: mode, locale: lang });
    const external = [];
    try {
      await context.route('**/*', async (route) => {
        const url = new URL(route.request().url());
        if (!['localhost', '127.0.0.1', '[::1]'].includes(url.hostname)) {
          external.push(url.href);
          return route.abort();
        }
        if (url.pathname === '/' && route.request().isNavigationRequest()) {
          const response = await route.fetch();
          const html = await response.text();
          const bootstrap = `import { api } from '/src/lib/tauri.ts';\nconst entries = ${JSON.stringify(entries)};\nfor (const entry of await api.listEntries('')) { await api.deleteEntry(entry.uuid); await api.deleteEntry(entry.uuid); }\nfor (const group of new Set(entries.map(e => e.groupPath))) await api.createGroup(group);\nfor (const entry of entries) await api.addEntry(entry);\n// O mock não calcula repetidas; o núcleo Rust (bkp-core/health.rs) calcula.\nconst byPassword = Map.groupBy(entries, e => e.password);\nconst analyze = api.analyzeHealth.bind(api);\napi.analyzeHealth = async () => { const report = await analyze(); const all = await api.listEntries(''); const reused = [...byPassword.values()].filter(g => g.length > 1).flat(); const extra = reused.map(e => { const s = all.find(x => x.title === e.title); return { uuid: s.uuid, title: s.title, groupPath: s.groupPath, score: 1, kind: 'reusedPassword' }; }); return { ...report, reusedCount: extra.length, issues: [...report.issues, ...extra] }; };\n// Esconde os grupos fixos do mock, que existem só em português.\nconst tree = api.getGroupTree.bind(api);\napi.getGroupTree = async () => { const r = await tree(); r.children = r.children.filter(g => g.entryCount > 0); return r; };\napi.getTotp = async () => ({ code: '482910', validForSecs: 20, periodSecs: 30 });\nconst config = await api.getConfig();\nawait api.setUiConfig({ ...config.ui, language: ${JSON.stringify(lang)}, theme: ${JSON.stringify(mode)}, themePreset: ${JSON.stringify(preset)}, expandedGroups: ['g1'] });\nawait import('/src/main.tsx');`;
          return route.fulfill({ response, body: html.replace('<script type="module" src="/src/main.tsx"></script>', `<script type="module">${bootstrap}</script>`) });
        }
        return route.continue();
      });
      const page = await context.newPage();
      await page.goto('http://localhost:1427/', { waitUntil: 'networkidle' });
      await page.getByLabel(locale === 'en' ? 'Master password' : 'Senha mestra').fill('demo');
      await page.getByRole('button', { name: locale === 'en' ? 'Unlock vault' : 'Desbloquear cofre' }).click();
      await page.getByRole('button', { name: locale === 'en' ? 'Not now' : 'Agora não' }).click();
      const list = page.getByRole('region', { name: 'Lista de entradas' });
      await list.getByText(entries[0].title, { exact: true }).click();
      const detail = page.getByRole('region', { name: 'Detalhes da entrada' });
      await detail.getByRole('button', { name: locale === 'en' ? 'Copy TOTP' : 'Copiar TOTP' }).waitFor();
      await page.addStyleTag({ content: '* { caret-color: transparent !important; } [role="status"] { visibility: hidden !important; }' });
      // Espera o fim da transição de entrada do painel.
      await page.waitForTimeout(700);
      let clip;
      if (name.startsWith('search-')) {
        await page.keyboard.press('Control+k');
        const dialog = page.getByRole('dialog');
        await dialog.locator('input').fill(locale === 'en' ? 'account' : 'conta');
        await dialog.locator('li').nth(2).waitFor();
        await page.waitForTimeout(500);
        const box = await dialog.boundingBox();
        clip = { x: Math.max(0, box.x - 48), y: Math.max(0, box.y - 48), width: Math.min(1280, box.x + box.width + 48) - Math.max(0, box.x - 48), height: Math.min(800, box.y + box.height + 48) - Math.max(0, box.y - 48) };
      } else if (name.startsWith('totp-')) {
        const box = await detail.boundingBox();
        const totp = await detail.getByRole('button', { name: locale === 'en' ? 'Copy TOTP' : 'Copiar TOTP' }).boundingBox();
        clip = { x: box.x, y: box.y, width: box.width, height: Math.min(box.height, totp.y + totp.height + 60 - box.y) };
      } else if (name.startsWith('health-')) {
        await page.evaluate(async () => { const { useUiStore } = await import('/src/store/ui.ts'); useUiStore.getState().setActiveView('health'); });
        const health = page.getByRole('region', { name: locale === 'en' ? 'Password health' : 'Saúde das senhas' });
        await health.locator('li').first().waitFor();
        await page.waitForTimeout(500);
        const box = await health.boundingBox();
        const first = await health.locator('li').first().boundingBox();
        const last = await health.locator('li').last().boundingBox();
        clip = { x: first.x - 32, y: box.y, width: first.width + 64, height: last.y + last.height + 32 - box.y };
      }
      if (external.length) throw new Error(`External requests attempted: ${external.join(', ')}`);
      await page.mouse.move(0, 0);
      const cdp = await context.newCDPSession(page);
      const result = await cdp.send('Page.captureScreenshot', { format: 'webp', quality: 86, ...(clip ? { clip: { ...clip, scale: 1 } } : {}) });
      const buffer = Buffer.from(result.data, 'base64');
      await writeFile(resolve(output, name), buffer);
      const scale = themeShot ? 1.5 : 2;
      console.log(`${name} ${Math.round((clip?.width ?? 1280) * scale)}x${Math.round((clip?.height ?? 800) * scale)} ${buffer.length} bytes`);
      if (external.length) throw new Error(`External requests attempted: ${external.join(', ')}`);
    } finally { await context.close(); }
  }
} finally {
  try { await browser?.close(); } finally { stop(); }
  if (server.exitCode === null && !server.signalCode) await new Promise((done) => { server.once('exit', done); setTimeout(() => { server.kill('SIGKILL'); done(); }, 2000).unref(); });
}
