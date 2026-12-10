import { t, type Locale } from "@app/i18n";
import { Button } from "../primitives/Button";
import styles from "./SignedIn.module.css";

export interface SignedInProps {
  appName: string;
  userName: string;
  organizationName: string | undefined;
  locale: Locale;
  onLogout(): void;
  loggingOut: boolean;
}

export function SignedIn({ appName, userName, organizationName, locale, onLogout, loggingOut }: SignedInProps) {
  return (
    <div className={styles.shell}>
      <header className={styles.header}>
        <h1 className={styles.appName}>{appName}</h1>
        <dl className={styles.identity}>
          {organizationName === undefined ? null : (
            <div className={styles.item}>
              <dt className={styles.label}>{t(locale, "shell.organization")}</dt>
              <dd className={styles.value}>{organizationName}</dd>
            </div>
          )}
          <div className={styles.item}>
            <dt className={styles.label}>{t(locale, "shell.user")}</dt>
            <dd className={styles.value}>{userName}</dd>
          </div>
        </dl>
        <form
          className={styles.signOut}
          onSubmit={(event) => {
            event.preventDefault();
            onLogout();
          }}
        >
          <Button type="submit" disabled={false} busy={loggingOut}>
            {t(locale, "shell.sign_out")}
          </Button>
        </form>
      </header>
      <main className={styles.main}>
        <p className={styles.placeholder}>{t(locale, "shell.signed_in")}</p>
      </main>
    </div>
  );
}
