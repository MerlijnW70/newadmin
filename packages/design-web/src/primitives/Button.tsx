import type { ReactNode } from "react";
import styles from "./Button.module.css";

export interface ButtonProps {
  type: "submit" | "button";
  disabled: boolean;
  busy: boolean;
  inactive?: boolean;
  variant?: "primary" | "secondary";
  children: ReactNode;
}

export function Button({ type, disabled, busy, inactive = false, variant = "primary", children }: ButtonProps) {
  const held = busy || inactive;
  return (
    <button
      className={variant === "secondary" ? `${styles.button} ${styles.secondary}` : styles.button}
      type={type}
      disabled={disabled}
      aria-disabled={held ? true : undefined}
      aria-busy={busy ? true : undefined}
      onClick={(event) => {
        if (held) event.preventDefault();
      }}
    >
      {children}
    </button>
  );
}
