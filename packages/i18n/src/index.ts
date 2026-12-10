import { LOCALES, type Locale } from "./locale";
import type { MessageKey, Messages } from "./messages/en";
import { LOCALE_REGISTRY } from "./registry";

export { formatDate, formatDecimal, formatMoney, formatNumber } from "./format";
export { DEFAULT_LOCALE, LOCALES, negotiateLocale, type Locale } from "./locale";
export type { MessageKey } from "./messages/en";

export const messages = Object.fromEntries(
  LOCALES.map((locale) => [locale, LOCALE_REGISTRY[locale].messages]),
) as Record<Locale, Messages>;

function isMessageKey(key: string): key is MessageKey {
  return Object.hasOwn(messages.en, key);
}

export function t(locale: Locale, key: MessageKey): string {
  return messages[locale][key];
}

export function errorMessage(locale: Locale, code: string): string {
  const key = `error.${code}`;
  return t(locale, isMessageKey(key) ? key : "error.unknown_error");
}

export function localeName(locale: Locale): string {
  return LOCALE_REGISTRY[locale].name;
}
