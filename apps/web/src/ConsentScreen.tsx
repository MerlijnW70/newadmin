import { ConsentForm } from "@app/design-web";
import type { Locale } from "@app/i18n";
import { useOauthConsent } from "@app/logic";

export interface ConsentScreenProps {
  locale: Locale;
  appName: string;
  requestId: string | null;
}

function navigate(url: string) {
  window.location.assign(url);
}

export function ConsentScreen({ locale, appName, requestId }: ConsentScreenProps) {
  const view = useOauthConsent(requestId, { navigate });
  return <ConsentForm view={view} locale={locale} appName={appName} />;
}
