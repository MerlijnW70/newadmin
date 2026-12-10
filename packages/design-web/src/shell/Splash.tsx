import styles from "./Splash.module.css";

export interface SplashProps {
  label: string;
}

export function Splash({ label }: SplashProps) {
  return (
    <div className={styles.splash} role="status" aria-live="polite">
      <p className={styles.label}>{label}</p>
    </div>
  );
}
