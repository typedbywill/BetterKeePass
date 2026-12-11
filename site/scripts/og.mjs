import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import { chromium } from 'playwright-core';
import { en } from '../src/i18n/en.ts';
import { ptBr } from '../src/i18n/pt-br.ts';

const file = (path) => fileURLToPath(new URL(path, import.meta.url));
const data = async (path, type) => `data:${type};base64,${(await readFile(file(path))).toString('base64')}`;
const font = await data('../node_modules/@fontsource-variable/geist/files/geist-latin-wght-normal.woff2', 'font/woff2');
const logo = await data('../public/brand-icon.svg', 'image/svg+xml');
const browser = await chromium.launch(process.env.CHROME_PATH ? { executablePath: process.env.CHROME_PATH } : { channel: 'chrome' });
try {
  for (const [locale, copy] of [['en', en], ['pt-br', ptBr]]) {
    const shot = await data(`../src/assets/shots/hero-${locale}-dark.webp`, 'image/webp');
    const page = await browser.newPage({ viewport: { width: 1200, height: 630 }, deviceScaleFactor: 1 });
    try {
      await page.route('**/*', (route) => route.abort());
      await page.setContent(`<style>
        @font-face { font-family: Geist; src: url('${font}') format('woff2'); font-weight: 100 900; }
        * { box-sizing: border-box; }
        body { margin: 0; background: #202428; color: #f2f3f0; font-family: Geist, sans-serif; }
        .brand { position: absolute; top: 64px; left: 64px; display: flex; align-items: center; gap: 16px; font-size: 28px; font-weight: 600; }
        .brand img { width: 40px; height: 40px; }
        h1 { position: absolute; top: 180px; left: 64px; width: 560px; margin: 0; font-size: 64px; line-height: 1.05; letter-spacing: -0.03em; font-weight: 600; text-wrap: balance; }
        .shot { position: absolute; left: 664px; top: 185px; width: 800px; border-radius: 10px 0 0 0; }
      </style><div class="brand"><img src="${logo}" alt=""><span></span></div><h1></h1><img class="shot" src="${shot}" alt="">`);
      await page.locator('.brand span').evaluate((element, text) => { element.textContent = text; }, copy.nav.root);
      await page.locator('h1').evaluate((element, text) => { element.textContent = text; }, copy.hero.title);
      await page.evaluate(() => document.fonts.ready);
      await page.screenshot({ path: file(`../public/og-${locale}.png`) });
    } finally { await page.close(); }
  }
} finally { await browser.close(); }
