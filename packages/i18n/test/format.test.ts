import { describe, expect, it } from "vitest";
import { formatDate, formatDecimal, formatMoney, formatNumber, LOCALES } from "../src/index";
import { LOCALE_REGISTRY } from "../src/registry";

const INVALID_CENTS = new RangeError("cents must be a safe integer");
const INVALID_DECIMAL = new RangeError("value must be a plain dot-decimal string");
const INVALID_DATE = new RangeError("date must be a valid YYYY-MM-DD calendar date");

function money(tag: string, currency: string, amount: Intl.StringNumericLiteral): string {
  return new Intl.NumberFormat(tag, { style: "currency", currency, minimumFractionDigits: 2 }).format(amount);
}

describe("formatNumber", () => {
  it("uses the locale's decimal and grouping separators", () => {
    expect(formatNumber("nl", 1234.5)).toBe("1.234,5");
    expect(formatNumber("en", 1234.5)).toBe("1,234.5");
  });

  it("matches Intl with grouping and 0 to 2 decimals by default", () => {
    for (const locale of LOCALES) {
      const format = new Intl.NumberFormat(LOCALE_REGISTRY[locale].intl, {
        minimumFractionDigits: 0,
        maximumFractionDigits: 2,
      });
      for (const value of [0, 1234, 1234.5, 1234.567, -9876543.21]) {
        expect(formatNumber(locale, value)).toBe(format.format(value));
      }
    }
    expect(formatNumber("en", 1234)).toBe("1,234");
    expect(formatNumber("en", 1234.567)).toBe("1,234.57");
  });

  it("honours the requested decimals", () => {
    expect(formatNumber("en", 1.5, { minDecimals: 3, maxDecimals: 4 })).toBe("1.500");
    expect(formatNumber("en", 1.23456, { minDecimals: 3, maxDecimals: 4 })).toBe("1.2346");
    expect(formatNumber("nl", 2, { minDecimals: 2 })).toBe("2,00");
    expect(formatNumber("nl", 2.5, { maxDecimals: 0 })).toBe("3");
  });
});

describe("formatMoney", () => {
  it("formats cents as the currency amount in every locale", () => {
    for (const locale of LOCALES) {
      const tag = LOCALE_REGISTRY[locale].intl;
      expect(formatMoney(locale, 123450, "EUR")).toBe(money(tag, "EUR", "1234.50"));
      expect(formatMoney(locale, 123450n, "EUR")).toBe(money(tag, "EUR", "1234.50"));
      expect(formatMoney(locale, 7, "EUR")).toBe(money(tag, "EUR", "0.07"));
    }
    expect(formatMoney("nl", 123450, "EUR")).toBe(
      new Intl.NumberFormat("nl-NL", { style: "currency", currency: "EUR" }).format("1234.50"),
    );
  });

  it("keeps the sign of negative amounts", () => {
    expect(formatMoney("nl", -5, "EUR")).toBe(money("nl-NL", "EUR", "-0.05"));
    expect(formatMoney("en", -5n, "EUR")).toBe(money("en-GB", "EUR", "-0.05"));
    expect(formatMoney("en", -123456, "EUR")).toBe(money("en-GB", "EUR", "-1234.56"));
  });

  it("formats zero as zero", () => {
    expect(formatMoney("nl", 0, "EUR")).toBe(money("nl-NL", "EUR", "0.00"));
    expect(formatMoney("en", 0n, "EUR")).toBe(money("en-GB", "EUR", "0.00"));
  });

  it("keeps every digit of large bigint amounts", () => {
    expect(formatMoney("en", 9007199254740993n, "EUR")).toBe(money("en-GB", "EUR", "90071992547409.93"));
    expect(formatMoney("en", 9007199254740993n, "EUR")).toContain("90,071,992,547,409.93");
    expect(formatMoney("en", Number.MAX_SAFE_INTEGER, "EUR")).toBe(money("en-GB", "EUR", "90071992547409.91"));
  });

  it("takes the minor units from the currency", () => {
    expect(formatMoney("en", 123450, "EUR")).toContain("1,234.50");
    expect(formatMoney("nl", 5, "EUR")).toContain("0,05");
    expect(formatMoney("en", 1234, "JPY")).toBe(new Intl.NumberFormat("en-GB", { style: "currency", currency: "JPY" }).format(1234));
    expect(formatMoney("en", 1234, "JPY")).toContain("1,234");
    expect(formatMoney("en", 1234, "JPY")).not.toContain(".");
    expect(formatMoney("nl", -7n, "JPY")).toBe(new Intl.NumberFormat("nl-NL", { style: "currency", currency: "JPY" }).format(-7));
    expect(formatMoney("en", 1234, "BHD")).toContain("1.234");
    expect(formatMoney("en", -5, "BHD")).toContain("0.005");
  });

  it("rejects cents that are not a safe integer", () => {
    expect(() => formatMoney("nl", 1.5, "EUR")).toThrow(INVALID_CENTS);
    expect(() => formatMoney("nl", 2 ** 53, "EUR")).toThrow(INVALID_CENTS);
    expect(() => formatMoney("nl", Number.NaN, "EUR")).toThrow(INVALID_CENTS);
  });
});

describe("formatDecimal", () => {
  it("groups the integer part without rounding", () => {
    expect(formatDecimal("nl", "2500000.0125")).toBe("2.500.000,0125");
    expect(formatDecimal("en", "2500000.0125")).toBe("2,500,000.0125");
    expect(formatDecimal("en", "123456789012345678901234567890.000000000000000000001")).toBe(
      "123,456,789,012,345,678,901,234,567,890.000000000000000000001",
    );
  });

  it("keeps the sign and plain integers", () => {
    expect(formatDecimal("en", "-0.5")).toBe("-0.5");
    expect(formatDecimal("nl", "-1234.50")).toBe("-1.234,50");
    expect(formatDecimal("nl", "2500000")).toBe("2.500.000");
    expect(formatDecimal("en", "0")).toBe("0");
  });

  it("rejects anything but a plain dot-decimal string", () => {
    for (const value of ["1,5", "1e3", "", "1.", ".5", "+1", "--1", " 1", "1 ", "a1", "1a", "1.2.3"]) {
      expect(() => formatDecimal("en", value)).toThrow(INVALID_DECIMAL);
    }
  });
});

describe("formatDate", () => {
  it("formats a calendar date in the medium style in UTC", () => {
    const date = new Date(Date.UTC(2026, 11, 10));
    for (const locale of LOCALES) {
      const format = new Intl.DateTimeFormat(LOCALE_REGISTRY[locale].intl, { dateStyle: "medium", timeZone: "UTC" });
      expect(formatDate(locale, "2026-12-10")).toBe(format.format(date));
      expect(formatDate(locale, "2026-01-01")).toBe(format.format(new Date(Date.UTC(2026, 0, 1))));
    }
    expect(formatDate("nl", "2026-12-10")).toContain("10");
    expect(formatDate("en", "2026-12-10")).toContain("2026");
  });

  it("rejects malformed and impossible dates", () => {
    for (const value of ["2026-13-40", "10-12-2026", "2026-02-30", "2026-1-5", "", "2026-12-10T00:00:00Z", "+002026-12-10"]) {
      expect(() => formatDate("en", value)).toThrow(INVALID_DATE);
    }
  });
});
