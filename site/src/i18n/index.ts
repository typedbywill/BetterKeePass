import { en } from './en';
import { ptBr } from './pt-br';

export const locales = ['en', 'pt-br'] as const;
export type Locale = (typeof locales)[number];
export const getCopy = (locale: Locale) => locale === 'en' ? en : ptBr;
export const localePath = (locale: Locale) => `${import.meta.env.BASE_URL}${locale === 'pt-br' ? 'pt-br/' : ''}`;
export const sectionPath = (locale: Locale, section: string) => `${localePath(locale)}#${section}`;
export function format(text: string, vars: Record<string, string | number>): string {
  return text.replace(/\{([^{}]+)\}/g, (_, key: string) => {
    if (!Object.hasOwn(vars, key)) throw new Error(`Missing variable: ${key}`);
    return String(vars[key]);
  });
}
