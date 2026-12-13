import { PasswordChangeForm, SignedIn, Splash } from "@app/design-web";
import { t, type Locale } from "@app/i18n";
import { useAppMeta, useLogout, usePasswordChange, useResendVerification, useSession } from "@app/logic";
import { useEffect } from "react";
import { AccountLinkScreen, RESET_PASSWORD_PATH, VERIFY_EMAIL_PATH } from "./AccountLinkScreen";
import { AuthScreen } from "./AuthScreen";
import { ConsentScreen } from "./ConsentScreen";

export interface AppProps {
  locale: Locale;
}

const CONSENT_PATH = "/oauth/consent";
const REQUEST_PARAMETER = "request";

export function App({ locale }: AppProps) {
  const session = useSession();
  const meta = useAppMeta();
  const logout = useLogout();
  const resendVerification = useResendVerification();
  const passwordChange = usePasswordChange();
  useEffect(() => {
    if (meta.name !== undefined) document.title = meta.name;
  }, [meta.name]);
  const appName = meta.name ?? t(locale, "shell.app_name_fallback");
  const path = window.location.pathname;
  if (path === VERIFY_EMAIL_PATH || path === RESET_PASSWORD_PATH) {
    return <AccountLinkScreen locale={locale} appName={appName} path={path} />;
  }
  switch (session.status) {
    case "loading":
      return <Splash label={t(locale, "shell.loading")} />;
    case "anonymous":
      return <AuthScreen locale={locale} appName={appName} unavailable={false} />;
    case "error":
      return <AuthScreen locale={locale} appName={appName} unavailable />;
    case "authenticated":
      if (session.passwordChangeRequired === true) {
        return <PasswordChangeForm view={passwordChange} logout={logout} locale={locale} appName={appName} />;
      }
      if (path === CONSENT_PATH) {
        const requestId = new URLSearchParams(window.location.search).get(REQUEST_PARAMETER);
        return <ConsentScreen locale={locale} appName={appName} requestId={requestId} />;
      }
      return (
        <SignedIn
          appName={appName}
          userName={session.account.user.display_name}
          organizationName={
            session.account.organizations.find((organization) => organization.id === session.activeOrganizationId)
              ?.name
          }
          locale={locale}
          onLogout={logout.logout}
          loggingOut={logout.loggingOut}
          logoutError={logout.formError}
          emailVerified={session.emailVerified}
          resendVerification={resendVerification}
        />
      );
  }
}
