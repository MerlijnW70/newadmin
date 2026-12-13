import { errorMessage, t, type Locale } from "@app/i18n";
import {
  nextTier,
  packageUnitPrice,
  savingPercent,
  tierModeChange,
  type DraftChange,
  type LineDraft,
  type LinePreview,
  type TierMode,
  type TierText,
} from "@app/logic";
import { FieldErrorText, fieldId, invalidProps } from "./DetailsPanel";
import { CloseIcon } from "./DateStrip";
import panels from "./Panels.module.css";
import styles from "./TiersPanel.module.css";
import { currencySymbol, formatPrice } from "./TotalsCard";

export interface TiersPanelProps {
  draft: LineDraft;
  preview: LinePreview;
  serverErrors: Readonly<Record<string, string>>;
  unitLabel: string;
  currency: string;
  onChange(change: DraftChange): void;
  onClose(): void;
  locale: Locale;
}

const MODES: readonly TierMode[] = ["unit", "package"];

export function tierErrors(
  preview: Readonly<Record<string, string>>,
  server: Readonly<Record<string, string>>,
): Record<string, string> {
  const merged = { ...preview, ...server };
  return Object.fromEntries(Object.entries(merged).filter(([field]) => field.startsWith("tiers")));
}

function replaced(tiers: readonly TierText[], index: number, change: Partial<TierText>): TierText[] {
  return tiers.map((tier, position) => (position === index ? { ...tier, ...change } : tier));
}

export function TiersPanel({ draft, preview, serverErrors, unitLabel, currency, onChange, onClose, locale }: TiersPanelProps) {
  const errors = tierErrors(preview.errors, serverErrors);
  const packaged = draft.tierMode === "package";
  const symbol = currencySymbol(locale, currency);
  function remove(index: number) {
    const rest = draft.tiers.filter((_, position) => position !== index);
    onChange(rest.length === 0 ? { tiers: rest, tierMode: "unit" } : { tiers: rest });
    if (rest.length === 0) onClose();
  }
  return (
    <div className={panels.panel}>
      <div className={panels.head}>
        <div className={styles.title}>
          <h3 className={panels.title}>{t(locale, "lines.tiers.title")}</h3>
          <div className={styles.modes} role="group" aria-label={t(locale, "lines.tiers.mode_label")}>
            {MODES.map((mode) => (
              <button
                key={mode}
                type="button"
                className={styles.mode}
                aria-pressed={draft.tierMode === mode}
                onClick={() => onChange(tierModeChange(draft, mode))}
              >
                {mode === "unit" ? t(locale, "lines.tiers.mode_unit", { unit: unitLabel }) : t(locale, "lines.tiers.mode_package")}
              </button>
            ))}
          </div>
        </div>
        <button type="button" className={panels.close} onClick={onClose}>
          {t(locale, "lines.panel.close")}
        </button>
      </div>
      <div className={styles.rows} role="radiogroup" aria-label={t(locale, "lines.tiers.default_choice")}>
        {draft.tiers.map((tier, index) => {
          const selected = preview.appliedTier?.index === index;
          const from = `tiers[${index}].from_quantity`;
          const price = `tiers[${index}].unit_price`;
          const perUnit = packaged ? packageUnitPrice(tier) : undefined;
          const saving = packaged ? undefined : savingPercent(draft.unitPrice, tier.unitPrice);
          return (
            <div key={index} className={selected ? `${styles.row} ${styles.selected}` : styles.row} data-tier={index}>
              <button
                type="button"
                role="radio"
                className={styles.radio}
                aria-checked={selected}
                aria-label={t(locale, "lines.tiers.default_choice")}
                onClick={() => onChange({ quantity: tier.fromQuantity })}
              />
              {packaged ? null : <span className={styles.muted}>{t(locale, "lines.tiers.from")}</span>}
              <input
                id={fieldId(from)}
                className={`${panels.input} ${styles.number}`}
                type="text"
                inputMode="decimal"
                value={tier.fromQuantity}
                aria-label={t(locale, packaged ? "lines.tiers.package_quantity" : "lines.tiers.from_quantity")}
                onChange={(event) => onChange({ tiers: replaced(draft.tiers, index, { fromQuantity: event.target.value }) })}
                {...invalidProps(from, errors[from])}
              />
              <span className={styles.muted}>{unitLabel}</span>
              <span className={styles.price}>
                <span className={styles.symbol} aria-hidden="true">
                  {symbol}
                </span>
                <input
                  id={fieldId(price)}
                  className={`${panels.input} ${styles.number}`}
                  type="text"
                  inputMode="decimal"
                  value={tier.unitPrice}
                  aria-label={t(locale, packaged ? "lines.tiers.package_price" : "lines.tiers.unit_price")}
                  onChange={(event) => onChange({ tiers: replaced(draft.tiers, index, { unitPrice: event.target.value }) })}
                  {...invalidProps(price, errors[price])}
                />
              </span>
              <span className={styles.meta}>
                {perUnit === undefined ? null : (
                  <span className={styles.muted}>
                    {t(locale, "lines.tiers.per_unit", { price: formatPrice(locale, perUnit, currency), unit: unitLabel })}
                  </span>
                )}
                {saving === undefined ? null : <span className={styles.saving}>{t(locale, "lines.tiers.saving", { percent: saving })}</span>}
              </span>
              <button type="button" className={panels.icon} aria-label={t(locale, "lines.tiers.remove")} onClick={() => remove(index)}>
                <CloseIcon className={panels.glyph} />
              </button>
              <FieldErrorText field={from} code={errors[from]} locale={locale} className={panels.error} />
              <FieldErrorText field={price} code={errors[price]} locale={locale} className={panels.error} />
            </div>
          );
        })}
      </div>
      {errors["tiers"] === undefined ? null : (
        <p id={`${fieldId("tiers")}-error`} className={panels.error}>
          {errorMessage(locale, errors["tiers"])}
        </p>
      )}
      <div className={styles.foot}>
        <button type="button" className={panels.link} onClick={() => onChange({ tiers: [...draft.tiers, nextTier(draft)] })}>
          {t(locale, "lines.tiers.add")}
        </button>
      </div>
    </div>
  );
}
