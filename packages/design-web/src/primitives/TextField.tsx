import styles from "./TextField.module.css";

export interface TextFieldProps {
  id: string;
  label: string;
  type: "email" | "password" | "text";
  value: string;
  onChange(value: string): void;
  autoComplete: string;
  errors?: string[];
  hint?: string;
  required?: boolean;
  inputMode?: "numeric";
}

export function TextField({
  id,
  label,
  type,
  value,
  onChange,
  autoComplete,
  errors = [],
  hint,
  required = false,
  inputMode,
}: TextFieldProps) {
  const hintId = `${id}-hint`;
  const errorIds = errors.map((_, index) => `${id}-error-${index}`);
  const describedBy = [...(hint === undefined ? [] : [hintId]), ...errorIds];
  const invalid = errors.length > 0;
  const email = type === "email";
  return (
    <div className={styles.field}>
      <label className={styles.label} htmlFor={id}>
        {label}
      </label>
      <input
        id={id}
        className={styles.input}
        type={type}
        value={value}
        autoComplete={autoComplete}
        required={required}
        inputMode={inputMode}
        autoCapitalize={email ? "none" : undefined}
        autoCorrect={email ? "off" : undefined}
        spellCheck={email ? false : undefined}
        aria-invalid={invalid ? true : undefined}
        aria-describedby={describedBy.length > 0 ? describedBy.join(" ") : undefined}
        onChange={(event) => onChange(event.target.value)}
      />
      {hint === undefined ? null : (
        <p id={hintId} className={styles.hint}>
          {hint}
        </p>
      )}
      {errors.map((error, index) => (
        <p key={errorIds[index]} id={errorIds[index]} className={styles.error}>
          {error}
        </p>
      ))}
    </div>
  );
}
