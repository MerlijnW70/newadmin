import { errorMessage, t, type Locale } from "@app/i18n";
import type { DocumentState } from "@app/logic";
import type { MouseEvent, ReactNode, Ref } from "react";
import { FormError } from "../primitives/FormError";
import { Splash } from "../shell/Splash";
import { documentLabel } from "./DocumentList";
import styles from "./DocumentPage.module.css";

export interface DocumentPageProps {
  state: DocumentState;
  listHref: string;
  onLink(event: MouseEvent<HTMLAnchorElement>, href: string): void;
  headingRef?: Ref<HTMLHeadingElement> | undefined;
  locale: Locale;
  children?: ReactNode | undefined;
}

function Body({ state, headingRef, locale, children }: Omit<DocumentPageProps, "listHref" | "onLink">) {
  switch (state.status) {
    case "loading":
      return <Splash label={t(locale, "shell.loading")} />;
    case "not_found":
      return (
        <h1 ref={headingRef} className={styles.title} tabIndex={-1}>
          {t(locale, "documents.not_found")}
        </h1>
      );
    case "error":
      return <FormError message={errorMessage(locale, state.formError)} />;
    case "ready": {
      const { document } = state;
      const kind = documentLabel(locale, "kind", document.kind);
      const number = document.number ?? t(locale, "documents.draft");
      return (
        <>
          <h1 ref={headingRef} className={styles.title} tabIndex={-1}>
            {t(locale, "documents.heading", { kind, number })}
          </h1>
          <dl className={styles.facts}>
            <div className={styles.fact}>
              <dt className={styles.label}>{t(locale, "documents.column.client")}</dt>
              <dd className={styles.value}>{state.clientName}</dd>
            </div>
            <div className={styles.fact}>
              <dt className={styles.label}>{t(locale, "documents.column.status")}</dt>
              <dd className={styles.value}>{documentLabel(locale, "status", document.status)}</dd>
            </div>
          </dl>
          {children}
        </>
      );
    }
  }
}

export function DocumentPage({ state, listHref, onLink, headingRef, locale, children }: DocumentPageProps) {
  return (
    <div className={styles.screen}>
      <a className={styles.back} href={listHref} onClick={(event) => onLink(event, listHref)}>
        {t(locale, "documents.back")}
      </a>
      <Body state={state} headingRef={headingRef} locale={locale}>
        {children}
      </Body>
    </div>
  );
}
