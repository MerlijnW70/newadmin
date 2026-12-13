import { errorMessage, t, type Locale } from "@app/i18n";
import type { MfaFormView } from "@app/logic";
import { Button } from "../primitives/Button";
import { FormError } from "../primitives/FormError";
import { TextField } from "../primitives/TextField";
import { AuthLayout } from "./AuthLayout";
import styles from "./Form.module.css";

export interface MfaFormProps {
  view: MfaFormView;
  locale: Locale;
  appName: string;
}

export function MfaForm({ view, locale, appName }: MfaFormProps) {
  const errors = (view.fieldErrors.code ?? []).map((code) => errorMessage(locale, code));
  return (
    <AuthLayout appName={appName} title={t(locale, "mfa.title")}>
      <form
        className={styles.form}
        noValidate
        onSubmit={(event) => {
          event.preventDefault();
          view.submit();
        }}
      >
        <FormError message={view.formError === undefined ? undefined : errorMessage(locale, view.formError)} />
        {view.recovery ? (
          <TextField
            id="mfa-recovery"
            label={t(locale, "mfa.recovery_label")}
            type="text"
            value={view.code}
            onChange={view.setCode}
            autoComplete="off"
            errors={errors}
            required
          />
        ) : (
          <TextField
            id="mfa-code"
            label={t(locale, "mfa.code_label")}
            type="text"
            value={view.code}
            onChange={view.setCode}
            autoComplete="one-time-code"
            inputMode="numeric"
            errors={errors}
            required
          />
        )}
        <button type="button" className={styles.switch} onClick={view.toggleRecovery}>
          {t(locale, view.recovery ? "mfa.code_label" : "mfa.use_recovery")}
        </button>
        <Button type="submit" disabled={!view.canSubmit} busy={view.submitting}>
          {t(locale, "mfa.submit")}
        </Button>
      </form>
    </AuthLayout>
  );
}
