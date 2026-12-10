import { LOCALE_REGISTRY } from "./registry";

export type Locale = keyof typeof LOCALE_REGISTRY;

export const LOCALES: readonly Locale[] = Object.keys(LOCALE_REGISTRY) as Locale[];

export const DEFAULT_LOCALE: Locale = "nl";

function isLocale(language: string): language is Locale {
  return LOCALES.some((locale) => locale === language);
}

export function negotiateLocale(preferred: readonly string[]): Locale {
  for (const tag of preferred) {
    const language = tag.split("-")[0]?.toLowerCase() ?? "";
    if (isLocale(language)) return language;
  }
  return DEFAULT_LOCALE;
}
