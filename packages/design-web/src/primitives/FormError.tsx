import styles from "./FormError.module.css";

export interface FormErrorProps {
  message?: string | undefined;
}

export function FormError({ message }: FormErrorProps) {
  return (
    <div className={styles.region} aria-live="polite" aria-atomic="true">
      {message === undefined ? null : <p className={styles.alert}>{message}</p>}
    </div>
  );
}
