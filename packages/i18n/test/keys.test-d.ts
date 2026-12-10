import { describe, expectTypeOf, it } from "vitest";
import { errorMessage, messages, negotiateLocale, t, type Locale, type MessageKey } from "../src/index";

describe("message keys", () => {
  it("gives Dutch exactly the keys of English", () => {
    expectTypeOf<keyof typeof messages.nl>().toEqualTypeOf<keyof typeof messages.en>();
    expectTypeOf<keyof typeof messages.en>().toEqualTypeOf<MessageKey>();
    expectTypeOf<keyof typeof messages>().toEqualTypeOf<Locale>();
  });

  it("rejects a Dutch set with a missing or an extra key", () => {
    const { "auth.login.title": _title, ...missing } = messages.en;
    // @ts-expect-error
    const withoutTitle: typeof messages.nl = missing;
    // @ts-expect-error
    const withExtra: typeof messages.nl = { ...messages.en, "auth.login.extra": "extra" };
    expectTypeOf(withoutTitle).toEqualTypeOf(withExtra);
  });

  it("only accepts known keys and locales", () => {
    // @ts-expect-error
    t("en", "does.not.exist");
    // @ts-expect-error
    t("de", "auth.login.title");
    expectTypeOf(t).returns.toEqualTypeOf<string>();
    expectTypeOf(errorMessage).parameter(1).toEqualTypeOf<string>();
    expectTypeOf(negotiateLocale).returns.toEqualTypeOf<Locale>();
    expectTypeOf(negotiateLocale).parameter(0).toEqualTypeOf<readonly string[]>();
  });
});
