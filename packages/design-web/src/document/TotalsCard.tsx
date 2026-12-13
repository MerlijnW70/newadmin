import { formatDecimal, formatMoney, t, type Locale } from "@app/i18n";
import { centsOf, normalizeDecimal, type DocKind, type TotalsPreview } from "@app/logic";
import styles from "./TotalsCard.module.css";

const PLAIN = /^-?\d+(?:\.\d+)?$/;
const ONE = "1.00";

function plain(text: string | undefined): string | undefined {
  if (text === undefined) return undefined;
  const normalized = normalizeDecimal(text);
  return PLAIN.test(normalized) ? normalized : undefined;
}

export function formatAmount(locale: Locale, text: string | undefined, currency: string): string {
  const cents = centsOf(text);
  return cents === undefined ? t(locale, "lines.amount.unknown") : formatMoney(locale, cents, currency);
}

export function formatPrice(locale: Locale, text: string | undefined, currency: string): string {
  const value = plain(text);
  if (value === undefined) return t(locale, "lines.amount.unknown");
  const negative = value.startsWith("-");
  const magnitude = negative ? value.slice(1) : value;
  const [whole = "0", fraction = ""] = magnitude.split(".");
  const digits = `${whole}.${fraction.padEnd(2, "0")}`;
  const template = formatMoney(locale, negative ? -100n : 100n, currency);
  return template.replace(formatDecimal(locale, ONE), formatDecimal(locale, digits));
}

export function currencySymbol(locale: Locale, currency: string): string {
  return formatMoney(locale, 0n, currency).replace(formatDecimal(locale, "0.00"), "").trim();
}

export function formatQuantity(locale: Locale, text: string | undefined): string {
  const value = plain(text);
  return value === undefined ? t(locale, "lines.amount.unknown") : formatDecimal(locale, value);
}

export function formatRate(locale: Locale, basisPoints: number): string {
  const whole = Math.trunc(basisPoints / 100);
  const fraction = basisPoints % 100;
  const text = fraction === 0 ? `${whole}` : `${whole}.${`${fraction}`.padStart(2, "0").replace(/0$/, "")}`;
  return formatDecimal(locale, text);
}

export interface TotalsCardProps {
  totals: TotalsPreview;
  docKind: DocKind;
  currency: string;
  locale: Locale;
}

function Row({ label, value, tone }: { label: string; value: string; tone: "discount" | "plain" | "muted" }) {
  return (
    <div className={`${styles.row} ${styles[tone]}`}>
      <dt className={styles.label}>{label}</dt>
      <dd className={styles.value}>{value}</dd>
    </div>
  );
}

export function TotalsCard({ totals, docKind, currency, locale }: TotalsCardProps) {
  const amount = (text: string | undefined) => formatAmount(locale, text, currency);
  const discount = centsOf(totals.discount);
  const optionalKey = totals.optionalCount === 1 ? "lines.totals.optional_one" : "lines.totals.optional_other";
  return (
    <section className={styles.card} aria-labelledby="lines-totals-title">
      <div className={styles.head}>
        <h2 id="lines-totals-title" className={styles.title}>
          {t(locale, "lines.totals.title")}
        </h2>
        <span className={styles.badge}>{t(locale, docKind === "quote" ? "lines.totals.quote" : "lines.totals.invoice")}</span>
      </div>
      <dl className={styles.list}>
        {discount === undefined || discount === 0n ? null : (
          <Row label={t(locale, "lines.totals.discount")} value={amount(totals.discount)} tone="discount" />
        )}
        <Row label={t(locale, "lines.totals.subtotal")} value={amount(totals.subtotal)} tone="plain" />
        {(totals.vat ?? []).map((group) => (
          <Row
            key={`${group.category}${group.basisPoints}`}
            label={t(locale, "lines.totals.vat", { rate: formatRate(locale, group.basisPoints) })}
            value={amount(group.tax)}
            tone="muted"
          />
        ))}
        <div className={styles.total}>
          <dt className={styles.totalLabel}>{t(locale, "lines.totals.total")}</dt>
          <dd className={styles.totalValue}>{amount(totals.total)}</dd>
        </div>
      </dl>
      {totals.optionalCount > 0 ? (
        <p className={styles.optional}>
          {t(locale, optionalKey, { count: totals.optionalCount, amount: amount(totals.optionalNet) })}
        </p>
      ) : null}
    </section>
  );
}
