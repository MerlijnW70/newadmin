import type { ReactNode } from "react";
import styles from "./Button.module.css";

export interface ButtonProps {
  type: "submit" | "button";
  disabled: boolean;
  busy: boolean;
  children: ReactNode;
}

export function Button({ type, disabled, busy, children }: ButtonProps) {
  return (
    <button className={styles.button} type={type} disabled={disabled || busy} aria-busy={busy ? true : undefined}>
      {children}
    </button>
  );
}
