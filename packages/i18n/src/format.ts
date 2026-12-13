import type { Locale } from "./locale";
import { LOCALE_REGISTRY } from "./registry";

interface NumberOptions {
  readonly minDecimals?: number;
  readonly maxDecimals?: number;
}

const DECIMAL_BASE = 10n;
const DECIMAL = /^-?\d+(?:\.\d+)?$/;
const INVALID_CENTS = "cents must be a safe integer";
const INVALID_DECIMAL = "value must be a plain dot-decimal string";
const INVALID_DATE = "date must be a valid YYYY-MM-DD calendar date";

function intlTag(locale: Locale): string {
  return LOCALE_REGISTRY[locale].intl;
}

function isDecimal(text: string): text is `${number}` {
  return DECIMAL.test(text);
}

function decimal(text: string): `${number}` {
  if (isDecimal(text)) return text;
  throw new RangeError(INVALID_DECIMAL);
}

function safeCents(cents: number): bigint {
  if (!Number.isSafeInteger(cents)) throw new RangeError(INVALID_CENTS);
  return BigInt(cents);
}

export function formatNumber(
  locale: Locale,
  value: number,
  { minDecimals = 0, maxDecimals = 2 }: NumberOptions = {},
): string {
  const options = { minimumFractionDigits: minDecimals, maximumFractionDigits: maxDecimals };
  return new Intl.NumberFormat(intlTag(locale), options).format(value);
}

export function formatMoney(locale: Locale, cents: bigint | number, currency: string): string {
  const total = typeof cents === "bigint" ? cents : safeCents(cents);
  const format = new Intl.NumberFormat(intlTag(locale), { style: "currency", currency });
  const digits = format.resolvedOptions().maximumFractionDigits ?? 0;
  const scale = DECIMAL_BASE ** BigInt(digits);
  const negative = total < 0n;
  const magnitude = negative ? -total : total;
  const units = `${negative ? "-" : ""}${magnitude / scale}`;
  const fraction = (magnitude % scale).toString().padStart(digits, "0");
  return format.format(decimal(`${units}.${fraction}`));
}

export function formatDecimal(locale: Locale, value: string): string {
  const text = decimal(value);
  const point = text.indexOf(".");
  const integer = point === -1 ? text : text.slice(0, point);
  const format = new Intl.NumberFormat(intlTag(locale));
  const grouped = format.format(decimal(integer));
  if (point === -1) return grouped;
  const separator = format
    .formatToParts(0.5)
    .filter((part) => part.type === "decimal")
    .map((part) => part.value)
    .join("");
  return `${grouped}${separator}${text.slice(point + 1)}`;
}

export function formatDate(locale: Locale, isoDate: string): string {
  const date = new Date(isoDate);
  if (Number.isNaN(date.getTime()) || date.toISOString().slice(0, 10) !== isoDate) throw new RangeError(INVALID_DATE);
  return new Intl.DateTimeFormat(intlTag(locale), { dateStyle: "medium", timeZone: "UTC" }).format(date);
}
