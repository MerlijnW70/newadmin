import { DocumentList, NewDocumentActions, NewDocumentForm } from "@app/design-web";
import type { Locale } from "@app/i18n";
import { useClientOptions, useCreateDocument, useDocumentList, type DocumentFilter, type NewDocumentKind } from "@app/logic";
import { useState } from "react";
import { documentPath, focusHeading, followLink, navigate } from "./navigation";

interface DocumentsScreenProps {
  locale: Locale;
}

interface OpenFormProps {
  kind: NewDocumentKind;
  locale: Locale;
}

function OpenForm({ kind, locale }: OpenFormProps) {
  const clients = useClientOptions();
  const create = useCreateDocument();
  return (
    <NewDocumentForm kind={kind} clients={clients} create={create} onCreated={(id) => navigate(documentPath(id))} locale={locale} />
  );
}

export function DocumentsScreen({ locale }: DocumentsScreenProps) {
  const [filter, setFilter] = useState<DocumentFilter>("all");
  const [open, setOpen] = useState<NewDocumentKind | undefined>(undefined);
  const view = useDocumentList(filter === "all" ? {} : { kind: filter });
  return (
    <DocumentList
      view={view}
      filter={filter}
      onFilter={setFilter}
      hrefOf={documentPath}
      onLink={followLink}
      headingRef={focusHeading}
      locale={locale}
    >
      <NewDocumentActions onOpen={setOpen} locale={locale}>
        {open === undefined ? null : <OpenForm key={open} kind={open} locale={locale} />}
      </NewDocumentActions>
    </DocumentList>
  );
}
