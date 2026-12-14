import { errorMessage, formatDate, t, type Locale } from "@app/i18n";
import {
  type DocumentFilter,
  type DocumentKind,
  type DocumentListView,
  type DocumentStatus,
  type DocumentSummary,
} from "@app/logic";
import type { MouseEvent, ReactNode, Ref } from "react";
import { formatAmount } from "../document/TotalsCard";
import { Button } from "../primitives/Button";
import { FormError } from "../primitives/FormError";
import { Splash } from "../shell/Splash";
import styles from "./DocumentList.module.css";

export interface DocumentListProps {
  view: DocumentListView;
  filter: DocumentFilter;
  onFilter(filter: DocumentFilter): void;
  hrefOf(id: string): string;
  onLink(event: MouseEvent<HTMLAnchorElement>, href: string): void;
  headingRef?: Ref<HTMLHeadingElement> | undefined;
  locale: Locale;
  children?: ReactNode;
}

const FILTERS: readonly DocumentFilter[] = ["all", "quote", "invoice"];
const COLUMNS = ["number", "kind", "client", "status", "issue_date", "amount"] as const;

export function kindLabel(locale: Locale, kind: DocumentKind): string {
  return t(locale, `documents.kind.${kind}`);
}

export function statusLabel(locale: Locale, status: DocumentStatus): string {
  return t(locale, `documents.status.${status}`);
}

interface RowProps {
  document: DocumentSummary;
  hrefOf(id: string): string;
  onLink(event: MouseEvent<HTMLAnchorElement>, href: string): void;
  locale: Locale;
}

function Row({ document, hrefOf, onLink, locale }: RowProps) {
  const href = hrefOf(document.id);
  return (
    <tr>
      <td className={styles.cell}>
        <a className={styles.link} href={href} onClick={(event) => onLink(event, href)}>
          {document.number ?? t(locale, "documents.draft")}
        </a>
      </td>
      <td className={styles.cell}>{kindLabel(locale, document.kind)}</td>
      <td className={styles.cell}>{document.client_name}</td>
      <td className={styles.cell}>{statusLabel(locale, document.status)}</td>
      <td className={styles.cell}>{document.issue_date ? formatDate(locale, document.issue_date) : null}</td>
      <td className={`${styles.cell} ${styles.amount}`}>{formatAmount(locale, document.payable, document.currency)}</td>
    </tr>
  );
}

function Table({ view, hrefOf, onLink, locale }: Omit<DocumentListProps, "filter" | "onFilter">) {
  if (view.status === "loading") return <Splash label={t(locale, "shell.loading")} />;
  if (view.status === "error") return null;
  if (view.documents.length === 0) {
    return <p className={styles.empty}>{t(locale, "documents.empty")}</p>;
  }
  return (
    <table className={styles.table}>
      <thead>
        <tr>
          {COLUMNS.map((column) => (
            <th key={column} scope="col" className={column === "amount" ? `${styles.heading} ${styles.amount}` : styles.heading}>
              {t(locale, `documents.column.${column}`)}
            </th>
          ))}
        </tr>
      </thead>
      <tbody>
        {view.documents.map((document) => (
          <Row key={document.id} document={document} hrefOf={hrefOf} onLink={onLink} locale={locale} />
        ))}
      </tbody>
    </table>
  );
}

export function DocumentList({ view, filter, onFilter, hrefOf, onLink, headingRef, locale, children }: DocumentListProps) {
  return (
    <div className={styles.screen}>
      <h1 ref={headingRef} className={styles.title} tabIndex={-1}>
        {t(locale, "documents.title")}
      </h1>
      {children}
      <div className={styles.filter}>
        <label className={styles.label} htmlFor="documents-filter">
          {t(locale, "documents.filter")}
        </label>
        <select
          id="documents-filter"
          className={styles.select}
          value={filter}
          onChange={(event) => onFilter(event.target.value as DocumentFilter)}
        >
          {FILTERS.map((entry) => (
            <option key={entry} value={entry}>
              {t(locale, `documents.filter.${entry}`)}
            </option>
          ))}
        </select>
      </div>
      <FormError message={view.formError === undefined ? undefined : errorMessage(locale, view.formError)} />
      <Table view={view} hrefOf={hrefOf} onLink={onLink} locale={locale} />
      {view.hasMore ? (
        <form
          className={styles.more}
          onSubmit={(event) => {
            event.preventDefault();
            view.loadMore();
          }}
        >
          <Button type="submit" disabled={false} busy={view.loadingMore} variant="secondary">
            {t(locale, "documents.load_more")}
          </Button>
        </form>
      ) : null}
    </div>
  );
}
