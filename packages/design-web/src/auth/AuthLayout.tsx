import { useEffect, type ReactNode } from "react";
import styles from "./AuthLayout.module.css";

export interface AuthLayoutProps {
  appName: string;
  title: string;
  children: ReactNode;
  footer?: ReactNode;
}

export function AuthLayout({ appName, title, children, footer }: AuthLayoutProps) {
  useEffect(() => {
    document.title = `${title} · ${appName}`;
  }, [title, appName]);
  return (
    <main className={styles.page}>
      <section className={styles.card}>
        <header className={styles.header}>
          <p className={styles.appName}>{appName}</p>
          <h1 className={styles.title}>{title}</h1>
        </header>
        {children}
        {footer === undefined ? null : <footer className={styles.footer}>{footer}</footer>}
      </section>
    </main>
  );
}
