import { errorMessage, t, type Locale } from "@app/i18n";
import type { ClientOptionsView, CreateDocumentView, NewDocumentKind } from "@app/logic";
import { useState, type ReactNode } from "react";
import { Button } from "../primitives/Button";
import { FormError } from "../primitives/FormError";
import styles from "./NewDocument.module.css";

export interface NewDocumentActionsProps {
  onOpen(kind: NewDocumentKind): void;
  locale: Locale;
  children?: ReactNode;
}

export interface NewDocumentFormProps {
  kind: NewDocumentKind;
  clients: ClientOptionsView;
  create: CreateDocumentView;
  onCreated(id: string): void;
  locale: Locale;
}

const KINDS: readonly NewDocumentKind[] = ["quote", "invoice"];
const SELECT_ID = "new-document-client";
const ERROR_ID = `${SELECT_ID}-error`;
const TITLE_ID = "new-document-title";

export function NewDocumentActions({ onOpen, locale, children }: NewDocumentActionsProps) {
  return (
    <div className={styles.block}>
      <div className={styles.actions}>
        {KINDS.map((kind) => (
          <form
            key={kind}
            className={styles.action}
            onSubmit={(event) => {
              event.preventDefault();
              onOpen(kind);
            }}
          >
            <Button type="submit" disabled={false} busy={false} variant="secondary">
              {t(locale, `documents.new_${kind}`)}
            </Button>
          </form>
        ))}
      </div>
      {children}
    </div>
  );
}

export function NewDocumentForm({ kind, clients, create, onCreated, locale }: NewDocumentFormProps) {
  const [clientId, setClientId] = useState("");
  const [missing, setMissing] = useState(false);
  const none = clients.status === "ready" && clients.clients.length === 0;
  const codes = missing ? ["required"] : (create.fieldErrors.client ?? []);
  const formError = create.formError ?? clients.formError;
  return (
    <form
      className={styles.form}
      aria-labelledby={TITLE_ID}
      noValidate
      onSubmit={(event) => {
        event.preventDefault();
        setMissing(clientId === "");
        if (clientId === "") return;
        void create.create(kind, clientId).then((id) => {
          if (id !== undefined) onCreated(id);
        });
      }}
    >
      <h2 id={TITLE_ID} className={styles.title}>
        {t(locale, `documents.new_${kind}`)}
      </h2>
      {none ? (
        <p className={styles.text}>{t(locale, "documents.form.no_clients")}</p>
      ) : (
        <div className={styles.field}>
          <label className={styles.label} htmlFor={SELECT_ID}>
            {t(locale, "documents.form.client")}
          </label>
          <select
            id={SELECT_ID}
            className={styles.select}
            required
            value={clientId}
            aria-invalid={codes.length > 0 ? true : undefined}
            aria-describedby={codes.length > 0 ? ERROR_ID : undefined}
            onChange={(event) => {
              setClientId(event.target.value);
              setMissing(false);
            }}
          >
            <option value="">{t(locale, "documents.form.choose")}</option>
            {clients.clients.map((client) => (
              <option key={client.id} value={client.id}>
                {client.name}
              </option>
            ))}
          </select>
          {codes.length > 0 ? (
            <p id={ERROR_ID} className={styles.error}>
              {codes.map((code) => errorMessage(locale, code)).join(" ")}
            </p>
          ) : null}
        </div>
      )}
      <FormError message={formError === undefined ? undefined : errorMessage(locale, formError)} />
      <Button type="submit" disabled={clients.status !== "ready" || none} busy={create.creating}>
        {t(locale, "documents.form.create")}
      </Button>
    </form>
  );
}
