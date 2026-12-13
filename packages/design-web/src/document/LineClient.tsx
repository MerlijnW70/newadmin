import { t, type Locale } from "@app/i18n";
import { packageUnitPrice, savingPercent, unitTierOptions, type DocKind, type LineRow } from "@app/logic";
import editor from "./LinesEditor.module.css";
import styles from "./LineClient.module.css";
import { detailLines, LineDate } from "./LineScan";
import { formatAmount, formatPrice, formatQuantity, formatRate } from "./TotalsCard";

export interface LineClientProps {
  row: LineRow;
  docKind: DocKind;
  currency: string;
  included: boolean;
  baseQuantity: string;
  onToggle(key: string): void;
  onChoose(key: string, quantity: string): void;
  locale: Locale;
}

export function LineClient({ row, docKind, currency, included, baseQuantity, onToggle, onChoose, locale }: LineClientProps) {
  const { draft, preview } = row;
  const discount = draft.kind === "discount";
  const optional = draft.optional && docKind === "quote";
  const counted = !optional || included;
  const packaged = draft.tierMode === "package" && draft.tiers.length > 0;
  const unit = t(locale, `unit.${draft.unit}`);
  const first = draft.tiers[0];
  const firstUnit = first === undefined ? undefined : packageUnitPrice(first);
  const classes = [styles.line, discount ? styles.discount : "", counted ? "" : styles.excluded].filter(Boolean).join(" ");
  const checkboxId = `line-include-${draft.key}`;
  return (
    <div className={classes} data-kind={draft.kind}>
      <div className={editor.grid}>
        <div className={styles.cell}>
          <span className={editor.mobileLabel}>{t(locale, "lines.column.quantity")}</span>
          <span>
            <span className={styles.strong}>{formatQuantity(locale, draft.quantity)}</span> <span className={styles.muted}>{unit}</span>
          </span>
        </div>
        <div className={`${styles.cell} ${styles.body}`}>
          {optional ? (
            <input
              id={checkboxId}
              className={styles.check}
              type="checkbox"
              checked={included}
              aria-label={t(locale, "lines.client.include")}
              onChange={() => onToggle(draft.key)}
            />
          ) : null}
          <div className={styles.text}>
            <span className={styles.title}>{draft.description === "" ? t(locale, "lines.amount.unknown") : draft.description}</span>
            <LineDate locale={locale} draft={draft} className={styles.date} />
            {detailLines(draft.details).map((line, index) => (
              <span key={index} className={styles.detail}>
                {line}
              </span>
            ))}
            {packaged && docKind === "quote" ? (
              <div className={styles.options} role="group" aria-label={t(locale, "lines.client.choose")}>
                <span className={styles.muted}>{t(locale, "lines.client.choose")}</span>
                <div className={styles.cards}>
                  {draft.tiers.map((tier, index) => {
                    const selected = preview.appliedTier?.index === index;
                    const perUnit = packageUnitPrice(tier);
                    const saving = savingPercent(firstUnit, perUnit);
                    return (
                      <button
                        key={index}
                        type="button"
                        className={styles.card}
                        aria-pressed={selected}
                        onClick={() => onChoose(draft.key, tier.fromQuantity)}
                      >
                        <span className={styles.cardHead}>
                          <span>
                            {formatQuantity(locale, tier.fromQuantity)} {unit}
                          </span>
                          <span>{formatPrice(locale, tier.unitPrice, currency)}</span>
                        </span>
                        <span className={styles.cardFoot}>
                          <span>{t(locale, "lines.client.per_unit", { price: formatPrice(locale, perUnit, currency), unit })}</span>
                          {saving === undefined ? null : <span className={styles.saving}>{t(locale, "lines.tiers.saving", { percent: saving })}</span>}
                        </span>
                      </button>
                    );
                  })}
                </div>
              </div>
            ) : null}
            {!packaged && draft.tiers.length > 0 && docKind === "quote" ? (
              <div className={styles.options} role="group" aria-label={t(locale, "lines.client.choose")}>
                <span className={styles.muted}>{t(locale, "lines.client.choose")}</span>
                <div className={`${styles.cards} ${styles.three}`}>
                  {unitTierOptions(baseQuantity, draft.unitPrice, draft.tiers).map((option) => (
                    <button
                      key={option.tier ?? "standard"}
                      type="button"
                      className={styles.card}
                      aria-pressed={option.tier === preview.appliedTier?.index}
                      onClick={() => onChoose(draft.key, option.quantity)}
                    >
                      <span className={styles.cardHead}>
                        <span>
                          {formatQuantity(locale, option.quantity)} {unit}
                        </span>
                        {option.saving === undefined ? null : (
                          <span className={styles.saving}>{t(locale, "lines.tiers.saving", { percent: option.saving })}</span>
                        )}
                      </span>
                      <span className={styles.cardFoot}>
                        {option.tier === undefined
                          ? t(locale, "lines.client.standard")
                          : t(locale, "lines.client.per_unit", { price: formatPrice(locale, option.unitPrice, currency), unit })}
                      </span>
                    </button>
                  ))}
                </div>
              </div>
            ) : null}
          </div>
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
