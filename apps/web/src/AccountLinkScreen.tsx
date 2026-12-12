import { ResetConfirmForm, ResetRequestForm, VerifyEmailResult } from "@app/design-web";
import type { Locale } from "@app/i18n";
import { takeFragmentToken, usePasswordResetConfirm, usePasswordResetRequest, useVerifyEmail } from "@app/logic";
import { useState } from "react";

export const VERIFY_EMAIL_PATH = "/verify-email";
export const RESET_PASSWORD_PATH = "/reset-password";

const HOME_PATH = "/";

export interface AccountLinkScreenProps {
  locale: Locale;
  appName: string;
  path: typeof VERIFY_EMAIL_PATH | typeof RESET_PASSWORD_PATH;
}

interface LinkProps {
  locale: Locale;
  appName: string;
  token: string | undefined;
}

function navigate(url: string) {
  window.location.assign(url);
}

function VerifyEmailLink({ locale, appName, token }: LinkProps) {
  const view = useVerifyEmail(token, { navigate });
  return <VerifyEmailResult view={view} locale={locale} appName={appName} />;
}

function ResetPasswordLink({ locale, appName, token }: LinkProps) {
  const [requesting, setRequesting] = useState(false);
  const confirm = usePasswordResetConfirm(token, { navigate });
  const request = usePasswordResetRequest();
  if (requesting) {
    return (
      <ResetRequestForm view={request} locale={locale} appName={appName} onBackToLogin={() => navigate(HOME_PATH)} />
    );
  }
  return (
    <ResetConfirmForm view={confirm} locale={locale} appName={appName} onRequestNewLink={() => setRequesting(true)} />
  );
}

export function AccountLinkScreen({ locale, appName, path }: AccountLinkScreenProps) {
  const [token] = useState(() => takeFragmentToken(window.location, window.history));
  if (path === VERIFY_EMAIL_PATH) return <VerifyEmailLink locale={locale} appName={appName} token={token} />;
  return <ResetPasswordLink locale={locale} appName={appName} token={token} />;
}
