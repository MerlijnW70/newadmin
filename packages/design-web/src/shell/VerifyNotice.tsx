import { errorMessage, t, type Locale } from "@app/i18n";
import type { ResendVerificationView } from "@app/logic";
import { Button } from "../primitives/Button";
import { FormError } from "../primitives/FormError";
import styles from "./VerifyNotice.module.css";

export interface VerifyNoticeProps {
  view: ResendVerificationView;
  locale: Locale;
}

export function VerifyNotice({ view, locale }: VerifyNoticeProps) {
  return (
    <section className={styles.notice} aria-label={t(locale, "verify.title")}>
      <p className={styles.text}>{t(locale, "verify.notice")}</p>
      <form
        className={styles.form}
        onSubmit={(event) => {
          event.preventDefault();
          view.resend();
        }}
      >
        <Button type="submit" disabled={false} busy={view.submitting} inactive={view.sent}>
          {t(locale, "verify.notice.resend")}
        </Button>
      </form>
      {view.sent ? (
        <p className={styles.text} role="status">
          {t(locale, "verify.notice.sent")}
        </p>
      ) : null}
      <FormError message={view.formError === undefined ? undefined : errorMessage(locale, view.formError)} />
    </section>
  );
}
