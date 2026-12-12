import { t, type Locale, type MessageKey } from "@app/i18n";
import type { VerifyEmailStatus, VerifyEmailView } from "@app/logic";
import { Button } from "../primitives/Button";
import { AuthLayout } from "./AuthLayout";
import styles from "./Form.module.css";

export interface VerifyEmailResultProps {
  view: VerifyEmailView;
  locale: Locale;
  appName: string;
}

const STATUS_KEYS: Record<VerifyEmailStatus, MessageKey> = {
  verifying: "verify.verifying",
  verified: "verify.verified",
  invalid: "verify.invalid",
  error: "error.unavailable",
};

const ROLES: Record<VerifyEmailStatus, "status" | "alert"> = {
  verifying: "status",
  verified: "status",
  invalid: "alert",
  error: "alert",
};

export function VerifyEmailResult({ view, locale, appName }: VerifyEmailResultProps) {
  return (
    <AuthLayout appName={appName} title={t(locale, "verify.title")}>
      <p className={styles.text} role={ROLES[view.status]}>
        {t(locale, STATUS_KEYS[view.status])}
      </p>
      <form
        className={styles.form}
        onSubmit={(event) => {
          event.preventDefault();
          view.continueToApp();
        }}
      >
        <Button type="submit" disabled={false} busy={view.status === "verifying"}>
          {t(locale, "verify.continue")}
        </Button>
      </form>
    </AuthLayout>
  );
}
