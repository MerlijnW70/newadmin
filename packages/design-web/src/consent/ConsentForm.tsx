import { errorMessage, t, type Locale, type MessageKey } from "@app/i18n";
import type { ConsentScope, ConsentView } from "@app/logic";
import { useEffect, useRef } from "react";
import { AuthLayout } from "../auth/AuthLayout";
import { Button } from "../primitives/Button";
import { FormError } from "../primitives/FormError";
import { TextField } from "../primitives/TextField";
import { Splash } from "../shell/Splash";
import styles from "./ConsentForm.module.css";

export interface ConsentFormProps {
  view: ConsentView;
  locale: Locale;
  appName: string;
}

interface SectionProps {
  view: ConsentView;
  locale: Locale;
}

const SCOPE_KEYS: Record<ConsentScope, MessageKey> = {
  "tools:read": "consent.scope.tools_read",
  "tools:propose": "consent.scope.tools_propose",
};

function formErrorMessage({ view, locale }: SectionProps): string | undefined {
  return view.formError === undefined ? undefined : errorMessage(locale, view.formError);
}

function Organization({ view, locale }: SectionProps) {
  const label = t(locale, "consent.organization");
  const [only] = view.organizations;
  if (view.organizations.length > 1) {
    return (
      <div className={styles.section}>
        <label className={styles.label} htmlFor="consent-organization">
          {label}
        </label>
        <select
          id="consent-organization"
          className={styles.select}
          value={view.selectedOrganizationId}
          onChange={(event) => view.selectOrganization(event.target.value)}
        >
          {view.organizations.map((organization) => (
            <option key={organization.id} value={organization.id}>
              {organization.name}
            </option>
          ))}
        </select>
      </div>
    );
  }
  if (only === undefined) return <p className={styles.text}>{t(locale, "consent.no_organization")}</p>;
  return (
    <div className={styles.section}>
      <p className={styles.label}>{label}</p>
      <p className={styles.text}>{only.name}</p>
    </div>
  );
}

function Tools({ view, locale }: SectionProps) {
  const selected = view.organizations.find((organization) => organization.id === view.selectedOrganizationId);
  if (selected === undefined) return null;
  return (
    <div className={styles.section}>
      <p className={styles.label}>{t(locale, "consent.tools")}</p>
      {selected.tools.length === 0 ? (
        <p className={styles.text}>{t(locale, "consent.no_tools")}</p>
      ) : (
        <ul className={styles.list}>
          {selected.tools.map((tool) => (
            <li key={tool}>
              <code className={styles.code}>{tool}</code>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

function RequestDetails({ view, locale }: SectionProps) {
  return (
    <>
      <dl className={styles.details}>
        <div className={styles.section}>
          <dt className={styles.label}>{t(locale, "consent.client")}</dt>
          <dd className={styles.value}>{view.clientName}</dd>
        </div>
        <div className={styles.section}>
          <dt className={styles.label}>{t(locale, "consent.redirect_host")}</dt>
          <dd className={styles.value}>{view.redirectHost}</dd>
        </div>
      </dl>
      <ul className={styles.list}>
        {view.scopes.map((scope) => (
          <li key={scope} className={styles.text}>
            {t(locale, SCOPE_KEYS[scope])}
          </li>
        ))}
      </ul>
    </>
  );
}

function Decision({ view, locale }: SectionProps) {
  const approveForm = useRef<HTMLFormElement>(null);
  useEffect(() => {
    if (view.needsPassword) approveForm.current?.querySelector<HTMLInputElement>("#consent-password")?.focus();
  }, [view.needsPassword]);
  return (
    <>
      <form
        ref={approveForm}
        className={styles.form}
        noValidate
        onSubmit={(event) => {
          event.preventDefault();
          view.approve();
        }}
      >
        <FormError message={formErrorMessage({ view, locale })} />
        {view.needsPassword ? (
          <TextField
            id="consent-password"
            label={t(locale, "field.password")}
            type="password"
            value={view.password}
            onChange={view.setPassword}
            autoComplete="current-password"
            hint={t(locale, "consent.reauth_hint")}
            required
          />
        ) : null}
        <Button type="submit" disabled={view.selectedOrganizationId === undefined} busy={view.submitting}>
          {t(locale, "consent.approve")}
        </Button>
      </form>
      <form
        className={styles.form}
        noValidate
        onSubmit={(event) => {
          event.preventDefault();
          view.deny();
        }}
      >
        <Button type="submit" disabled={false} busy={view.submitting} variant="secondary">
          {t(locale, "consent.deny")}
        </Button>
      </form>
    </>
  );
}

export function ConsentForm({ view, locale, appName }: ConsentFormProps) {
  switch (view.status) {
    case "loading":
      return <Splash label={t(locale, "shell.loading")} />;
    case "expired":
      return (
        <AuthLayout appName={appName} title={t(locale, "consent.expired")}>
          <p className={styles.text}>{t(locale, "consent.expired_hint")}</p>
        </AuthLayout>
      );
    case "done":
      return (
        <AuthLayout appName={appName} title={t(locale, "consent.title")}>
          <p className={styles.text} role="status">
            {t(locale, "consent.redirecting")}
          </p>
        </AuthLayout>
      );
    case "error":
      return (
        <AuthLayout appName={appName} title={t(locale, "consent.title")}>
          <FormError message={formErrorMessage({ view, locale })} />
        </AuthLayout>
      );
    case "ready":
      return (
        <AuthLayout appName={appName} title={t(locale, "consent.title")}>
          <RequestDetails view={view} locale={locale} />
          <Organization view={view} locale={locale} />
          <Tools view={view} locale={locale} />
          <Decision view={view} locale={locale} />
        </AuthLayout>
      );
  }
}
