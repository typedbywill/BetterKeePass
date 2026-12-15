/** Texto curto do tipo "há 5 min" a partir de segundos Unix, no idioma indicado. */
export function relativeTime(unixSeconds: number, locale: string, nowMs: number = Date.now()): string {
  const diffSec = Math.round(unixSeconds - nowMs / 1000);
  const abs = Math.abs(diffSec);
  const rtf = new Intl.RelativeTimeFormat(locale, { numeric: 'auto' });
  if (abs < 45) return rtf.format(0, 'second');
  if (abs < 45 * 60) return rtf.format(Math.round(diffSec / 60), 'minute');
  if (abs < 22 * 3600) return rtf.format(Math.round(diffSec / 3600), 'hour');
  return rtf.format(Math.round(diffSec / 86400), 'day');
}

/** Há mais de `days` dias sem sincronizar? */
export function isStale(unixSeconds: number, days: number, nowMs: number = Date.now()): boolean {
  return nowMs / 1000 - unixSeconds > days * 86400;
}
