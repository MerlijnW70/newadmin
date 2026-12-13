import { errorMessage, t, type Locale } from "@app/i18n";
import type { LoginFormView } from "@app/logic";
import { useInvalidFocus } from "../focus";
import { Button } from "../primitives/Button";
import { FormError } from "../primitives/FormError";
import { TextField } from "../primitives/TextField";
import { AuthLayout } from "./AuthLayout";
import styles from "./Form.module.css";

export interface LoginFormProps {
  view: LoginFormView;
  locale: Locale;
  appName: string;
  onSwitchToRegister(): void;
  onForgotPassword(): void;
}

export function LoginForm({ view, locale, appName, onSwitchToRegister, onForgotPassword }: LoginFormProps) {
  const messages = (codes: string[] = []) => codes.map((code) => errorMessage(locale, code));
  const form = useInvalidFocus(view.fieldErrors, view.submit);
  const switchToRegister = (
    <button type="button" className={styles.switch} onClick={onSwitchToRegister}>
      {t(locale, "auth.login.switch_to_register")}
    </button>
  );
  return (
    <AuthLayout appName={appName} title={t(locale, "auth.login.title")} footer={switchToRegister}>
      <form className={styles.form} noValidate {...form}>
        <FormError message={view.formError === undefined ? undefined : errorMessage(locale, view.formError)} />
        <TextField
          id="login-email"
          label={t(locale, "field.email")}
          type="email"
          value={view.values.email}
          onChange={view.setEmail}
          autoComplete="email"
          errors={messages(view.fieldErrors.email)}
          required
        />
        <TextField
          id="login-password"
          label={t(locale, "field.password")}
          type="password"
          value={view.values.password}
          onChange={view.setPassword}
          autoComplete="current-password"
          errors={messages(view.fieldErrors.password)}
          required
        />
        <button type="button" className={styles.switch} onClick={onForgotPassword}>
          {t(locale, "auth.login.forgot_password")}
        </button>
        <Button type="submit" disabled={false} busy={view.submitting} inactive={!view.canSubmit}>
          {t(locale, "auth.login.submit")}
        </Button>
      </form>
    </AuthLayout>
  );
}
