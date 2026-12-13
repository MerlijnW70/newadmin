import { t, type Locale } from "@app/i18n";
import type { DraftChange, LineDraft } from "@app/logic";
import { FieldErrorText, fieldId, invalidProps } from "./DetailsPanel";
import styles from "./Panels.module.css";

export interface DateStripProps {
  draft: LineDraft;
  errors: Readonly<Record<string, string>>;
  today: string;
  onChange(change: DraftChange): void;
  onRemove(): void;
  locale: Locale;
}

export function CalendarIcon({ className }: { className: string | undefined }) {
  return (
    <svg className={className} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" aria-hidden="true">
      <rect x="3" y="4" width="18" height="18" rx="2" />
      <path d="M16 2v4M8 2v4M3 10h18" />
    </svg>
  );
}

export function CloseIcon({ className }: { className: string | undefined }) {
  return (
    <svg className={className} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" aria-hidden="true">
      <path strokeLinecap="round" strokeLinejoin="round" d="M6 18L18 6M6 6l12 12" />
    </svg>
  );
}

const FIELDS = ["period.label", "period.start", "period.end", "period"] as const;

export function DateStrip({ draft, errors, today, onChange, onRemove, locale }: DateStripProps) {
  const ranged = draft.periodEnd !== "";
  return (
    <div className={styles.strip}>
      <CalendarIcon className={styles.glyph} />
      <input
        id={fieldId("period.label")}
        className={styles.input}
        type="text"
        value={draft.periodLabel}
        aria-label={t(locale, "lines.date.label")}
        placeholder={t(locale, "lines.date.label_placeholder")}
        onChange={(event) => onChange({ periodLabel: event.target.value })}
        {...invalidProps("period.label", errors["period.label"])}
      />
      <input
        id={fieldId("period.start")}
        className={styles.input}
        type="date"
        value={draft.periodStart}
        aria-label={t(locale, "lines.date.start")}
        onChange={(event) => onChange({ periodStart: event.target.value })}
        {...invalidProps("period.start", errors["period.start"])}
      />
      {ranged ? (
        <input
          id={fieldId("period.end")}
          className={styles.input}
          type="date"
          value={draft.periodEnd}
          aria-label={t(locale, "lines.date.end")}
          onChange={(event) => onChange({ periodEnd: event.target.value })}
          {...invalidProps("period.end", errors["period.end"])}
        />
      ) : (
        <button type="button" className={styles.link} onClick={() => onChange({ periodEnd: draft.periodStart || today })}>
          {t(locale, "lines.date.range")}
        </button>
      )}
      <button type="button" className={styles.icon} aria-label={t(locale, "lines.date.remove")} onClick={onRemove}>
        <CloseIcon className={styles.glyph} />
      </button>
      {FIELDS.map((field) => (
        <FieldErrorText key={field} field={field} code={errors[field]} locale={locale} className={styles.error} />
      ))}
    </div>
  );
}
