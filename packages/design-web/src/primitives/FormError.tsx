import styles from "./FormError.module.css";

export interface FormErrorProps {
  message?: string | undefined;
}

export function FormError({ message }: FormErrorProps) {
  if (message === undefined) return null;
  return (
    <p role="alert" className={styles.alert}>
      {message}
    </p>
  );
}
