import type { Locale } from "./locale";
import { en, type MessageKey, type Messages } from "./messages/en";
import { nl } from "./messages/nl";

export { DEFAULT_LOCALE, negotiateLocale, type Locale } from "./locale";
export type { MessageKey } from "./messages/en";

export const messages = { en, nl } satisfies Record<Locale, Messages>;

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
