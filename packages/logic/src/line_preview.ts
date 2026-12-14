import type { components } from "@app/api-client";

type ServerDocument = components["schemas"]["Document"];

export type LineKind = "item" | "discount";
export type TierMode = "unit" | "package";
export type DocKind = "quote" | "invoice";

export interface TierText {
  readonly fromQuantity: string;
  readonly unitPrice: string;
}

export interface LinePreviewInput {
  readonly kind: LineKind;
  readonly quantity: string;
  readonly unitPrice: string;
  readonly tierMode: TierMode;
  readonly tiers: readonly TierText[];
}

export interface PreviewTier {
  readonly index: number;
  readonly fromQuantity: string;
  readonly unitPrice: string;
}

export type PreviewErrors = Readonly<Record<string, string>>;

export interface LinePreview {
  readonly net: string | undefined;
  readonly effectiveUnitPrice: string | undefined;
  readonly appliedTier: PreviewTier | undefined;
  readonly nextTier: PreviewTier | undefined;
  readonly errors: PreviewErrors;
}

export interface VatKey {
  readonly category: string;
  readonly basisPoints: number;
}

export interface TotalsLine extends LinePreviewInput {
  readonly id: string;
  readonly optional: boolean;
  readonly vat: VatKey;
}

export interface TotalsOptions {
  readonly docKind: DocKind;
  readonly documentDiscount: number | null | undefined;
  readonly included: ReadonlySet<string>;
}

export interface VatPreview extends VatKey {
  readonly linesNet: string;
  readonly allowance: string;
  readonly taxable: string;
  readonly tax: string;
}

export interface TotalsPreview {
  readonly linesNet: string | undefined;
  readonly allowance: string | undefined;
  readonly discount: string | undefined;
  readonly subtotal: string | undefined;
  readonly vat: readonly VatPreview[] | undefined;
  readonly vatTotal: string | undefined;
  readonly total: string | undefined;
  readonly optionalCount: number;
  readonly optionalNet: string | undefined;
}

interface Tier {
  readonly index: number;
  readonly from: bigint;
  readonly price: bigint;
}

const SCALE = 4;
const UNIT = 10_000n;
const CENT_DIVISOR = 1_000_000n;
const FULL_BASIS_POINTS = 10_000n;
const MAX_QUANTITY = 1_000_000_000n * UNIT;
const MAX_PRICE = 10_000_000_000n * UNIT;
const MAX_TIERS = 20;
const STRICT = /^-?\d+(?:\.\d+)?$/;

export const INVALID_QUANTITY = "invalid_quantity";
export const INVALID_PRICE = "invalid_price";
export const DISCOUNT_MUST_BE_NEGATIVE = "discount_must_be_negative";
export const TIERS_NOT_ALLOWED = "tiers_not_allowed";
export const TOO_MANY_TIERS = "too_many_tiers";
export const TIERS_NOT_ASCENDING = "tiers_not_ascending";
export const PACKAGE_NEEDS_TIERS = "package_needs_tiers";
export const PACKAGE_QUANTITY_NOT_A_TIER = "package_quantity_not_a_tier";

export function normalizeDecimal(text: string): string {
  const trimmed = text.trim().replace("−", "-");
  return trimmed.includes(",") && !trimmed.includes(".") ? trimmed.replace(",", ".") : trimmed;
}

function abs(value: bigint): bigint {
  return value < 0n ? -value : value;
}

export function parseScaled(text: string, max: bigint): bigint | undefined {
  const normalized = normalizeDecimal(text);
  if (!STRICT.test(normalized)) return undefined;
  const negative = normalized.startsWith("-");
  const [whole = "", fraction = ""] = (negative ? normalized.slice(1) : normalized).split(".");
  const significant = fraction.replace(/0+$/, "");
  if (significant.length > SCALE) return undefined;
  const magnitude = BigInt(whole) * UNIT + BigInt(significant.padEnd(SCALE, "0"));
  if (magnitude > max) return undefined;
  return negative ? -magnitude : magnitude;
}

export function isZeroText(text: string): boolean {
  return parseScaled(text, MAX_PRICE) === 0n;
}

export function divideRounded(numerator: bigint, divisor: bigint): bigint {
  const magnitude = abs(numerator);
  const quotient = magnitude / divisor;
  const rounded = (magnitude % divisor) * 2n >= divisor ? quotient + 1n : quotient;
  return numerator < 0n ? -rounded : rounded;
}

function digits(value: bigint, scale: number): string {
  const magnitude = abs(value).toString().padStart(scale + 1, "0");
  const whole = magnitude.slice(0, magnitude.length - scale);
  const fraction = magnitude.slice(magnitude.length - scale);
  return `${value < 0n ? "-" : ""}${whole}.${fraction}`;
}

export function centsText(cents: bigint): string {
  return digits(cents, 2);
}

export function plainText(scaled: bigint): string {
  const text = digits(scaled, SCALE).replace(/0+$/, "").replace(/\.$/, "");
  return text === "-0" ? "0" : text;
}

export function centsOf(text: string | undefined): bigint | undefined {
  if (text === undefined) return undefined;
  const scaled = parseScaled(text, MAX_PRICE * 1_000n);
  return scaled === undefined ? undefined : divideRounded(scaled, 100n);
}

function tierView(tier: Tier | undefined): PreviewTier | undefined {
  if (tier === undefined) return undefined;
  return { index: tier.index, fromQuantity: plainText(tier.from), unitPrice: plainText(tier.price) };
}

function parseTiers(input: LinePreviewInput, errors: Record<string, string>): Tier[] | undefined {
  if (input.tiers.length === 0) return [];
  if (input.kind === "discount") {
    errors["tiers"] = TIERS_NOT_ALLOWED;
    return undefined;
  }
  if (input.tiers.length > MAX_TIERS) {
    errors["tiers"] = TOO_MANY_TIERS;
    return undefined;
  }
  const parsed = input.tiers.map((tier, index) => {
    const from = parseScaled(tier.fromQuantity, MAX_QUANTITY);
    const price = parseScaled(tier.unitPrice, MAX_PRICE);
    const validFrom = from !== undefined && from > 0n ? from : undefined;
    if (validFrom === undefined) errors[`tiers[${index}].from_quantity`] = INVALID_QUANTITY;
    if (price === undefined) errors[`tiers[${index}].unit_price`] = INVALID_PRICE;
    return validFrom === undefined || price === undefined ? undefined : { index, from: validFrom, price };
  });
  const valid = parsed.filter((tier): tier is Tier => tier !== undefined);
  const ascending = valid.every((tier, position) => position === 0 || (valid[position - 1]?.from ?? 0n) < tier.from);
  if (!ascending) errors["tiers"] = TIERS_NOT_ASCENDING;
  return ascending && valid.length === parsed.length ? valid : undefined;
}

function nextOf(size: bigint, tiers: readonly Tier[]): Tier | undefined {
  return tiers.filter((tier) => tier.from > size).sort((a, b) => (a.from < b.from ? -1 : 1))[0];
}

function unitOf(size: bigint, tiers: readonly Tier[]): Tier | undefined {
  return tiers.filter((tier) => tier.from <= size).sort((a, b) => (a.from > b.from ? -1 : 1))[0];
}

function empty(errors: PreviewErrors): LinePreview {
  return { net: undefined, effectiveUnitPrice: undefined, appliedTier: undefined, nextTier: undefined, errors };
}

export function previewLine(input: LinePreviewInput): LinePreview {
  const errors: Record<string, string> = {};
  const quantity = parseScaled(input.quantity, MAX_QUANTITY);
  if (quantity === undefined) errors["quantity"] = INVALID_QUANTITY;
  const price = parseScaled(input.unitPrice, MAX_PRICE);
  if (price === undefined) errors["unit_price"] = INVALID_PRICE;
  else if (input.kind === "discount" && price >= 0n) errors["unit_price"] = DISCOUNT_MUST_BE_NEGATIVE;
  const tiers = parseTiers(input, errors);
  if (input.tierMode === "package" && tiers !== undefined && tiers.length === 0) errors["tiers"] = PACKAGE_NEEDS_TIERS;
  const size = quantity === undefined ? undefined : abs(quantity);
  const pack = size === undefined ? undefined : tiers?.find((tier) => tier.from === size);
  if (input.tierMode === "package" && size !== undefined && tiers !== undefined && tiers.length > 0 && pack === undefined) {
    errors["quantity"] = PACKAGE_QUANTITY_NOT_A_TIER;
  }
  if (Object.keys(errors).length > 0 || quantity === undefined || size === undefined || tiers === undefined || price === undefined) {
    return empty(errors);
  }
  const nextTier = tierView(nextOf(size, tiers));
  if (input.tierMode === "package" && pack !== undefined) {
    const net = divideRounded(quantity < 0n ? -pack.price : pack.price, 100n);
    const effective = divideRounded(pack.price * UNIT, size);
    return { net: centsText(net), effectiveUnitPrice: plainText(effective), appliedTier: tierView(pack), nextTier, errors };
  }
  const applied = unitOf(size, tiers);
  const effective = applied?.price ?? price;
  const net = divideRounded(quantity * effective, CENT_DIVISOR);
  return { net: centsText(net), effectiveUnitPrice: plainText(effective), appliedTier: tierView(applied), nextTier, errors };
}

function vatId(vat: VatKey): string {
  return `${vat.category}:${vat.basisPoints}`;
}

function compareVat(a: VatKey, b: VatKey): number {
  if (a.category !== b.category) return a.category < b.category ? -1 : 1;
  return b.basisPoints - a.basisPoints;
}

function share(cents: bigint, basisPoints: bigint): bigint {
  return divideRounded(cents * basisPoints, FULL_BASIS_POINTS);
}

function sum(values: readonly bigint[]): bigint {
  return values.reduce((total, value) => total + value, 0n);
}

function leftOut(line: TotalsLine, options: TotalsOptions): boolean {
  return line.optional && !(options.docKind === "quote" && options.included.has(line.id));
}

function nets(lines: readonly TotalsLine[]): bigint[] | undefined {
  const cents = lines.map((line) => centsOf(previewLine(line).net));
  return cents.every((value): value is bigint => value !== undefined) ? cents : undefined;
}

function groups(lines: readonly TotalsLine[], cents: readonly bigint[], discount: bigint): VatPreview[] {
  const grouped = new Map<string, { vat: VatKey; net: bigint }>();
  lines.forEach((line, index) => {
    const current = grouped.get(vatId(line.vat));
    grouped.set(vatId(line.vat), { vat: line.vat, net: (current?.net ?? 0n) + (cents[index] ?? 0n) });
  });
  return [...grouped.values()]
    .sort((a, b) => compareVat(a.vat, b.vat))
    .map(({ vat, net }) => {
      const allowance = share(net, discount);
      const taxable = net - allowance;
      const tax = share(taxable, BigInt(vat.basisPoints));
      return {
        category: vat.category,
        basisPoints: vat.basisPoints,
        linesNet: centsText(net),
        allowance: centsText(allowance),
        taxable: centsText(taxable),
        tax: centsText(tax),
      };
    });
}

function validDiscount(value: number | null | undefined): bigint | undefined {
  const basisPoints = value ?? 0;
  return Number.isInteger(basisPoints) && basisPoints >= 0 && basisPoints <= 10_000 ? BigInt(basisPoints) : undefined;
}

export function previewTotals(lines: readonly TotalsLine[], options: TotalsOptions): TotalsPreview {
  const counted = lines.filter((line) => !leftOut(line, options));
  const optional = lines.filter((line) => leftOut(line, options));
  const optionalNets = nets(optional);
  const optionalNet = optionalNets === undefined ? undefined : centsText(sum(optionalNets));
  const cents = nets(counted);
  const discount = validDiscount(options.documentDiscount);
  if (cents === undefined || discount === undefined) {
    return {
      linesNet: undefined,
      allowance: undefined,
      discount: undefined,
      subtotal: undefined,
      vat: undefined,
      vatTotal: undefined,
      total: undefined,
      optionalCount: optional.length,
      optionalNet,
    };
  }
  const vat = groups(counted, cents, discount);
  const linesNet = sum(cents);
  const allowance = sum(vat.map((group) => centsOf(group.allowance) ?? 0n));
  const vatTotal = sum(vat.map((group) => centsOf(group.tax) ?? 0n));
  const discountLines = sum(counted.flatMap((line, index) => (line.kind === "discount" ? [cents[index] ?? 0n] : [])));
  const subtotal = linesNet - allowance;
  return {
    linesNet: centsText(linesNet),
    allowance: centsText(allowance),
    discount: centsText(discountLines - allowance),
    subtotal: centsText(subtotal),
    vat,
    vatTotal: centsText(vatTotal),
    total: centsText(subtotal + vatTotal),
    optionalCount: optional.length,
    optionalNet,
  };
}

export function serverTotals(document: ServerDocument): TotalsPreview {
  const counted = document.lines.filter((line) => !line.optional);
  const discountLines = counted.filter((line) => line.kind === "discount").map((line) => centsOf(line.net) ?? 0n);
  const discount = discountLines.reduce((total, value) => total + value, 0n) - (centsOf(document.totals.allowance_total) ?? 0n);
  return {
    linesNet: document.totals.lines_net,
    allowance: document.totals.allowance_total,
    discount: centsText(discount),
    subtotal: document.totals.tax_exclusive,
    vat: document.totals.breakdown.map((group) => ({
      category: group.category,
      basisPoints: group.basis_points,
      linesNet: group.lines_net,
      allowance: group.allowance,
      taxable: group.taxable,
      tax: group.tax,
    })),
    vatTotal: document.totals.vat_total,
    total: document.totals.payable,
    optionalCount: document.lines.length - counted.length,
    optionalNet: document.optional_lines_net,
  };
}

export function packageUnitPrice(tier: TierText): string | undefined {
  const from = parseScaled(tier.fromQuantity, MAX_QUANTITY);
  const price = parseScaled(tier.unitPrice, MAX_PRICE);
  if (from === undefined || from <= 0n || price === undefined) return undefined;
  return plainText(divideRounded(price * UNIT, from));
}

export function savingPercent(base: string | undefined, price: string | undefined): number | undefined {
  const reference = base === undefined ? undefined : parseScaled(base, MAX_PRICE);
  const value = price === undefined ? undefined : parseScaled(price, MAX_PRICE);
  if (reference === undefined || value === undefined || reference <= 0n) return undefined;
  const percent = Number(divideRounded((reference - value) * 100n, reference));
  return percent > 0 ? percent : undefined;
}

export interface TierOption {
  readonly quantity: string;
  readonly unitPrice: string;
  readonly tier: number | undefined;
  readonly saving: number | undefined;
}

export function unitTierOptions(baseQuantity: string, unitPrice: string, tiers: readonly TierText[]): TierOption[] {
  const base = parseScaled(baseQuantity, MAX_QUANTITY);
  const first = tiers[0] === undefined ? undefined : parseScaled(tiers[0].fromQuantity, MAX_QUANTITY);
  const standard = base !== undefined && first !== undefined && abs(base) < first;
  const options = tiers.map((tier, index) => ({
    quantity: tier.fromQuantity,
    unitPrice: tier.unitPrice,
    tier: index,
    saving: savingPercent(unitPrice, tier.unitPrice),
  }));
  return standard ? [{ quantity: baseQuantity, unitPrice, tier: undefined, saving: undefined }, ...options] : options;
}
