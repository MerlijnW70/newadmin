import { describe, expect, it } from "vitest";
import { errorMessage, interpolate, messages, placeholders, t, type MessageKey } from "../src/index";

const KEYS = Object.keys(messages.en) as MessageKey[];

describe("interpolation", () => {
  it("fills both limit placeholders in Dutch and English", () => {
    expect(t("nl", "error.password_length", { min: 12, max: 128 })).toBe("Het wachtwoord moet 12 tot 128 tekens lang zijn.");
    expect(t("en", "field.password.hint", { min: 12, max: 128 })).toBe("Use 12 to 128 characters.");
    expect(errorMessage("en", "password_length", { min: 8, max: 64 })).toBe("The password must be 8 to 64 characters long.");
  });

  it("leaves a placeholder without a value visible", () => {
    expect(t("nl", "field.password.hint", { min: 12 })).toBe("Gebruik 12 tot {max} tekens.");
    expect(t("en", "field.password.hint")).toBe("Use {min} to {max} characters.");
    expect(errorMessage("nl", "password_length")).toBe("Het wachtwoord moet {min} tot {max} tekens lang zijn.");
    expect(t("en", "field.password.hint", { min: 12 })).not.toContain("undefined");
  });

  it("replaces every occurrence and ignores names that are not own values", () => {
    expect(interpolate("{a} and {a} or {b}", { a: "x", b: 0 })).toBe("x and x or 0");
    expect(interpolate("{toString} {constructor}", {})).toBe("{toString} {constructor}");
    expect(interpolate("{ a } {a-b} {}", { a: 1 })).toBe("{ a } {a-b} {}");
    expect(interpolate("plain text", { a: 1 })).toBe("plain text");
  });

  it("lists the sorted distinct placeholders of a text", () => {
    expect(placeholders("{max} then {min} and {max}")).toEqual(["max", "min"]);
    expect(placeholders("no placeholders")).toEqual([]);
  });

  it("uses the same placeholders in English and Dutch for every key", () => {
    const differing = KEYS.filter((key) => placeholders(messages.en[key]).join() !== placeholders(messages.nl[key]).join());
    expect(differing).toEqual([]);
    expect(placeholders(messages.en["error.password_length"])).toEqual(["max", "min"]);
  });
});
