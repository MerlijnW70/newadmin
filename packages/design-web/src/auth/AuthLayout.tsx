import type { ReactNode } from "react";
import styles from "./AuthLayout.module.css";

export interface AuthLayoutProps {
  appName: string;
  title: string;
  children: ReactNode;
  footer?: ReactNode;
}

export function AuthLayout({ appName, title, children, footer }: AuthLayoutProps) {
  return (
    <main className={styles.page}>
      <section className={styles.card}>
        <header className={styles.header}>
          <h1 className={styles.appName}>{appName}</h1>
          <h2 className={styles.title}>{title}</h2>
        </header>
        {children}
        {footer === undefined ? null : <footer className={styles.footer}>{footer}</footer>}
      </section>
    </main>
  );
}
