import { readFile } from 'node:fs/promises';

export interface Download { label: string; name: string; url: string; size: number }
export type Downloads = Record<'linux' | 'windows' | 'macos' | 'android' | 'extension' | 'cli', Download[]>;
export interface Release { version: string; url: string; checksumsUrl?: string; downloads: Downloads }
interface Asset { name: string; browser_download_url: string; size: number }
const prefix = 'https://github.com/typedbywill/BetterKeePass/releases/download/';
const specs: { group: keyof Downloads; label: string; pattern: RegExp }[] = [
  { group: 'linux', label: 'AppImage', pattern: /\.AppImage$/i },
  { group: 'linux', label: '.deb', pattern: /\.deb$/i },
  { group: 'linux', label: '.rpm', pattern: /\.rpm$/i },
  { group: 'windows', label: 'Setup .exe', pattern: /-setup\.exe$/i },
  { group: 'windows', label: '.msi', pattern: /\.msi$/i },
  { group: 'macos', label: '.dmg', pattern: /\.dmg$/i },
  { group: 'android', label: '.apk', pattern: /\.apk$/i },
  { group: 'extension', label: 'Chrome', pattern: /extension.*chrome\.zip$/i },
  { group: 'extension', label: 'Firefox', pattern: /extension.*firefox\.zip$/i },
  { group: 'cli', label: 'Linux', pattern: /^bkp-cli-.*linux.*\.tar\.gz$/i },
  { group: 'cli', label: 'Windows', pattern: /^bkp-cli-.*windows.*\.zip$/i },
  { group: 'cli', label: 'macOS arm64', pattern: /^bkp-cli-.*(?:aarch64|arm64).*apple-darwin.*\.tar\.gz$/i },
  { group: 'cli', label: 'macOS x64', pattern: /^bkp-cli-.*(?:x86_64|x64).*apple-darwin.*\.tar\.gz$/i },
];
export function parseRelease(json: unknown, { allowIncomplete = false }: { allowIncomplete?: boolean } = {}): Release {
  if (!json || typeof json !== 'object') throw new Error('Invalid release');
  const data = json as { draft?: boolean; tag_name?: unknown; html_url?: unknown; assets?: unknown };
  if (data.draft) throw new Error('Draft release');
  if (typeof data.tag_name !== 'string' || typeof data.html_url !== 'string' || !Array.isArray(data.assets)) throw new Error('Invalid release');
  const assets = data.assets.filter((asset): asset is Asset => asset && typeof asset.name === 'string' && typeof asset.browser_download_url === 'string' && typeof asset.size === 'number' && !/unsigned/i.test(asset.name) && asset.browser_download_url.startsWith(prefix));
  const downloads: Downloads = { linux: [], windows: [], macos: [], android: [], extension: [], cli: [] };
  const missing: string[] = [];
  for (const spec of specs) {
    const asset = assets.find(item => spec.pattern.test(item.name));
    if (asset) downloads[spec.group].push({ label: spec.label, name: asset.name, url: asset.browser_download_url, size: asset.size });
    else missing.push(`${spec.group} ${spec.label}`);
  }
  const checksums = assets.find(asset => asset.name === 'SHA256SUMS');
  if (!checksums) missing.push('SHA256SUMS');
  if (missing.length && !allowIncomplete) throw new Error(`Missing release files: ${missing.join(', ')}`);
  return { version: data.tag_name.replace(/^v/, ''), url: data.html_url, checksumsUrl: checksums?.browser_download_url, downloads };
}
let releasePromise: Promise<Release> | undefined;
export function loadRelease(): Promise<Release> {
  return releasePromise ??= (async () => {
    try {
      let json: unknown;
      if (process.env.RELEASE_FIXTURE) json = JSON.parse(await readFile(process.env.RELEASE_FIXTURE, 'utf8'));
      else {
        const headers: Record<string, string> = { Accept: 'application/vnd.github+json' };
        if (process.env.GITHUB_TOKEN) headers.Authorization = `Bearer ${process.env.GITHUB_TOKEN}`;
        const response = await fetch('https://api.github.com/repos/typedbywill/BetterKeePass/releases/latest', { headers, signal: AbortSignal.timeout(15000) });
        if (!response.ok) throw new Error(`GitHub returned HTTP ${response.status}`);
        json = await response.json();
      }
      return parseRelease(json, { allowIncomplete: process.env.ALLOW_INCOMPLETE_RELEASE === '1' });
    } catch (error) { throw new Error(`Could not load release: ${error instanceof Error ? error.message : String(error)}`); }
  })();
}
