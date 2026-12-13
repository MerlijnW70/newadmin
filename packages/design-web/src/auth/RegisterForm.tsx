import { errorMessage, t, type Locale } from "@app/i18n";
import { PASSWORD_LIMITS, type RegisterFormView } from "@app/logic";
import { useInvalidFocus } from "../focus";
import { Button } from "../primitives/Button";
import { FormError } from "../primitives/FormError";
import { TextField } from "../primitives/TextField";
import { AuthLayout } from "./AuthLayout";
import styles from "./Form.module.css";

export interface RegisterFormProps {
  view: RegisterFormView;
  locale: Locale;
  appName: string;
  onSwitchToLogin(): void;
}

export function RegisterForm({ view, locale, appName, onSwitchToLogin }: RegisterFormProps) {
  const messages = (codes: string[] = []) => codes.map((code) => errorMessage(locale, code, PASSWORD_LIMITS));
  const form = useInvalidFocus(view.fieldErrors, view.submit);
  const switchToLogin = (
    <button type="button" className={styles.switch} onClick={onSwitchToLogin}>
      {t(locale, "auth.register.switch_to_login")}
    </button>
  );
  if (view.pending) {
    const backToLogin = (
      <button type="button" className={styles.switch} onClick={onSwitchToLogin}>
        {t(locale, "auth.back_to_login")}
      </button>
    );
    return (
      <AuthLayout appName={appName} title={t(locale, "auth.register.pending.title")} footer={backToLogin}>
        <p className={styles.text} role="status">
          {t(locale, "auth.register.pending")}
        </p>
      </AuthLayout>
    );
  }
  return (
    <AuthLayout appName={appName} title={t(locale, "auth.register.title")} footer={switchToLogin}>
      <form className={styles.form} noValidate {...form}>
        <FormError message={view.formError === undefined ? undefined : errorMessage(locale, view.formError, PASSWORD_LIMITS)} />
        <TextField
          id="register-email"
          label={t(locale, "field.email")}
          type="email"
          value={view.values.email}
          onChange={view.setEmail}
          autoComplete="email"
          errors={messages(view.fieldErrors.email)}
          required
        />
        <TextField
          id="register-password"
          label={t(locale, "field.password")}
          type="password"
          value={view.values.password}
          onChange={view.setPassword}
          autoComplete="new-password"
          errors={messages(view.fieldErrors.password)}
          hint={t(locale, "field.password.hint", PASSWORD_LIMITS)}
          required
        />
        <TextField
          id="register-display-name"
          label={t(locale, "field.display_name")}
          type="text"
          value={view.values.displayName}
          onChange={view.setDisplayName}
          autoComplete="name"
          errors={messages(view.fieldErrors.displayName)}
          required
        />
        <TextField
          id="register-organization-name"
          label={t(locale, "field.organization_name")}
          type="text"
          value={view.values.organizationName}
          onChange={view.setOrganizationName}
          autoComplete="organization"
          errors={messages(view.fieldErrors.organizationName)}
          required
        />
        <Button type="submit" disabled={false} busy={view.submitting} inactive={!view.canSubmit}>
          {t(locale, "auth.register.submit")}
        </Button>
      </form>
    </AuthLayout>
  );
}
