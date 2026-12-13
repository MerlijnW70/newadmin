import { formatDate, t, type Locale } from "@app/i18n";
import type { DocKind, LineDraft, LineRow } from "@app/logic";
import type { KeyboardEvent } from "react";
import { CalendarIcon } from "./DateStrip";
import editor from "./LinesEditor.module.css";
import styles from "./LineScan.module.css";
import { formatAmount, formatPrice, formatQuantity, formatRate } from "./TotalsCard";

export interface LineScanProps {
  row: LineRow;
  docKind: DocKind;
  currency: string;
  onSelect: ((key: string) => void) | undefined;
  locale: Locale;
}

const ISO_DATE = /^\d{4}-\d{2}-\d{2}$/;

function day(locale: Locale, text: string): string {
  return ISO_DATE.test(text) ? formatDate(locale, text) : text;
}

export function dateText(locale: Locale, draft: LineDraft): string | undefined {
  if (draft.periodStart === "") return undefined;
  const start = day(locale, draft.periodStart);
  const range =
    draft.periodEnd !== "" && draft.periodEnd !== draft.periodStart
      ? t(locale, "lines.date.period", { start, end: day(locale, draft.periodEnd) })
      : start;
  const label = draft.periodLabel.trim();
  return label === "" ? range : t(locale, "lines.date.labelled", { label, date: range });
}

export function detailLines(details: string): string[] {
  return details.split("\n").filter((line) => line.trim() !== "");
}

export function LineDate({ locale, draft, className }: { locale: Locale; draft: LineDraft; className: string | undefined }) {
  const text = dateText(locale, draft);
  if (text === undefined) return null;
  return (
    <span className={className}>
      <CalendarIcon className={styles.glyph} />
      <span>{text}</span>
    </span>
  );
}

export function LineScan({ row, docKind, currency, onSelect, locale }: LineScanProps) {
  const { draft, preview } = row;
  const discount = draft.kind === "discount";
  const optional = draft.optional && docKind === "quote";
  const packaged = draft.tierMode === "package" && draft.tiers.length > 0;
  const unit = t(locale, `unit.${draft.unit}`);
  const details = detailLines(draft.details);
  const more = details.length - 1;
  const classes = [styles.line, discount ? styles.discount : "", optional ? styles.optional : ""].filter(Boolean).join(" ");
  function onKeyDown(event: KeyboardEvent<HTMLDivElement>) {
    if (event.key !== "Enter" && event.key !== " ") return;
    event.preventDefault();
    onSelect?.(draft.key);
  }
  const interactive = onSelect === undefined ? {} : { role: "button", tabIndex: 0, onClick: () => onSelect(draft.key), onKeyDown };
  return (
    <div className={classes} data-kind={draft.kind} {...interactive}>
      <div className={editor.grid}>
        <div className={styles.cell}>
          <span className={editor.mobileLabel}>{t(locale, "lines.column.quantity")}</span>
          <span>
            <span className={styles.strong}>{formatQuantity(locale, draft.quantity)}</span> <span className={styles.muted}>{unit}</span>
          </span>
        </div>
        <div className={`${styles.cell} ${styles.text}`}>
          <span className={draft.description === "" ? styles.placeholder : styles.title}>
            {draft.description === "" ? t(locale, "lines.description.placeholder") : draft.description}
          </span>
          <LineDate locale={locale} draft={draft} className={styles.date} />
          {details[0] === undefined ? null : (
            <span className={styles.details}>
              <span>{details[0]}</span>
              {more > 0 ? (
                <span className={styles.badge}>
                  {t(locale, more === 1 ? "lines.details.more_one" : "lines.details.more_other", { count: more })}
                </span>
              ) : null}
            </span>
          )}
          {draft.tiers.length > 0 ? (
            <span className={styles.tiers}>
              {draft.tiers.map((tier, index) => (
                <span key={index} className={preview.appliedTier?.index === index ? styles.applied : styles.muted}>
                  {t(locale, packaged ? "lines.tiers.summary_package" : "lines.tiers.summary_unit", {
                    quantity: formatQuantity(locale, tier.fromQuantity),
                    unit,
                    price: formatPrice(locale, tier.unitPrice, currency),
                  })}
                </span>
              ))}
            </span>
          ) : null}
        </div>
        <div className={`${styles.cell} ${styles.end}`}>
          <span className={editor.mobileLabel}>{t(locale, "lines.column.price")}</span>
          <span>{packaged ? t(locale, "lines.amount.unknown") : formatPrice(locale, row.effectiveUnitPrice, currency)}</span>
        </div>
        <div className={`${styles.cell} ${styles.end}`}>
          <span className={editor.mobileLabel}>{t(locale, "lines.column.vat")}</span>
          <span className={styles.muted}>{t(locale, "lines.vat.rate", { rate: formatRate(locale, draft.vat.basisPoints) })}</span>
        </div>
        <div className={`${styles.cell} ${styles.end}`}>
          <span className={editor.mobileLabel}>{t(locale, "lines.column.net")}</span>
          <span className={styles.net}>{formatAmount(locale, row.net, currency)}</span>
        </div>
        <div className={styles.spacer} />
      </div>
    </div>
  );
}
