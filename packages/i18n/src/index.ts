import { LOCALES, type Locale } from "./locale";
import type { MessageKey, Messages } from "./messages/en";
import { LOCALE_REGISTRY } from "./registry";

export { formatDate, formatDecimal, formatMoney, formatNumber } from "./format";
export { DEFAULT_LOCALE, LOCALES, negotiateLocale, type Locale } from "./locale";
export type { MessageKey } from "./messages/en";

export type MessageValues = Readonly<Record<string, string | number>>;

const PLACEHOLDER = /\{(\w+)\}/g;

export const messages = Object.fromEntries(
  LOCALES.map((locale) => [locale, LOCALE_REGISTRY[locale].messages]),
) as Record<Locale, Messages>;

function isMessageKey(key: string): key is MessageKey {
  return Object.hasOwn(messages.en, key);
}

export function interpolate(text: string, values: MessageValues = {}): string {
  return text.replace(PLACEHOLDER, (placeholder, name: string) => {
    const value = Object.hasOwn(values, name) ? values[name] : undefined;
    return value === undefined ? placeholder : String(value);
  });
}

export function placeholders(text: string): string[] {
  return [...new Set([...text.matchAll(PLACEHOLDER)].map((match) => match[1] ?? ""))].sort();
}

export function t(locale: Locale, key: MessageKey, values?: MessageValues): string {
  return interpolate(messages[locale][key], values);
}

export function errorMessage(locale: Locale, code: string, values?: MessageValues): string {
  const key = `error.${code}`;
  return t(locale, isMessageKey(key) ? key : "error.unknown_error", values);
}

export function localeName(locale: Locale): string {
  return LOCALE_REGISTRY[locale].name;
}
