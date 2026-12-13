import { DocumentPage, LinesEditor } from "@app/design-web";
import type { Locale } from "@app/i18n";
import { businessToday, useAppMeta, useDocument, useDocumentLines, type LinesDocument } from "@app/logic";
import { DOCUMENTS_PATH, focusHeading, followLink } from "./navigation";

interface DocumentScreenProps {
  id: string;
  locale: Locale;
}

interface EditorProps {
  document: LinesDocument;
  locale: Locale;
}

function Editor({ document, locale }: EditorProps) {
  const view = useDocumentLines(document);
  const { businessTimeZone } = useAppMeta();
  return <LinesEditor view={view} today={businessToday(new Date(), businessTimeZone)} locale={locale} />;
}

export function DocumentScreen({ id, locale }: DocumentScreenProps) {
  const state = useDocument(id);
  return (
    <DocumentPage state={state} listHref={DOCUMENTS_PATH} onLink={followLink} headingRef={focusHeading} locale={locale}>
      {state.status === "ready" ? <Editor key={state.document.id} document={state.document} locale={locale} /> : null}
    </DocumentPage>
  );
}
