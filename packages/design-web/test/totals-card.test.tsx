import { formatMoney, LOCALES, messages, t, type Locale } from "@app/i18n";
import { previewTotals, type TotalsLine, type TotalsPreview } from "@app/logic";
import { cleanup, render, screen, within } from "@testing-library/react";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import styles from "../src/document/TotalsCard.module.css";
import { formatAmount, formatPrice, formatQuantity, TotalsCard } from "../src/index";
import { currencySymbol, formatRate } from "../src/document/TotalsCard";

afterEach(cleanup);

interface ExampleLine {
  quantity: string;
  unit_price: string;
  vat: { category: string; basis_points: number };
  kind: "item" | "discount";
  optional: boolean;
  tier_mode: "unit" | "package";
  tiers: { from_quantity: string; unit_price: string }[];
}

interface Example {
  name: string;
  kind: "quote" | "invoice";
  discount_basis_points: number | null;
  lines: ExampleLine[];
  expected: {
    totals: { tax_exclusive: string; payable: string; allowance_total: string; breakdown: { basis_points: number; tax: string }[] };
    lines: { net: string }[];
    optional_lines_net: string;
  };
}

const FILE = join(import.meta.dirname, "..", "..", "..", "contract", "examples", "line-amounts.json");
const CASES: Example[] = JSON.parse(readFileSync(FILE, "utf8")).cases;
const ALL_KINDS = CASES.find((example) => example.name === "quote with all kinds");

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

function euro(locale: Locale, text: string): string {
  return formatMoney(locale, BigInt(text.replace(".", "")), "EUR");
}

function rowValue(label: string): string | null | undefined {
  return screen.getByText(label).nextElementSibling?.textContent;
}

describe("TotalsCard (E10)", () => {
  it("shows the server's totals of a quote with two rates, a discount line and an optional line left out", () => {
    expect(ALL_KINDS).toBeDefined();
    const example = ALL_KINDS!;
    const totals = previewTotals(example.lines.map(toLine), {
      docKind: example.kind,
      documentDiscount: example.discount_basis_points,
      included: new Set(),
    });
    const expected = example.expected.totals;
    for (const locale of LOCALES) {
      render(<TotalsCard totals={totals} docKind="quote" currency="EUR" locale={locale} />);
      const discountLine = example.lines.findIndex((line) => line.kind === "discount");
      const cents = (text: string | undefined) => BigInt((text ?? "").replace(".", ""));
      const discount = cents(example.expected.lines[discountLine]?.net) - cents(expected.allowance_total);
      expect(rowValue(t(locale, "lines.totals.discount"))).toBe(formatMoney(locale, discount, "EUR"));
      expect(rowValue(t(locale, "lines.totals.subtotal"))).toBe(euro(locale, expected.tax_exclusive));
      for (const group of expected.breakdown) {
        const label = t(locale, "lines.totals.vat", { rate: formatRate(locale, group.basis_points) });
        expect(rowValue(label)).toBe(euro(locale, group.tax));
      }
      expect(rowValue(t(locale, "lines.totals.total"))).toBe(euro(locale, expected.payable));
      const optional = t(locale, "lines.totals.optional_one", { count: 1, amount: euro(locale, example.expected.optional_lines_net) });
      expect(document.querySelector(`.${styles.optional}`)?.textContent).toBe(optional);
      expect(screen.getByRole("heading", { level: 2 }).textContent).toBe(messages[locale]["lines.totals.title"]);
      expect(screen.getByText(messages[locale]["lines.totals.quote"]).className).toBe(styles.badge);
      cleanup();
    }
    expect(t("en", "lines.totals.optional_one", { count: 1, amount: "x" })).toMatch(/^1 optional line left out/);
  });

  it("shows a very large amount in full", () => {
    const totals: TotalsPreview = {
      linesNet: "9999999999.99",
      allowance: "0.00",
      discount: "0.00",
      subtotal: "9999999999.99",
      vat: [{ category: "Z", basisPoints: 0, linesNet: "9999999999.99", allowance: "0.00", taxable: "9999999999.99", tax: "0.00" }],
      vatTotal: "0.00",
      total: "9999999999.99",
      optionalCount: 2,
      optionalNet: "300.00",
    };
    render(<TotalsCard totals={totals} docKind="invoice" currency="EUR" locale="en" />);
    expect(rowValue(messages.en["lines.totals.total"])).toBe("€9,999,999,999.99");
    expect(rowValue(messages.en["lines.totals.subtotal"])).toBe("€9,999,999,999.99");
    expect(screen.queryByText(messages.en["lines.totals.discount"])).toBeNull();
    expect(screen.getByText(t("en", "lines.totals.optional_other", { count: 2, amount: "€300.00" }))).toBeTruthy();
    expect(screen.getByText(messages.en["lines.totals.invoice"])).toBeTruthy();
    expect(screen.getByText(t("en", "lines.totals.vat", { rate: "0" }))).toBeTruthy();
  });

  it("keeps amounts that cannot be computed visible as unknown", () => {
    const unknown: TotalsPreview = {
      linesNet: undefined,
      allowance: undefined,
      discount: undefined,
      subtotal: undefined,
      vat: undefined,
      vatTotal: undefined,
      total: undefined,
      optionalCount: 0,
      optionalNet: "0.00",
    };
    render(<TotalsCard totals={unknown} docKind="quote" currency="EUR" locale="nl" />);
    expect(rowValue(messages.nl["lines.totals.total"])).toBe(messages.nl["lines.amount.unknown"]);
    expect(within(screen.getByRole("region")).queryByText(/BTW \d/)).toBeNull();
    expect(screen.queryByText(messages.nl["lines.totals.discount"])).toBeNull();
  });
});

describe("discount row colour (R2, E1)", () => {
  it("shows the discount label and amount in the discount colour", () => {
    const css = readFileSync(join(import.meta.dirname, "..", "src", "document", "TotalsCard.module.css"), "utf8");
    const rule = /\n\.discount \{([^}]*)\}/.exec(css)?.[1] ?? "";
    expect(rule.split("\n").map((line) => line.trim()).filter(Boolean)).toEqual([
      "color: var(--color-discount);",
      "font-weight: var(--font-weight-medium);",
    ]);
    const totals: TotalsPreview = {
      linesNet: "90.00",
      allowance: "0.00",
      discount: "-10.00",
      subtotal: "90.00",
      vat: [{ category: "S", basisPoints: 2100, linesNet: "90.00", allowance: "0.00", taxable: "90.00", tax: "18.90" }],
      vatTotal: "18.90",
      total: "108.90",
      optionalCount: 0,
      optionalNet: "0.00",
    };
    for (const [locale, label] of [["en", "Discount"], ["nl", "Korting"]] as const) {
      render(<TotalsCard totals={totals} docKind="quote" currency="EUR" locale={locale} />);
      const row = screen.getByText(label).parentElement;
      expect(row?.className).toBe(`${styles.row} ${styles.discount}`);
      expect(rowValue(label)).toBe(formatMoney(locale, -1000n, "EUR"));
      cleanup();
    }
  });
});

describe("number formatting", () => {
  it("formats amounts, prices, quantities and rates with the locale", () => {
    expect(formatAmount("nl", "-1234.50", "EUR")).toBe(formatMoney("nl", -123_450n, "EUR"));
    expect(formatAmount("en", "x", "EUR")).toBe(messages.en["lines.amount.unknown"]);
    expect(formatPrice("en", "0.078", "EUR")).toBe("€0.078");
    expect(formatPrice("en", "12.5", "EUR")).toBe("€12.50");
    expect(formatPrice("en", "95", "EUR")).toBe("€95.00");
    expect(formatPrice("en", "-10", "EUR")).toBe(formatMoney("en", -1000n, "EUR"));
    expect(formatPrice("nl", "1234.5678", "EUR")).toBe(formatMoney("nl", 100n, "EUR").replace("1,00", "1.234,5678"));
    expect(formatPrice("en", undefined, "EUR")).toBe(messages.en["lines.amount.unknown"]);
    expect(formatPrice("en", "1,5", "EUR")).toBe("€1.50");
    expect(formatQuantity("en", "2500")).toBe("2,500");
    expect(formatQuantity("nl", "2.5")).toBe("2,5");
    expect(formatQuantity("en", "")).toBe(messages.en["lines.amount.unknown"]);
    expect(formatRate("en", 2100)).toBe("21");
    expect(formatRate("en", 900)).toBe("9");
    expect(formatRate("nl", 550)).toBe("5,5");
    expect(formatRate("en", 505)).toBe("5.05");
    expect(formatRate("en", 0)).toBe("0");
    expect(currencySymbol("en", "EUR")).toBe("€");
    expect(currencySymbol("nl", "EUR")).toBe("€");
  });
});
