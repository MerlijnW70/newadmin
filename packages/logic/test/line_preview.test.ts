import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import {
  centsOf,
  centsText,
  divideRounded,
  isZeroText,
  normalizeDecimal,
  packageUnitPrice,
  parseScaled,
  plainText,
  previewLine,
  previewTotals,
  savingPercent,
  serverTotals,
  unitTierOptions,
  type LinePreviewInput,
  type TotalsLine,
} from "../src/line_preview";
import {
  defaultTiers,
  discountChange,
  draftOf,
  emptyDraft,
  inputOf,
  nextTier,
  tierModeChange,
  UNITS,
  VAT_CHOICES,
  type LinesDocument,
} from "../src/document_lines";

interface ServerTier {
  from_quantity: string;
  unit_price: string;
}

interface ExampleLine {
  quantity: string;
  unit_price: string;
  vat: { category: string; basis_points: number };
  kind: "item" | "discount";
  optional: boolean;
  tier_mode: "unit" | "package";
  tiers: ServerTier[];
}

interface Example {
  name: string;
  kind: "quote" | "invoice";
  discount_basis_points: number | null;
  lines: ExampleLine[];
  expected: {
    lines: { net: string; effective_unit_price: string; next_tier: ServerTier | null }[];
    totals: {
      lines_net: string;
      allowance_total: string;
      tax_exclusive: string;
      vat_total: string;
      payable: string;
      breakdown: { category: string; basis_points: number; lines_net: string; allowance: string; taxable: string; tax: string }[];
    };
    optional_lines_net: string;
  };
}

const FILE = join(import.meta.dirname, "..", "..", "..", "contract", "examples", "line-amounts.json");
const CASES: Example[] = JSON.parse(readFileSync(FILE, "utf8")).cases;

function toLine(line: ExampleLine, index: number): TotalsLine {
  return {
    id: `line-${index}`,
    kind: line.kind,
    quantity: line.quantity,
    unitPrice: line.unit_price,
    tierMode: line.tier_mode,
    tiers: line.tiers.map((tier) => ({ fromQuantity: tier.from_quantity, unitPrice: tier.unit_price })),
    optional: line.optional,
    vat: { category: line.vat.category, basisPoints: line.vat.basis_points },
  };
}

function line(overrides: Partial<LinePreviewInput> = {}): LinePreviewInput {
  return { kind: "item", quantity: "1", unitPrice: "10", tierMode: "unit", tiers: [], ...overrides };
}

const PACKAGES = [
  { fromQuantity: "500", unitPrice: "95.00" },
  { fromQuantity: "1000", unitPrice: "135.00" },
  { fromQuantity: "2500", unitPrice: "195.00" },
];

describe("shared examples", () => {
  it("has at least 20 cases", () => {
    expect(CASES.length).toBeGreaterThanOrEqual(20);
  });

  it.each(CASES.map((example) => [example.name, example] as const))("%s matches the server", (_, example) => {
    const lines = example.lines.map(toLine);
    const previews = lines.map((entry) => previewLine(entry));
    expect(
      previews.map((preview) => ({
        net: preview.net,
        effective_unit_price: preview.effectiveUnitPrice,
        next_tier:
          preview.nextTier === undefined
            ? null
            : { from_quantity: preview.nextTier.fromQuantity, unit_price: preview.nextTier.unitPrice },
      })),
    ).toEqual(example.expected.lines);
    for (const preview of previews) expect(preview.errors).toEqual({});
    const totals = previewTotals(lines, {
      docKind: example.kind,
      documentDiscount: example.discount_basis_points,
      included: new Set(),
    });
    const { totals: expected } = example.expected;
    expect(totals.linesNet).toBe(expected.lines_net);
    expect(totals.allowance).toBe(expected.allowance_total);
    expect(totals.subtotal).toBe(expected.tax_exclusive);
    expect(totals.vatTotal).toBe(expected.vat_total);
    expect(totals.total).toBe(expected.payable);
    expect(totals.optionalNet).toBe(example.expected.optional_lines_net);
    expect(
      totals.vat?.map((group) => ({
        category: group.category,
        basis_points: group.basisPoints,
        lines_net: group.linesNet,
        allowance: group.allowance,
        taxable: group.taxable,
        tax: group.tax,
      })),
    ).toEqual(expected.breakdown);
  });
});

describe("previewLine", () => {
  it("applies the unit tier and names the next one", () => {
    const tiers = [
      { fromQuantity: "100", unitPrice: "0.90" },
      { fromQuantity: "1000", unitPrice: "0.75" },
    ];
    const preview = previewLine(line({ quantity: "250", unitPrice: "1.00", tiers }));
    expect(preview).toEqual({
      net: "225.00",
      effectiveUnitPrice: "0.9",
      appliedTier: { index: 0, fromQuantity: "100", unitPrice: "0.9" },
      nextTier: { index: 1, fromQuantity: "1000", unitPrice: "0.75" },
      errors: {},
    });
    expect(previewLine(line({ quantity: "-1000", unitPrice: "1.00", tiers })).appliedTier?.index).toBe(1);
    expect(previewLine(line({ quantity: "99", unitPrice: "1.00", tiers })).appliedTier).toBeUndefined();
  });

  it("picks the package of the quantity", () => {
    const preview = previewLine(line({ quantity: "2500", tierMode: "package", tiers: PACKAGES }));
    expect(preview).toEqual({
      net: "195.00",
      effectiveUnitPrice: "0.078",
      appliedTier: { index: 2, fromQuantity: "2500", unitPrice: "195" },
      nextTier: undefined,
      errors: {},
    });
    const credit = previewLine(line({ quantity: "-500", tierMode: "package", tiers: PACKAGES }));
    expect(credit.net).toBe("-95.00");
    expect(credit.effectiveUnitPrice).toBe("0.19");
    expect(credit.nextTier?.fromQuantity).toBe("1000");
  });

  it("accepts a decimal comma and a minus sign as typed", () => {
    expect(previewLine(line({ quantity: " 2,5 ", unitPrice: "1,25" })).net).toBe("3.13");
    expect(previewLine(line({ kind: "discount", unitPrice: "−10" })).net).toBe("-10.00");
  });

  it("gives undefined amounts and codes for invalid input, never NaN", () => {
    const invalid = (input: LinePreviewInput, errors: Record<string, string>) => {
      const preview = previewLine(input);
      expect(preview.net).toBeUndefined();
      expect(preview.effectiveUnitPrice).toBeUndefined();
      expect(preview.appliedTier).toBeUndefined();
      expect(preview.nextTier).toBeUndefined();
      expect(preview.errors).toEqual(errors);
    };
    invalid(line({ quantity: "" }), { quantity: "invalid_quantity" });
    invalid(line({ quantity: "abc" }), { quantity: "invalid_quantity" });
    invalid(line({ quantity: "1.00001" }), { quantity: "invalid_quantity" });
    invalid(line({ quantity: "1000000001" }), { quantity: "invalid_quantity" });
    invalid(line({ quantity: "1.000.000" }), { quantity: "invalid_quantity" });
    invalid(line({ unitPrice: "1e3" }), { unit_price: "invalid_price" });
    invalid(line({ unitPrice: "10000000000.0001" }), { unit_price: "invalid_price" });
    invalid(line({ kind: "discount", unitPrice: "5" }), { unit_price: "discount_must_be_negative" });
    invalid(line({ kind: "discount", unitPrice: "0" }), { unit_price: "discount_must_be_negative" });
    invalid(line({ kind: "discount", unitPrice: "-5", tiers: PACKAGES }), { tiers: "tiers_not_allowed" });
    invalid(line({ tiers: Array.from({ length: 21 }, (_, index) => ({ fromQuantity: `${index + 1}`, unitPrice: "1" })) }), {
      tiers: "too_many_tiers",
    });
    invalid(line({ tiers: [{ fromQuantity: "0", unitPrice: "x" }] }), {
      "tiers[0].from_quantity": "invalid_quantity",
      "tiers[0].unit_price": "invalid_price",
    });
    invalid(line({ tiers: [PACKAGES[1] ?? PACKAGES[0]!, PACKAGES[0]!] }), { tiers: "tiers_not_ascending" });
    invalid(line({ tiers: [PACKAGES[0]!, PACKAGES[0]!] }), { tiers: "tiers_not_ascending" });
    invalid(line({ tierMode: "package" }), { tiers: "package_needs_tiers" });
    invalid(line({ quantity: "750", tierMode: "package", tiers: PACKAGES }), { quantity: "package_quantity_not_a_tier" });
    invalid(line({ quantity: "x", tierMode: "package", tiers: PACKAGES }), { quantity: "invalid_quantity" });
  });

  it("keeps exactly 20 tiers", () => {
    const tiers = Array.from({ length: 20 }, (_, index) => ({ fromQuantity: `${index + 1}`, unitPrice: "1" }));
    expect(previewLine(line({ quantity: "20", tiers })).appliedTier?.index).toBe(19);
  });
});

describe("decimal helpers", () => {
  it("normalizes typed decimals", () => {
    expect(normalizeDecimal(" 12,50 ")).toBe("12.50");
    expect(normalizeDecimal("1.234,5")).toBe("1.234,5");
    expect(normalizeDecimal("−3")).toBe("-3");
  });

  it("parses with four decimals at most and a maximum", () => {
    expect(parseScaled("1.5", 100_000n)).toBe(15_000n);
    expect(parseScaled("-0.0001", 100_000n)).toBe(-1n);
    expect(parseScaled("2.50000", 100_000n)).toBe(25_000n);
    expect(parseScaled("10", 100_000n)).toBe(100_000n);
    expect(parseScaled("10.0001", 100_000n)).toBeUndefined();
    expect(parseScaled("-", 100_000n)).toBeUndefined();
    expect(parseScaled(".5", 100_000n)).toBeUndefined();
  });

  it("recognises a zero in the editor notation", () => {
    expect(["0", "0.00", "0,00", "-0", " 0 ", " -0,000 "].map(isZeroText)).toEqual([true, true, true, true, true, true]);
    expect(["", " ", "x", "0.0001", "-0,5", "1", "0..0", ".0"].map(isZeroText)).toEqual([false, false, false, false, false, false, false, false]);
  });

  it("rounds half away from zero", () => {
    expect(divideRounded(5n, 10n)).toBe(1n);
    expect(divideRounded(4n, 10n)).toBe(0n);
    expect(divideRounded(-5n, 10n)).toBe(-1n);
    expect(divideRounded(-4n, 10n)).toBe(0n);
    expect(divideRounded(15n, 10n)).toBe(2n);
  });

  it("writes cents and plain decimals", () => {
    expect(centsText(5n)).toBe("0.05");
    expect(centsText(-5n)).toBe("-0.05");
    expect(centsText(999_999_999_999n)).toBe("9999999999.99");
    expect(plainText(15_000n)).toBe("1.5");
    expect(plainText(10_000n)).toBe("1");
    expect(plainText(0n)).toBe("0");
    expect(plainText(-780n)).toBe("-0.078");
    expect(centsOf("12.34")).toBe(1234n);
    expect(centsOf("-0.10")).toBe(-10n);
    expect(centsOf(undefined)).toBeUndefined();
    expect(centsOf("x")).toBeUndefined();
  });
});

const VAT21 = { category: "S", basisPoints: 2100 };

function totalsLine(id: string, overrides: Partial<TotalsLine> = {}): TotalsLine {
  return { id, optional: false, vat: VAT21, ...line(), ...overrides };
}

describe("previewTotals", () => {
  const lines = [totalsLine("a", { unitPrice: "100" }), totalsLine("b", { unitPrice: "150.00", optional: true })];

  it("leaves optional lines out unless the client view includes them on a quote", () => {
    const base = { docKind: "quote" as const, documentDiscount: null };
    const out = previewTotals(lines, { ...base, included: new Set() });
    expect(out).toMatchObject({ subtotal: "100.00", total: "121.00", optionalCount: 1, optionalNet: "150.00" });
    const kept = previewTotals(lines, { ...base, included: new Set(["b"]) });
    expect(kept).toMatchObject({ subtotal: "250.00", vatTotal: "52.50", total: "302.50", optionalCount: 0, optionalNet: "0.00" });
    const invoice = previewTotals(lines, { docKind: "invoice", documentDiscount: undefined, included: new Set(["b"]) });
    expect(invoice).toMatchObject({ subtotal: "100.00", optionalCount: 1 });
  });

  it("reports discount lines and the document discount as one discount", () => {
    const withDiscount = [...lines, totalsLine("c", { kind: "discount", unitPrice: "-10" })];
    const totals = previewTotals(withDiscount, { docKind: "quote", documentDiscount: 1000, included: new Set() });
    expect(totals).toMatchObject({ linesNet: "90.00", allowance: "9.00", discount: "-19.00", subtotal: "81.00", total: "98.01" });
    const none = previewTotals(lines, { docKind: "quote", documentDiscount: 0, included: new Set() });
    expect(none.discount).toBe("0.00");
  });

  it("gives undefined amounts when a counted line is invalid", () => {
    const broken = [...lines, totalsLine("c", { quantity: "x" })];
    const totals = previewTotals(broken, { docKind: "quote", documentDiscount: null, included: new Set() });
    expect(totals).toEqual({
      linesNet: undefined,
      allowance: undefined,
      discount: undefined,
      subtotal: undefined,
      vat: undefined,
      vatTotal: undefined,
      total: undefined,
      optionalCount: 1,
      optionalNet: "150.00",
    });
    const optionalBroken = [totalsLine("a"), totalsLine("b", { optional: true, unitPrice: "x" })];
    expect(previewTotals(optionalBroken, { docKind: "quote", documentDiscount: null, included: new Set() }).optionalNet).toBeUndefined();
    for (const documentDiscount of [10_001, -1, 1.5]) {
      expect(previewTotals(lines, { docKind: "quote", documentDiscount, included: new Set() }).total).toBeUndefined();
    }
    expect(previewTotals(lines, { docKind: "quote", documentDiscount: 10_000, included: new Set() }).total).toBe("0.00");
  });

  it("orders VAT groups by category and then by descending rate", () => {
    const mixed = [
      totalsLine("z", { vat: { category: "Z", basisPoints: 0 } }),
      totalsLine("a", { vat: { category: "S", basisPoints: 900 } }),
      totalsLine("b", { vat: VAT21 }),
      totalsLine("c", { vat: { category: "AE", basisPoints: 0 } }),
    ];
    const totals = previewTotals(mixed, { docKind: "invoice", documentDiscount: null, included: new Set() });
    expect(totals.vat?.map((group) => `${group.category}${group.basisPoints}`)).toEqual(["AE0", "S2100", "S900", "Z0"]);
  });
});

describe("serverTotals", () => {
  it("maps the saved totals of the server", () => {
    const saved = (id: string, net: string, kind: string, optional: boolean) => ({
      id,
      position: 1,
      description: "Item",
      quantity: "1",
      unit: "piece" as const,
      unit_price: net,
      vat: { category: "S", basis_points: 2100 },
      net,
      kind,
      optional,
      tiers: [],
      effective_unit_price: net,
      tier_mode: "unit" as const,
    });
    const document = {
      lines: [saved("a", "100.00", "item", false), saved("b", "-10.00", "discount", false), saved("c", "-5.00", "discount", true)],
      totals: {
        lines_net: "90.00",
        allowance_total: "4.50",
        tax_exclusive: "85.50",
        vat_total: "17.96",
        payable: "103.46",
        breakdown: [{ category: "S", basis_points: 2100, lines_net: "90.00", allowance: "4.50", taxable: "85.50", tax: "17.96" }],
      },
      optional_lines_net: "-5.00",
    } as unknown as LinesDocument;
    expect(serverTotals(document)).toEqual({
      linesNet: "90.00",
      allowance: "4.50",
      discount: "-14.50",
      subtotal: "85.50",
      vat: [{ category: "S", basisPoints: 2100, linesNet: "90.00", allowance: "4.50", taxable: "85.50", tax: "17.96" }],
      vatTotal: "17.96",
      total: "103.46",
      optionalCount: 1,
      optionalNet: "-5.00",
    });
    expect(draftOf(document.lines[1]!).kind).toBe("discount");
  });
});

describe("draft helpers", () => {
  const base = emptyDraft(3);

  it("starts a new line as one piece at 21% without text", () => {
    expect(base).toEqual({
      key: "new",
      id: undefined,
      position: 3,
      description: "",
      quantity: "1",
      unit: "piece",
      unitPrice: "0",
      vat: { category: "S", basisPoints: 2100 },
      kind: "item",
      optional: false,
      tierMode: "unit",
      tiers: [],
      details: "",
      periodStart: "",
      periodEnd: "",
      periodLabel: "",
    });
    expect(UNITS).toHaveLength(15);
    expect(new Set(UNITS).size).toBe(15);
    expect(VAT_CHOICES.map((vat) => `${vat.category}${vat.basisPoints}`)).toEqual(["S2100", "S900", "Z0"]);
  });

  it("writes the server input with dot decimals and empty texts as null", () => {
    const draft = {
      ...base,
      quantity: "2,5",
      unitPrice: " 10,50 ",
      tiers: [{ fromQuantity: "10", unitPrice: "9,5" }],
      details: "  ",
      periodLabel: "Delivery",
    };
    expect(inputOf(draft)).toMatchObject({
      quantity: "2.5",
      unit_price: "10.50",
      tiers: [{ from_quantity: "10", unit_price: "9.5" }],
      details: null,
      period: { start: null, end: null, label: "Delivery" },
    });
    expect(inputOf({ ...base, periodEnd: "2026-05-01" }).period).toEqual({ start: null, end: "2026-05-01", label: null });
    expect(inputOf({ ...base, details: "Note" }).details).toBe("Note");
  });

  it("proposes two default tiers from the quantity and price", () => {
    expect(defaultTiers({ ...base, quantity: "4", unitPrice: "12.50" })).toEqual([
      { fromQuantity: "8", unitPrice: "11.25" },
      { fromQuantity: "20", unitPrice: "10.00" },
    ]);
    expect(defaultTiers({ ...base, quantity: "0", unitPrice: "-1" })).toEqual([
      { fromQuantity: "20", unitPrice: "45.00" },
      { fromQuantity: "50", unitPrice: "40.00" },
    ]);
    expect(defaultTiers({ ...base, quantity: "x", unitPrice: "x" })).toEqual(defaultTiers({ ...base, quantity: "10", unitPrice: "50" }));
  });

  it("proposes the next tier after the last one", () => {
    expect(nextTier({ ...base, unitPrice: "7" })).toEqual({ fromQuantity: "10", unitPrice: "7" });
    const tiers = [{ fromQuantity: "250", unitPrice: "100" }];
    expect(nextTier({ ...base, tiers })).toEqual({ fromQuantity: "500", unitPrice: "90.00" });
    expect(nextTier({ ...base, tierMode: "package", tiers })).toEqual({ fromQuantity: "500", unitPrice: "150.00" });
    const broken = [{ fromQuantity: "x", unitPrice: "y" }];
    expect(nextTier({ ...base, tiers: broken })).toEqual({ fromQuantity: "x", unitPrice: "y" });
  });

  it("turns a line into a discount and back", () => {
    const item = { ...base, unitPrice: "25", optional: true, tiers: [{ fromQuantity: "5", unitPrice: "20" }], tierMode: "package" as const };
    expect(discountChange(item)).toEqual({ kind: "discount", optional: false, tiers: [], tierMode: "unit", unitPrice: "-25" });
    expect(discountChange({ ...item, unitPrice: "-3" })).toMatchObject({ unitPrice: "-3" });
    expect(discountChange({ ...item, unitPrice: "0" })).toMatchObject({ unitPrice: "0" });
    expect(discountChange({ ...base, kind: "discount", unitPrice: "-25" })).toEqual({ kind: "item", unitPrice: "25" });
    expect(discountChange({ ...base, kind: "discount", unitPrice: "4" })).toEqual({ kind: "item", unitPrice: "4" });
    expect(discountChange({ ...base, kind: "discount", unitPrice: "x" })).toEqual({ kind: "item", unitPrice: "x" });
  });

  it("keeps a package quantity or picks the first package", () => {
    const tiers = [
      { fromQuantity: "500", unitPrice: "95" },
      { fromQuantity: "1000", unitPrice: "135" },
    ];
    expect(tierModeChange({ ...base, quantity: "1000", tiers }, "package")).toEqual({ tierMode: "package" });
    expect(tierModeChange({ ...base, quantity: "-500", tiers }, "package")).toEqual({ tierMode: "package" });
    expect(tierModeChange({ ...base, quantity: "750", tiers }, "package")).toEqual({ tierMode: "package", quantity: "500" });
    expect(tierModeChange({ ...base, quantity: "x", tiers }, "package")).toEqual({ tierMode: "package", quantity: "500" });
    expect(tierModeChange({ ...base, quantity: "750" }, "package")).toEqual({ tierMode: "package" });
    expect(tierModeChange({ ...base, quantity: "750", tiers }, "unit")).toEqual({ tierMode: "unit" });
  });

  it("derives package unit prices and savings", () => {
    expect(packageUnitPrice({ fromQuantity: "2500", unitPrice: "195" })).toBe("0.078");
    expect(packageUnitPrice({ fromQuantity: "3", unitPrice: "2" })).toBe("0.6667");
    expect(packageUnitPrice({ fromQuantity: "0", unitPrice: "2" })).toBeUndefined();
    expect(packageUnitPrice({ fromQuantity: "x", unitPrice: "2" })).toBeUndefined();
    expect(packageUnitPrice({ fromQuantity: "3", unitPrice: "x" })).toBeUndefined();
    expect(savingPercent("10", "9")).toBe(10);
    expect(savingPercent("0.19", "0.135")).toBe(29);
    expect(savingPercent("10", "9.95")).toBe(1);
    expect(savingPercent("10", "9.96")).toBeUndefined();
    expect(savingPercent("10", "10")).toBeUndefined();
    expect(savingPercent("10", "11")).toBeUndefined();
    expect(savingPercent("0", "1")).toBeUndefined();
    expect(savingPercent(undefined, "1")).toBeUndefined();
    expect(savingPercent("1", undefined)).toBeUndefined();
    expect(savingPercent("x", "1")).toBeUndefined();
  });
});

describe("unitTierOptions", () => {
  const tiers = [
    { fromQuantity: "10", unitPrice: "9" },
    { fromQuantity: "25", unitPrice: "8" },
  ];

  it("offers the base quantity as standard below the first tier, then every tier", () => {
    expect(unitTierOptions("5", "10", tiers)).toEqual([
      { quantity: "5", unitPrice: "10", tier: undefined, saving: undefined },
      { quantity: "10", unitPrice: "9", tier: 0, saving: 10 },
      { quantity: "25", unitPrice: "8", tier: 1, saving: 20 },
    ]);
    expect(unitTierOptions("-5", "10", tiers)).toHaveLength(3);
  });

  it("offers only the tiers from the first tier on or without a valid base", () => {
    expect(unitTierOptions("10", "10", tiers).map((option) => option.tier)).toEqual([0, 1]);
    expect(unitTierOptions("30", "10", tiers)).toHaveLength(2);
    expect(unitTierOptions("x", "10", tiers)).toHaveLength(2);
    expect(unitTierOptions("5", "10", [{ fromQuantity: "x", unitPrice: "1" }])).toEqual([
      { quantity: "x", unitPrice: "1", tier: 0, saving: 90 },
    ]);
    expect(unitTierOptions("5", "10", [])).toEqual([]);
  });
});
