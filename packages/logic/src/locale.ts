import type { components } from "@app/api-client";
import { useSession } from "./session";

export type AccountLocale = components["schemas"]["Locale"];

export interface LocaleSources {
  user?: AccountLocale | undefined;
  organization?: AccountLocale | undefined;
  browser?: AccountLocale | undefined;
  fallback: AccountLocale;
}

export function resolveLocale({ user, organization, browser, fallback }: LocaleSources): AccountLocale {
  return user ?? organization ?? browser ?? fallback;
}

export function useLocale(browser: AccountLocale | undefined, fallback: AccountLocale): AccountLocale {
  const session = useSession();
  if (session.status !== "authenticated") return resolveLocale({ browser, fallback });
  const { account, activeOrganizationId } = session;
  const organization = account.organizations.find(({ id }) => id === activeOrganizationId);
  return resolveLocale({
    user: account.user.locale,
    organization: organization?.default_locale,
    browser,
    fallback,
  });
}
