import { describe, expect, it } from 'vitest';
import complete from './__fixtures__/release-complete.json';
import old from './__fixtures__/release-v0.1.0.json';
import { parseRelease } from './release';

describe('parseRelease', () => {
  it('reports all missing files in the older release', () => {
    expect(() => parseRelease(old)).toThrow(/android \.apk.*extension Chrome.*extension Firefox/);
    expect(parseRelease(old, { allowIncomplete: true }).downloads.android).toEqual([]);
  });
  it('parses every required file in the complete release', () => {
    const release = parseRelease(complete);
    expect(release.version).toBe('0.2.0');
    expect(Object.values(release.downloads).map(files => files.length)).toEqual([3, 2, 1, 1, 2, 4]);
    expect(release.checksumsUrl).toContain('/SHA256SUMS');
  });
  it('rejects drafts', () => expect(() => parseRelease({ ...complete, draft: true })).toThrow(/draft/i));
  it('excludes unsigned files', () => {
    const assets = complete.assets.map(a => a.name.endsWith('.apk') ? { ...a, name: 'unsigned.apk' } : a);
    expect(() => parseRelease({ ...complete, assets })).toThrow(/apk/i);
  });
  it('excludes foreign asset URLs', () => {
    const assets = complete.assets.map(a => a.name.endsWith('.apk') ? { ...a, browser_download_url: 'https://example.com/file.apk' } : a);
    expect(() => parseRelease({ ...complete, assets })).toThrow(/apk/i);
  });
});
