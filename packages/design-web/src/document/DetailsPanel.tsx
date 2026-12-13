import { errorMessage, t, type Locale } from "@app/i18n";
import styles from "./Panels.module.css";

export function fieldId(field: string): string {
  return `line-${field.replace(/[.[\]]+/g, "-").replace(/-$/, "")}`;
}

export function errorId(field: string): string {
  return `${fieldId(field)}-error`;
}

export interface FieldErrorTextProps {
  field: string;
  code: string | undefined;
  locale: Locale;
  className: string | undefined;
}

export function FieldErrorText({ field, code, locale, className }: FieldErrorTextProps) {
  if (code === undefined) return null;
  return (
    <p id={errorId(field)} className={className}>
      {errorMessage(locale, code)}
    </p>
  );
}

export function invalidProps(field: string, code: string | undefined) {
  return code === undefined ? {} : { "aria-invalid": true, "aria-describedby": errorId(field) };
}

export interface DetailsPanelProps {
  value: string;
  error: string | undefined;
  onChange(value: string): void;
  onClose(): void;
  locale: Locale;
}

export function DetailsPanel({ value, error, onChange, onClose, locale }: DetailsPanelProps) {
  return (
    <div className={styles.panel}>
      <div className={styles.head}>
        <label className={styles.title} htmlFor={fieldId("details")}>
          {t(locale, "lines.details.title")}
        </label>
        <button type="button" className={styles.close} onClick={onClose}>
          {t(locale, "lines.panel.close")}
        </button>
      </div>
      <textarea
        id={fieldId("details")}
        className={styles.text}
        rows={3}
        value={value}
        placeholder={t(locale, "lines.details.placeholder")}
        onChange={(event) => onChange(event.target.value)}
        {...invalidProps("details", error)}
      />
      <FieldErrorText field="details" code={error} locale={locale} className={styles.error} />
    </div>
  );
}
