import { t, type Locale } from "@app/i18n";
import {
  defaultTiers,
  discountChange,
  UNITS,
  VAT_CHOICES,
  type DocumentLinesView,
  type LineDraft,
  type LineRow,
  type VatKey,
} from "@app/logic";
import { useEffect, type FocusEvent } from "react";
import { CloseIcon, DateStrip } from "./DateStrip";
import { DetailsPanel, FieldErrorText, fieldId, invalidProps } from "./DetailsPanel";
import { LineMenu, type MenuCommand, type MenuItem } from "./LineMenu";
import editor from "./LinesEditor.module.css";
import styles from "./LineWrite.module.css";
import { TiersPanel } from "./TiersPanel";
import { currencySymbol, formatAmount, formatQuantity, formatRate } from "./TotalsCard";

export interface LineWriteProps {
  view: DocumentLinesView;
  row: LineRow;
  index: number;
  count: number;
  today: string;
  locale: Locale;
}

function vatValue(vat: VatKey): string {
  return `${vat.category}:${vat.basisPoints}`;
}

function vatChoices(current: VatKey): readonly VatKey[] {
  return VAT_CHOICES.some((choice) => vatValue(choice) === vatValue(current)) ? VAT_CHOICES : [...VAT_CHOICES, current];
}

function hasDate(draft: LineDraft): boolean {
  return draft.periodStart !== "" || draft.periodEnd !== "" || draft.periodLabel !== "";
}

function packageQuantities(draft: LineDraft): string[] {
  const quantities = draft.tiers.map((tier) => tier.fromQuantity).filter((quantity) => quantity.trim() !== "");
  return quantities.includes(draft.quantity) ? quantities : [draft.quantity, ...quantities];
}

const NO_PERIOD = { periodStart: "", periodEnd: "", periodLabel: "" };

export function LineWrite({ view, row, index, count, today, locale }: LineWriteProps) {
  const { draft, preview } = row;
  const errors = view.fieldErrors;
  const currency = view.document.currency;
  const discount = draft.kind === "discount";
  const quote = view.docKind === "quote";
  const packaged = draft.tierMode === "package" && draft.tiers.length > 0;
  const dated = hasDate(draft) || view.panel === "date";
  const unitLabel = t(locale, `unit.${draft.unit}`);
  const saved = draft.id !== undefined;

  useEffect(() => {
    if (view.focusField !== undefined) document.getElementById(fieldId(view.focusField))?.focus();
  }, [view.focusField]);

  function onBlur(event: FocusEvent<HTMLDivElement>) {
    if (!(event.relatedTarget instanceof Node && event.currentTarget.contains(event.relatedTarget))) view.leave();
  }

  function command(name: MenuCommand) {
    if (name === "tiers") {
      if (draft.tiers.length === 0) view.edit({ tiers: defaultTiers(draft) });
      view.setPanel("tiers");
    } else if (name === "date") {
      view.edit(hasDate(draft) ? NO_PERIOD : { periodStart: today });
      view.setPanel(hasDate(draft) ? undefined : "date");
    } else if (name === "optional") {
      view.edit({ optional: !draft.optional });
    } else if (name === "discount") {
      view.edit(discountChange(draft));
      if (view.panel === "tiers") view.setPanel(undefined);
    } else if (name === "move_up" || name === "move_down") {
      view.move(name === "move_up" ? -1 : 1);
    } else if (name === "duplicate") {
      view.duplicate();
    } else {
      view.remove();
    }
  }

  const options: MenuItem[] = [
    ...(discount ? [] : [{ command: "tiers" as const, checked: draft.tiers.length > 0 }]),
    { command: "date", checked: dated },
    ...(quote && !discount ? [{ command: "optional" as const, checked: draft.optional }] : []),
    { command: "discount", checked: discount },
  ];
  const manage: MenuItem[] = [
    { command: "move_up", disabled: !saved || index === 0 },
    { command: "move_down", disabled: !saved || index === count - 1 },
    { command: "duplicate", disabled: !saved },
    { command: "delete" },
  ];

  return (
    <div className={discount ? `${styles.line} ${styles.discount}` : styles.line} data-kind={draft.kind} onBlur={onBlur}>
      <div className={`${editor.grid} ${styles.cells}`}>
        <div className={`${styles.cell} ${styles.quantity}`}>
          <span className={editor.mobileLabel} aria-hidden="true">
            {t(locale, "lines.column.quantity")}
          </span>
          {packaged ? (
            <select
              id={fieldId("quantity")}
              className={`${styles.input} ${styles.number} ${styles.packageQuantity}`}
              value={draft.quantity}
              aria-label={t(locale, "lines.column.quantity")}
              onChange={(event) => view.edit({ quantity: event.target.value })}
              {...invalidProps("quantity", errors["quantity"])}
            >
              {packageQuantities(draft).map((quantity, index) => (
                <option key={`${index}-${quantity}`} value={quantity}>
                  {formatQuantity(locale, quantity)}
                </option>
              ))}
            </select>
          ) : (
            <input
              id={fieldId("quantity")}
              className={`${styles.input} ${styles.number}`}
              type="text"
              inputMode="decimal"
              value={draft.quantity}
              aria-label={t(locale, "lines.column.quantity")}
              onChange={(event) => view.edit({ quantity: event.target.value })}
              {...invalidProps("quantity", errors["quantity"])}
            />
          )}
          <select
            id={fieldId("unit")}
            className={styles.select}
            value={draft.unit}
            aria-label={t(locale, "lines.field.unit")}
            onChange={(event) => view.edit({ unit: UNITS.find((unit) => unit === event.target.value) ?? draft.unit })}
            {...invalidProps("unit", errors["unit"])}
          >
            {UNITS.map((unit) => (
              <option key={unit} value={unit}>
                {t(locale, `unit.${unit}`)}
              </option>
            ))}
          </select>
        </div>
        <div className={`${styles.cell} ${styles.description}`}>
          <input
            id={fieldId("description")}
            className={`${styles.input} ${styles.title}`}
            type="text"
            value={draft.description}
            aria-label={t(locale, "lines.column.description")}
            placeholder={t(locale, "lines.description.placeholder")}
            onChange={(event) => view.edit({ description: event.target.value })}
            {...invalidProps("description", errors["description"])}
          />
        </div>
        <div className={`${styles.cell} ${styles.end}`}>
          <span className={editor.mobileLabel} aria-hidden="true">
            {t(locale, "lines.column.price")}
          </span>
          {packaged ? (
            <button
              type="button"
              className={styles.packageButton}
              aria-expanded={view.panel === "tiers"}
              onClick={() => view.setPanel(view.panel === "tiers" ? undefined : "tiers")}
            >
              {t(locale, "lines.price.package")}
            </button>
          ) : (
            <span className={styles.price}>
              <span className={styles.symbol} aria-hidden="true">
                {currencySymbol(locale, currency)}
              </span>
              <input
                id={fieldId("unit_price")}
                className={`${styles.input} ${styles.number}`}
                type="text"
                inputMode="decimal"
                value={draft.unitPrice}
                aria-label={t(locale, "lines.column.price")}
                onChange={(event) => view.edit({ unitPrice: event.target.value })}
                {...invalidProps("unit_price", errors["unit_price"])}
              />
            </span>
          )}
        </div>
        <div className={`${styles.cell} ${styles.end}`}>
          <span className={editor.mobileLabel} aria-hidden="true">
            {t(locale, "lines.column.vat")}
          </span>
          <select
            id={fieldId("vat")}
            className={styles.select}
            value={vatValue(draft.vat)}
            aria-label={t(locale, "lines.column.vat")}
            onChange={(event) => view.edit({ vat: vatChoices(draft.vat).find((vat) => vatValue(vat) === event.target.value) ?? draft.vat })}
            {...invalidProps("vat", errors["vat"])}
          >
            {vatChoices(draft.vat).map((vat) => (
              <option key={vatValue(vat)} value={vatValue(vat)}>
                {t(locale, "lines.vat.rate", { rate: formatRate(locale, vat.basisPoints) })}
              </option>
            ))}
          </select>
        </div>
        <div className={`${styles.cell} ${styles.end}`}>
          <span className={editor.mobileLabel} aria-hidden="true">
            {t(locale, "lines.column.net")}
          </span>
          <output id={fieldId("net")} className={styles.net} aria-label={t(locale, "lines.column.net")}>
            {formatAmount(locale, row.net, currency)}
          </output>
        </div>
        <div className={`${styles.cell} ${styles.action}`}>
          <LineMenu options={options} manage={manage} onCommand={command} locale={locale} />
        </div>
      </div>
      <div className={styles.errors}>
        {(["quantity", "unit", "description", "unit_price", "vat", "kind", "optional"] as const).map((field) => (
          <FieldErrorText key={field} field={field} code={errors[field]} locale={locale} className={styles.error} />
        ))}
      </div>
      <div className={styles.under}>
        {dated ? (
          <DateStrip
            draft={draft}
            errors={errors}
            today={today}
            onChange={view.edit}
            onRemove={() => {
              view.edit(NO_PERIOD);
              if (view.panel === "date") view.setPanel(undefined);
            }}
            locale={locale}
          />
        ) : null}
        {draft.optional && quote ? (
          <div className={styles.notice}>
            <span>{t(locale, "lines.optional.notice")}</span>
            <button type="button" className={styles.iconButton} aria-label={t(locale, "lines.optional.remove")} onClick={() => view.edit({ optional: false })}>
              <CloseIcon className={styles.glyph} />
            </button>
          </div>
        ) : null}
        {view.panel === "details" ? (
          <DetailsPanel
            value={draft.details}
            error={errors["details"]}
            onChange={(details) => view.edit({ details })}
            onClose={() => view.setPanel(undefined)}
            locale={locale}
          />
        ) : null}
        {view.panel === "tiers" && !discount ? (
          <TiersPanel
            draft={draft}
            preview={preview}
            serverErrors={errors}
            unitLabel={unitLabel}
            currency={currency}
            onChange={view.edit}
            onClose={() => view.setPanel(undefined)}
            locale={locale}
          />
        ) : null}
        <div className={styles.bar}>
          <button type="button" className={styles.add} onClick={view.add}>
            {t(locale, "lines.action.add")}
          </button>
          <button
            type="button"
            className={styles.toggle}
            aria-pressed={view.panel === "details"}
            onClick={() => view.setPanel(view.panel === "details" ? undefined : "details")}
          >
            {t(locale, "lines.action.details")}
          </button>
          {draft.tiers.length > 0 && !discount ? (
            <span className={styles.chip}>
              <button
                type="button"
                className={styles.toggle}
                aria-pressed={view.panel === "tiers"}
                onClick={() => view.setPanel(view.panel === "tiers" ? undefined : "tiers")}
              >
                {t(locale, "lines.tiers.chip", { count: draft.tiers.length })}
              </button>
              <button
                type="button"
                className={styles.iconButton}
                aria-label={t(locale, "lines.tiers.clear")}
                onClick={() => {
                  view.edit({ tiers: [], tierMode: "unit" });
                  if (view.panel === "tiers") view.setPanel(undefined);
                }}
              >
                <CloseIcon className={styles.glyph} />
              </button>
            </span>
          ) : null}
        </div>
      </div>
    </div>
  );
}
