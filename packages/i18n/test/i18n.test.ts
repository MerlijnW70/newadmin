import { describe, expect, it } from "vitest";
import { DEFAULT_LOCALE, errorMessage, LOCALES, localeName, messages, negotiateLocale, t, type MessageKey } from "../src/index";
import { LOCALE_REGISTRY } from "../src/registry";

const ERROR_CODES = [
  "required",
  "invalid_email",
  "password_length",
  "invalid_length",
  "invalid_credentials",
  "rate_limited",
  "signup_disabled",
  "email_taken",
  "unavailable",
  "unknown_error",
];
const SHELL_KEYS = [
  "shell.loading",
  "shell.sign_out",
  "shell.organization",
  "shell.user",
  "shell.app_name_fallback",
] as const satisfies readonly MessageKey[];

describe("negotiateLocale", () => {
  it("defaults to Dutch", () => {
    expect(DEFAULT_LOCALE).toBe("nl");
  });

  it("picks the first supported language ignoring region and case", () => {
    expect(negotiateLocale(["fr-FR", "nl-BE"])).toBe("nl");
    expect(negotiateLocale(["EN-us"])).toBe("en");
    expect(negotiateLocale(["en", "nl"])).toBe("en");
    expect(negotiateLocale(["NL"])).toBe("nl");
  });

  it("falls back to the default locale", () => {
    expect(negotiateLocale([])).toBe("nl");
    expect(negotiateLocale(["fr-FR", "de", ""])).toBe("nl");
    expect(negotiateLocale(["us-EN"])).toBe("nl");
  });
});

describe("locale registry", () => {
  it("derives the locales from the registry", () => {
    expect(LOCALES).toEqual(Object.keys(LOCALE_REGISTRY));
    expect(LOCALES).toContain(DEFAULT_LOCALE);
    expect(new Set(LOCALES).size).toBe(LOCALES.length);
    expect(LOCALES).toEqual(["nl", "en"]);
  });

  it("gives every locale a name and a canonical Intl tag", () => {
    for (const locale of LOCALES) {
      const entry = LOCALE_REGISTRY[locale];
      expect(entry.name.trim()).not.toBe("");
      expect(localeName(locale)).toBe(entry.name);
      expect(Intl.getCanonicalLocales(entry.intl)).toEqual([entry.intl]);
    }
  });

  it("names each language in its own language", () => {
    expect(localeName("nl")).toBe("Nederlands");
    expect(localeName("en")).toBe("English");
  });

  it("maps every locale to its registered messages", () => {
    expect(Object.keys(messages)).toEqual(LOCALES);
    for (const locale of LOCALES) expect(messages[locale]).toBe(LOCALE_REGISTRY[locale].messages);
  });
});

describe("t", () => {
  it("returns the message of the locale", () => {
    expect(t("en", "auth.login.title")).toBe("Sign in");
    expect(t("nl", "auth.login.title")).toBe("Inloggen");
    expect(t("en", "field.email")).toBe(messages.en["field.email"]);
    expect(t("nl", "field.email")).toBe(messages.nl["field.email"]);
  });

  it("mentions the password length range in the hint and the error through placeholders", () => {
    for (const locale of LOCALES) {
      expect(messages[locale]["field.password.hint"]).toMatch(/\{min\}.*\{max\}/);
      expect(messages[locale]["error.password_length"]).toMatch(/\{min\}.*\{max\}/);
      expect(messages[locale]["field.password.hint"]).not.toMatch(/\d/);
      expect(messages[locale]["error.password_length"]).not.toMatch(/\d/);
    }
  });

  it("has a non-empty text for every key in every locale", () => {
    for (const locale of LOCALES) {
      for (const text of Object.values(messages[locale])) expect(text.trim()).not.toBe("");
      expect(Object.keys(messages[locale])).toEqual(Object.keys(messages.en));
    }
  });
});

describe("shell keys", () => {
  it("are present in every locale with distinct texts", () => {
    for (const locale of LOCALES) {
      const texts = SHELL_KEYS.map((key) => t(locale, key));
      for (const text of texts) expect(text.trim()).not.toBe("");
      expect(new Set(texts).size).toBe(SHELL_KEYS.length);
    }
  });

  it("are translated", () => {
    expect(t("en", "shell.sign_out")).toBe("Sign out");
    expect(t("nl", "shell.sign_out")).toBe("Uitloggen");
    expect(t("en", "documents.title")).toBe("Documents");
    expect(t("nl", "documents.title")).toBe("Documenten");
    for (const key of SHELL_KEYS) expect(t("nl", key)).not.toBe(t("en", key));
  });

  it("use a neutral app name fallback", () => {
    expect(t("en", "shell.app_name_fallback")).toBe("Admin");
    expect(t("nl", "shell.app_name_fallback")).toBe("Administratie");
  });
});

describe("errorMessage", () => {
  it("falls back to the unknown error text", () => {
    expect(errorMessage("en", "nope")).toBe(messages.en["error.unknown_error"]);
    expect(errorMessage("nl", "nope")).toBe(messages.nl["error.unknown_error"]);
    expect(errorMessage("en", "constructor")).toBe(messages.en["error.unknown_error"]);
    expect(errorMessage("en", "")).toBe(messages.en["error.unknown_error"]);
  });

  it("returns the message of the code", () => {
    expect(errorMessage("en", "rate_limited")).toBe(messages.en["error.rate_limited"]);
    expect(errorMessage("nl", "rate_limited")).toBe(messages.nl["error.rate_limited"]);
    expect(errorMessage("en", "rate_limited")).not.toBe(messages.en["error.unknown_error"]);
  });

  it("gives a real message for every error code in every locale", () => {
    for (const locale of LOCALES) {
      for (const code of ERROR_CODES) {
        const message = errorMessage(locale, code);
        expect(message.trim()).not.toBe("");
        expect(message).not.toBe(code);
        expect(message).toBe(messages[locale][`error.${code}` as MessageKey]);
      }
    }
  });

  it("uses distinct texts per code", () => {
    for (const locale of LOCALES) {
      const texts = ERROR_CODES.map((code) => errorMessage(locale, code));
      expect(new Set(texts).size).toBe(ERROR_CODES.length);
    }
  });
});

describe("documents keys", () => {
  const family = (locale: (typeof LOCALES)[number], prefix: string) =>
    Object.keys(messages[locale])
      .filter((key) => key.startsWith(prefix))
      .map((key) => key.slice(prefix.length));

  it("name exactly the kinds and statuses the backend has", () => {
    for (const locale of LOCALES) {
      expect(family(locale, "documents.kind.")).toEqual(["quote", "invoice", "credit_note"]);
      expect(family(locale, "documents.status.")).toEqual(["draft", "issued", "sent", "accepted", "declined", "imported"]);
    }
  });

  it("are translated", () => {
    expect(t("en", "documents.new_quote")).toBe("New quote");
    expect(t("nl", "documents.new_quote")).toBe("Nieuwe offerte");
    expect(t("en", "documents.new_invoice")).toBe("New invoice");
    expect(t("nl", "documents.new_invoice")).toBe("Nieuwe factuur");
    expect(t("en", "documents.draft")).toBe("Draft");
    expect(t("nl", "documents.draft")).toBe("Concept");
    expect(t("en", "documents.not_found")).toBe("This document does not exist.");
    expect(t("nl", "documents.not_found")).toBe("Dit document bestaat niet.");
  });
});
