import { en, type Messages } from "./messages/en";
import { nl } from "./messages/nl";

export interface LocaleEntry {
  readonly messages: Messages;
  readonly name: string;
  readonly intl: string;
}

export const LOCALE_REGISTRY = {
  nl: { messages: nl, name: "Nederlands", intl: "nl-NL" },
  en: { messages: en, name: "English", intl: "en-GB" },
} satisfies Record<string, LocaleEntry>;
