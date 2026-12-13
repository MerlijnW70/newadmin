import { errorMessage, t, type Locale } from "@app/i18n";
import type { ResendVerificationView } from "@app/logic";
import type { ReactNode } from "react";
import { Button } from "../primitives/Button";
import { FormError } from "../primitives/FormError";
import styles from "./SignedIn.module.css";
import { VerifyNotice } from "./VerifyNotice";

export interface SignedInProps {
  appName: string;
  userName: string;
  organizationName: string | undefined;
  locale: Locale;
  onLogout(): void;
  loggingOut: boolean;
  logoutError: string | undefined;
  emailVerified: boolean | undefined;
  resendVerification: ResendVerificationView;
  children?: ReactNode;
}

export function SignedIn({
  appName,
  userName,
  organizationName,
  locale,
  onLogout,
  loggingOut,
  logoutError,
  emailVerified,
  resendVerification,
  children,
}: SignedInProps) {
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
          <FormError message={logoutError === undefined ? undefined : errorMessage(locale, logoutError)} />
          <Button type="submit" disabled={false} busy={loggingOut}>
            {t(locale, "shell.sign_out")}
          </Button>
        </form>
      </header>
      {emailVerified === false ? <VerifyNotice view={resendVerification} locale={locale} /> : null}
      <main className={styles.main}>{children}</main>
    </div>
  );
}
