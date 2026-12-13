import { errorMessage, t, type Locale } from "@app/i18n";
import { PASSWORD_LIMITS, type ResetConfirmView } from "@app/logic";
import { useInvalidFocus } from "../focus";
import { Button } from "../primitives/Button";
import { FormError } from "../primitives/FormError";
import { TextField } from "../primitives/TextField";
import { AuthLayout } from "./AuthLayout";
import styles from "./Form.module.css";

export interface ResetConfirmFormProps {
  view: ResetConfirmView;
  locale: Locale;
  appName: string;
  onRequestNewLink(): void;
}

interface ActionProps {
  label: string;
  onClick(): void;
}

const PASSWORD_MISMATCH = "password_mismatch";

function fieldMessages(locale: Locale, codes: string[] = []): string[] {
  return codes.map((code) =>
    code === PASSWORD_MISMATCH ? t(locale, "reset.password_mismatch") : errorMessage(locale, code, PASSWORD_LIMITS),
  );
}

function Action({ label, onClick }: ActionProps) {
  return (
    <form
      className={styles.form}
      onSubmit={(event) => {
        event.preventDefault();
        onClick();
      }}
    >
      <Button type="submit" disabled={false} busy={false}>
        {label}
      </Button>
    </form>
  );
}

function ConfirmFields({ view, locale }: Pick<ResetConfirmFormProps, "view" | "locale">) {
  const form = useInvalidFocus(view.fieldErrors, view.submit);
  return (
    <form className={styles.form} noValidate {...form}>
      <FormError message={view.formError === undefined ? undefined : errorMessage(locale, view.formError, PASSWORD_LIMITS)} />
      <TextField
        id="reset-new-password"
        label={t(locale, "field.new_password")}
        type="password"
        value={view.values.password}
        onChange={view.setPassword}
        autoComplete="new-password"
        errors={fieldMessages(locale, view.fieldErrors.password)}
        hint={t(locale, "field.password.hint", PASSWORD_LIMITS)}
        required
      />
      <TextField
        id="reset-repeat-password"
        label={t(locale, "field.repeat_password")}
        type="password"
        value={view.values.repeat}
        onChange={view.setRepeat}
        autoComplete="new-password"
        errors={fieldMessages(locale, view.fieldErrors.repeat)}
        required
      />
      <Button type="submit" disabled={false} busy={view.submitting}>
        {t(locale, "reset.confirm.submit")}
      </Button>
    </form>
  );
}

export function ResetConfirmForm({ view, locale, appName, onRequestNewLink }: ResetConfirmFormProps) {
  const title = t(locale, "reset.confirm.title");
  switch (view.status) {
    case "done":
      return (
        <AuthLayout appName={appName} title={title}>
          <p className={styles.text} role="status">
            {t(locale, "reset.confirm.done")}
          </p>
          <Action label={t(locale, "auth.login.submit")} onClick={view.signIn} />
        </AuthLayout>
      );
    case "invalid":
      return (
        <AuthLayout appName={appName} title={title}>
          <p className={styles.text} role="alert">
            {t(locale, "reset.confirm.invalid")}
          </p>
          <Action label={t(locale, "reset.request_new_link")} onClick={onRequestNewLink} />
        </AuthLayout>
      );
    case "ready":
      return (
        <AuthLayout appName={appName} title={title}>
          <ConfirmFields view={view} locale={locale} />
        </AuthLayout>
      );
  }
}
