import { errorMessage, t, type Locale } from "@app/i18n";
import type { DocumentLinesView } from "@app/logic";
import { LineClient } from "./LineClient";
import { LineScan } from "./LineScan";
import styles from "./LinesEditor.module.css";
import { LineWrite } from "./LineWrite";
import { TotalsCard } from "./TotalsCard";
import { ViewSwitch } from "./ViewSwitch";

export interface LinesEditorProps {
  view: DocumentLinesView;
  today: string;
  locale: Locale;
}

const COLUMNS = [
  ["lines.column.quantity", false],
  ["lines.column.description", false],
  ["lines.column.price", true],
  ["lines.column.vat", true],
  ["lines.column.net", true],
] as const;

export function LinesEditor({ view, today, locale }: LinesEditorProps) {
  const currency = view.document.currency;
  const select = view.editable ? view.select : undefined;
  return (
    <div className={styles.editor}>
      <div className={styles.toolbar}>
        <ViewSwitch modes={view.modes} mode={view.mode} onChange={view.setMode} locale={locale} />
      </div>
      <div className={styles.live} aria-live="polite" aria-atomic="true">
        {view.notice === undefined ? null : <p className={styles.notice}>{t(locale, "lines.notice.changed")}</p>}
        {view.formError === undefined ? null : (
          <p className={styles.error} role="alert">
            {errorMessage(locale, view.formError)}
          </p>
        )}
      </div>
      <div className={styles.workspace}>
        <section className={styles.main} aria-label={t(locale, `lines.view.${view.mode}`)}>
          <div className={styles.card}>
            <div className={`${styles.grid} ${styles.header}`} aria-hidden="true">
              {COLUMNS.map(([key, end]) => (
                <span key={key} className={end ? `${styles.heading} ${styles.end}` : styles.heading}>
                  {t(locale, key)}
                </span>
              ))}
              <span />
            </div>
            <ul className={styles.lines}>
              {view.rows.map((row, index) => (
                <li key={row.draft.key}>
                  {row.active ? (
                    <LineWrite view={view} row={row} index={index} count={view.rows.length} today={today} locale={locale} />
                  ) : view.mode === "client" ? (
                    <LineClient
                      row={row}
                      docKind={view.docKind}
                      currency={currency}
                      included={view.included.has(row.draft.key)}
                      baseQuantity={view.document.lines.find((line) => line.id === row.draft.id)?.quantity ?? row.draft.quantity}
                      onToggle={view.toggleIncluded}
                      onChoose={view.chooseQuantity}
                      locale={locale}
                    />
                  ) : (
                    <LineScan row={row} docKind={view.docKind} currency={currency} onSelect={select} locale={locale} />
                  )}
                </li>
              ))}
            </ul>
          </div>
        </section>
        <aside className={styles.aside}>
          <TotalsCard totals={view.totals} docKind={view.docKind} currency={currency} locale={locale} />
        </aside>
      </div>
    </div>
  );
}
