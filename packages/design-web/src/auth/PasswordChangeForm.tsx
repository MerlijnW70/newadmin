import { errorMessage, t, type Locale } from "@app/i18n";
import { PASSWORD_LIMITS, type ErrorCode, type LogoutView, type PasswordChangeView } from "@app/logic";
import { Button } from "../primitives/Button";
import { FormError } from "../primitives/FormError";
import { TextField } from "../primitives/TextField";
import { AuthLayout } from "./AuthLayout";
import styles from "./Form.module.css";

export interface PasswordChangeFormProps {
  view: PasswordChangeView;
  logout: LogoutView;
  locale: Locale;
  appName: string;
}

const PASSWORD_MISMATCH = "password_mismatch";

function messageOf(locale: Locale, code: ErrorCode): string {
  return code === PASSWORD_MISMATCH ? t(locale, "reset.password_mismatch") : errorMessage(locale, code, PASSWORD_LIMITS);
}

export function PasswordChangeForm({ view, logout, locale, appName }: PasswordChangeFormProps) {
  const messages = (codes: ErrorCode[] = []) => codes.map((code) => messageOf(locale, code));
  return (
    <AuthLayout appName={appName} title={t(locale, "password_change.title")}>
      <p className={styles.text}>{t(locale, "password_change.required_notice")}</p>
      <form
        className={styles.form}
        noValidate
        onSubmit={(event) => {
          event.preventDefault();
          view.submit();
        }}
      >
        <FormError message={view.formError === undefined ? undefined : errorMessage(locale, view.formError, PASSWORD_LIMITS)} />
        <TextField
          id="change-current-password"
          label={t(locale, "password_change.current_label")}
          type="password"
          value={view.values.current}
          onChange={view.setCurrent}
          autoComplete="current-password"
          errors={messages(view.fieldErrors.current)}
          required
        />
        <TextField
          id="change-new-password"
          label={t(locale, "field.new_password")}
          type="password"
          value={view.values.password}
          onChange={view.setPassword}
          autoComplete="new-password"
          errors={messages(view.fieldErrors.password)}
          hint={t(locale, "field.password.hint", PASSWORD_LIMITS)}
          required
        />
        <TextField
          id="change-repeat-password"
          label={t(locale, "field.repeat_password")}
          type="password"
          value={view.values.repeat}
          onChange={view.setRepeat}
          autoComplete="new-password"
          errors={messages(view.fieldErrors.repeat)}
          required
        />
        <Button type="submit" disabled={false} busy={view.submitting}>
          {t(locale, "reset.confirm.submit")}
        </Button>
      </form>
      <form
        className={styles.form}
        onSubmit={(event) => {
          event.preventDefault();
          logout.logout();
        }}
      >
        <FormError message={logout.formError === undefined ? undefined : errorMessage(locale, logout.formError)} />
        <Button type="submit" disabled={false} busy={logout.loggingOut}>
          {t(locale, "shell.sign_out")}
        </Button>
      </form>
    </AuthLayout>
  );
}
