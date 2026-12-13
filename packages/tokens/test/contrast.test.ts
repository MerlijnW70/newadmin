import { describe, expect, it } from "vitest";
import { contrastRatio, relativeLuminance } from "../src/contrast";
import { tokens, type ColorToken } from "../src/index";

const TEXT_PAIRS: ReadonlyArray<readonly [ColorToken, ColorToken]> = [
  ["text", "surface"],
  ["text", "surface-raised"],
  ["text", "surface-sunken"],
  ["text-muted", "surface"],
  ["text-muted", "surface-raised"],
  ["accent-contrast", "accent"],
  ["accent-contrast", "accent-hover"],
  ["danger-contrast", "danger"],
  ["success-contrast", "success"],
  ["warning-contrast", "warning"],
  ["text-inverse", "text"],
  ["danger", "surface-sunken"],
  ["danger", "surface-raised"],
  ["accent", "surface-raised"],
  ["discount", "surface-raised"],
  ["discount", "discount-surface"],
  ["optional", "optional-surface"],
  ["selected", "selected-surface"],
  ["selected-contrast", "selected"],
];
const NON_TEXT_PAIRS: ReadonlyArray<readonly [ColorToken, ColorToken]> = [
  ["border-strong", "surface-raised"],
  ["border-strong", "surface"],
  ["focus", "surface-raised"],
  ["focus", "surface"],
  ["danger", "surface-raised"],
  ["danger", "surface"],
  ["selected", "surface-raised"],
  ["discount", "surface-raised"],
];
const THEMES = ["light", "dark"] as const;

describe("relativeLuminance", () => {
  it("weights the channels per WCAG", () => {
    expect(relativeLuminance("#ffffff")).toBeCloseTo(1, 10);
    expect(relativeLuminance("#000000")).toBe(0);
    expect(relativeLuminance("#ff0000")).toBeCloseTo(0.2126, 10);
    expect(relativeLuminance("#00ff00")).toBeCloseTo(0.7152, 10);
    expect(relativeLuminance("#0000ff")).toBeCloseTo(0.0722, 10);
  });

  it("uses the linear segment up to the 0.03928 threshold", () => {
    expect(relativeLuminance("#0a0a0a")).toBeCloseTo(10 / 255 / 12.92, 10);
    expect(relativeLuminance("#0b0b0b")).toBeCloseTo((11 / 255 + 0.055) / 1.055, 0);
    expect(relativeLuminance("#0b0b0b")).toBeCloseTo(((11 / 255 + 0.055) / 1.055) ** 2.4, 10);
  });

  it("decodes mid-range channels with the gamma curve", () => {
    expect(relativeLuminance("#777777")).toBeCloseTo(0.18447, 5);
    expect(relativeLuminance("#800000")).toBeCloseTo(0.2126 * 0.21586, 5);
  });
});

describe("contrastRatio", () => {
  it("matches known WCAG reference values", () => {
    expect(contrastRatio("#000000", "#ffffff")).toBeCloseTo(21, 2);
    expect(contrastRatio("#ffffff", "#ffffff")).toBeCloseTo(1, 2);
    expect(contrastRatio("#777777", "#ffffff")).toBeCloseTo(4.48, 2);
  });

  it("does not depend on argument order", () => {
    expect(contrastRatio("#ffffff", "#777777")).toBe(contrastRatio("#777777", "#ffffff"));
    expect(contrastRatio("#ffffff", "#000000")).toBeCloseTo(21, 2);
  });
});

describe.each(THEMES)("%s theme contrast", (theme) => {
  const colors = tokens.color[theme];

  it.each(TEXT_PAIRS)("%s on %s reaches AA 4.5:1", (foreground, background) => {
    expect(contrastRatio(colors[foreground], colors[background])).toBeGreaterThanOrEqual(4.5);
  });

  it.each(NON_TEXT_PAIRS)("%s on %s reaches 3:1 for non-text UI", (foreground, background) => {
    expect(contrastRatio(colors[foreground], colors[background])).toBeGreaterThanOrEqual(3);
  });
});
