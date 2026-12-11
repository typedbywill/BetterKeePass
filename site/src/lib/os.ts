export function detectOS(): 'windows' | 'macos' | 'android' | 'linux' | undefined {
  const nav = navigator as Navigator & { userAgentData?: { platform?: string } };
  const platform = nav.userAgentData?.platform || nav.userAgent;
  const ua = nav.userAgent;
  if (/iPhone|iPad|iPod/i.test(ua) || (/Mac/i.test(platform) && nav.maxTouchPoints > 1)) return undefined;
  if (/Android/i.test(platform + ' ' + ua)) return 'android';
  if (/Windows/i.test(platform)) return 'windows';
  if (/Mac/i.test(platform)) return 'macos';
  if (/Linux/i.test(platform)) return 'linux';
  return undefined;
}
