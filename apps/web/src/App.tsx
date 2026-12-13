import { PasswordChangeForm, SignedIn, Splash } from "@app/design-web";
import { DEFAULT_LOCALE, t, type Locale } from "@app/i18n";
import { useAppMeta, useLocale, useLogout, usePasswordChange, useResendVerification, useSession } from "@app/logic";
import { useEffect, type ReactNode } from "react";
import { AccountLinkScreen, RESET_PASSWORD_PATH, VERIFY_EMAIL_PATH } from "./AccountLinkScreen";
import { AuthScreen } from "./AuthScreen";
import { ConsentScreen } from "./ConsentScreen";
import { DocumentScreen } from "./DocumentScreen";
import { DocumentsScreen } from "./DocumentsScreen";
import { routeOf, usePath } from "./navigation";

export interface AppProps {
  locale: Locale;
}

interface NamedScreenProps {
  appName: string;
  children: ReactNode;
}

const CONSENT_PATH = "/oauth/consent";
const REQUEST_PARAMETER = "request";

function NamedScreen({ appName, children }: NamedScreenProps) {
  useEffect(() => {
    document.title = appName;
  }, [appName]);
  return children;
}

export function App({ locale: browserLocale }: AppProps) {
  const session = useSession();
  const meta = useAppMeta();
  const logout = useLogout();
  const resendVerification = useResendVerification();
  const passwordChange = usePasswordChange();
  const path = usePath();
  const locale = useLocale(browserLocale, DEFAULT_LOCALE);
  useEffect(() => {
    document.documentElement.lang = locale;
  }, [locale]);
  const appName = meta.name ?? t(locale, "shell.app_name_fallback");
  if (path === VERIFY_EMAIL_PATH || path === RESET_PASSWORD_PATH) {
    return <AccountLinkScreen locale={locale} appName={appName} path={path} />;
  }
  switch (session.status) {
    case "loading":
      return (
        <NamedScreen key="splash" appName={appName}>
          <Splash label={t(locale, "shell.loading")} />
        </NamedScreen>
      );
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
      const route = routeOf(path);
      return (
        <NamedScreen key="shell" appName={appName}>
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
          >
            {route.screen === "document" ? (
              <DocumentScreen key={route.id} id={route.id} locale={locale} />
            ) : (
              <DocumentsScreen locale={locale} />
            )}
          </SignedIn>
        </NamedScreen>
      );
  }
}
