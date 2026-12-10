export type Locale = "nl" | "en";

export const DEFAULT_LOCALE: Locale = "nl";

const SUPPORTED: readonly Locale[] = ["nl", "en"];

function isLocale(language: string): language is Locale {
  return SUPPORTED.some((locale) => locale === language);
}

export function negotiateLocale(preferred: readonly string[]): Locale {
  for (const tag of preferred) {
    const language = tag.split("-")[0]?.toLowerCase() ?? "";
    if (isLocale(language)) return language;
  }
  return DEFAULT_LOCALE;
}
