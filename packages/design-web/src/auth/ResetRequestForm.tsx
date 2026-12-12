import { errorMessage, t, type Locale } from "@app/i18n";
import type { ResetRequestView } from "@app/logic";
import { Button } from "../primitives/Button";
import { FormError } from "../primitives/FormError";
import { TextField } from "../primitives/TextField";
import { AuthLayout } from "./AuthLayout";
import styles from "./Form.module.css";

export interface ResetRequestFormProps {
  view: ResetRequestView;
  locale: Locale;
  appName: string;
  onBackToLogin(): void;
}

export function ResetRequestForm({ view, locale, appName, onBackToLogin }: ResetRequestFormProps) {
  const backToLogin = (
    <button type="button" className={styles.switch} onClick={onBackToLogin}>
      {t(locale, "auth.back_to_login")}
    </button>
  );
  return (
    <AuthLayout appName={appName} title={t(locale, "reset.request.title")} footer={backToLogin}>
      {view.sent ? (
        <p className={styles.text} role="status">
          {t(locale, "reset.request.sent")}
        </p>
      ) : (
        <form
          className={styles.form}
          noValidate
          onSubmit={(event) => {
            event.preventDefault();
            view.submit();
          }}
        >
          <FormError message={view.formError === undefined ? undefined : errorMessage(locale, view.formError)} />
          <TextField
            id="reset-email"
            label={t(locale, "field.email")}
            type="email"
            value={view.email}
            onChange={view.setEmail}
            autoComplete="email"
            errors={(view.fieldErrors.email ?? []).map((code) => errorMessage(locale, code))}
            required
          />
          <Button type="submit" disabled={false} busy={view.submitting}>
            {t(locale, "reset.request.submit")}
          </Button>
        </form>
      )}
    </AuthLayout>
  );
}
