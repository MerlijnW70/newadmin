import { messages } from "@app/i18n";
import type {
  ClientOptionsView,
  CreateDocumentView,
  DocumentKind,
  DocumentListView,
  DocumentState,
  DocumentStatus,
  DocumentSummary,
  LinesDocument,
} from "@app/logic";
import { cleanup, render, screen, within } from "@testing-library/react";
import { userEvent } from "@testing-library/user-event";
import { createRef, type MouseEvent } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import listStyles from "../src/documents/DocumentList.module.css";
import { DocumentList, DocumentPage, kindLabel, NewDocumentActions, NewDocumentForm, statusLabel } from "../src/index";

afterEach(cleanup);

const en = messages.en;
const nl = messages.nl;

function summary(id: string, overrides: Partial<DocumentSummary> = {}): DocumentSummary {
  return {
    id,
    kind: "invoice",
    status: "draft",
    client_id: "c1",
    client_name: "Voorbeeld BV",
    locale: "nl",
    currency: "EUR",
    payable: "0.00",
    number: null,
    issue_date: null,
    related_document_id: null,
    created_at: "2026-01-05T10:00:00Z",
    updated_at: "2026-01-05T10:00:00Z",
    ...overrides,
  };
}

const THREE = [
  summary("d-draft", { kind: "quote", payable: "1234567.89" }),
  summary("d-issued", { status: "issued", number: "F-2026-0001", issue_date: "2026-03-02", payable: "121.00", client_name: "Zonnig BV" }),
  summary("d-imported", { status: "imported", number: "F-2025-0099", issue_date: "2025-12-31", payable: "-50.5", currency: "USD" }),
];

function listView(overrides: Partial<DocumentListView> = {}): DocumentListView {
  return { status: "ready", documents: THREE, hasMore: false, loadingMore: false, formError: undefined, loadMore: vi.fn(), ...overrides };
}

function renderList(view: DocumentListView, locale: "en" | "nl" = "en") {
  const onFilter = vi.fn();
  const onLink = vi.fn((event: MouseEvent<HTMLAnchorElement>, _href: string) => event.preventDefault());
  const headingRef = createRef<HTMLHeadingElement>();
  const result = render(
    <DocumentList
      view={view}
      filter="all"
      onFilter={onFilter}
      hrefOf={(id) => `/documents/${id}`}
      onLink={onLink}
      headingRef={headingRef}
      locale={locale}
    >
      <p>actions here</p>
    </DocumentList>,
  );
  return { ...result, onFilter, onLink, headingRef };
}

function cells(row: HTMLElement): string[] {
  return within(row).getAllByRole("cell").map((cell) => cell.textContent ?? "");
}

describe("DocumentList (E1)", () => {
  it("shows one row per document with the number or Draft, kind, client, status, date and full amount", () => {
    const { headingRef } = renderList(listView());
    const heading = screen.getByRole("heading", { level: 1, name: en["documents.title"] });
    expect(heading).toBe(headingRef.current);
    expect(heading.getAttribute("tabindex")).toBe("-1");
    expect(screen.getByRole("columnheader", { name: en["documents.column.amount"] }).className).toBe(`${listStyles.heading} ${listStyles.amount}`);
    expect(screen.getAllByRole("columnheader").map((header) => header.textContent)).toEqual([
      "Number",
      "Type",
      "Client",
      "Status",
      "Issue date",
      "Amount",
    ]);
    const rows = screen.getAllByRole("row").slice(1);
    expect(rows.map(cells)).toEqual([
      ["Draft", "Quote", "Voorbeeld BV", "Draft", "", "€1,234,567.89"],
      ["F-2026-0001", "Invoice", "Zonnig BV", "Issued", "2 Mar 2026", "€121.00"],
      ["F-2025-0099", "Invoice", "Voorbeeld BV", "Imported", "31 Dec 2025", "-US$50.50"],
    ]);
    const draft = within(rows[0] as HTMLElement).getByRole("link", { name: en["documents.draft"] });
    expect(draft.getAttribute("href")).toBe("/documents/d-draft");
    expect(within(rows[1] as HTMLElement).getByRole("link").getAttribute("href")).toBe("/documents/d-issued");
    expect(screen.getByText("actions here")).toBeTruthy();
    expect(screen.queryByRole("button", { name: en["documents.load_more"] })).toBeNull();
  });

  it("formats in Dutch", () => {
    renderList(listView({ documents: [THREE[1] as DocumentSummary] }), "nl");
    const row = screen.getAllByRole("row")[1] as HTMLElement;
    expect(cells(row)).toEqual(["F-2026-0001", "Factuur", "Zonnig BV", "Uitgegeven", "2 mrt 2026", "€\u00a0121,00"]);
    expect(screen.getByRole("heading", { level: 1 }).textContent).toBe(nl["documents.title"]);
  });

  it("hands a click on a number to onLink with the row's href", async () => {
    const { onLink } = renderList(listView());
    await userEvent.setup().click(screen.getByRole("link", { name: "F-2026-0001" }));
    expect(onLink).toHaveBeenCalledTimes(1);
    expect(onLink.mock.calls[0]?.[1]).toBe("/documents/d-issued");
  });

  it("shows the loading splash, the empty state and the error", () => {
    const { rerender } = renderList(listView({ status: "loading", documents: [] }));
    expect(screen.getByRole("status").textContent).toBe(en["shell.loading"]);
    expect(screen.queryByRole("table")).toBeNull();
    const props = { filter: "all" as const, onFilter: vi.fn(), hrefOf: (id: string) => id, onLink: vi.fn(), locale: "en" as const };
    rerender(<DocumentList view={listView({ documents: [] })} {...props} />);
    expect(screen.getByText(en["documents.empty"])).toBeTruthy();
    expect(screen.queryByRole("status")).toBeNull();
    expect(screen.queryByRole("table")).toBeNull();
    rerender(<DocumentList view={listView({ status: "error", documents: [], formError: "forbidden" })} {...props} />);
    expect(screen.getByText(en["error.forbidden"]).closest("[aria-live]")?.getAttribute("aria-live")).toBe("polite");
    expect(screen.queryByText(en["documents.empty"])).toBeNull();
    expect(screen.queryByRole("table")).toBeNull();
  });

  it("labels every kind and status of the contract", () => {
    const kinds: Record<DocumentKind, string> = { quote: "Quote", invoice: "Invoice", credit_note: "Credit note" };
    for (const [kind, text] of Object.entries(kinds)) expect(kindLabel("en", kind as DocumentKind)).toBe(text);
    const statuses: Record<DocumentStatus, string> = {
      draft: "Concept",
      sent: "Verzonden",
      accepted: "Geaccepteerd",
      declined: "Afgewezen",
      issued: "Uitgegeven",
      imported: "Geïmporteerd",
    };
    for (const [status, text] of Object.entries(statuses)) {
      expect(statusLabel("nl", status as DocumentStatus)).toBe(text);
    }
  });
});

describe("DocumentList filter and paging (E2)", () => {
  it("offers all, quotes and invoices and reports the choice", async () => {
    const { onFilter } = renderList(listView());
    const select = screen.getByLabelText(en["documents.filter"]);
    expect(within(select).getAllByRole("option").map((option) => [option.getAttribute("value"), option.textContent])).toEqual([
      ["all", "All"],
      ["quote", "Quotes"],
      ["invoice", "Invoices"],
    ]);
    await userEvent.setup().selectOptions(select, en["documents.filter.invoice"]);
    expect(onFilter).toHaveBeenCalledWith("invoice");
  });

  it("shows load more when there are more pages and calls loadMore", async () => {
    const view = listView({ hasMore: true, loadingMore: true });
    renderList(view);
    const button = screen.getByRole("button", { name: en["documents.load_more"] });
    expect(button.getAttribute("aria-busy")).toBe("true");
    cleanup();
    const ready = listView({ hasMore: true });
    renderList(ready);
    await userEvent.setup().click(screen.getByRole("button", { name: en["documents.load_more"] }));
    expect(ready.loadMore).toHaveBeenCalledTimes(1);
  });
});

function clientsView(overrides: Partial<ClientOptionsView> = {}): ClientOptionsView {
  return {
    status: "ready",
    clients: [
      { id: "c1", name: "Voorbeeld BV" },
      { id: "c2", name: "Zonnig BV" },
    ],
    formError: undefined,
    ...overrides,
  };
}

function createView(overrides: Partial<CreateDocumentView> = {}): CreateDocumentView {
  return { creating: false, formError: undefined, fieldErrors: {}, create: vi.fn(async () => "d9"), ...overrides };
}

describe("NewDocument (E3)", () => {
  it("offers a new quote and a new invoice", async () => {
    const onOpen = vi.fn();
    render(
      <NewDocumentActions onOpen={onOpen} locale="nl">
        <p>form here</p>
      </NewDocumentActions>,
    );
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: nl["documents.new_quote"] }));
    await user.click(screen.getByRole("button", { name: nl["documents.new_invoice"] }));
    expect(onOpen.mock.calls).toEqual([["quote"], ["invoice"]]);
    expect(screen.getByText("form here")).toBeTruthy();
  });

  it("creates one quote for the chosen client and hands over the new id", async () => {
    const create = createView();
    const onCreated = vi.fn();
    render(<NewDocumentForm kind="quote" clients={clientsView()} create={create} onCreated={onCreated} locale="en" />);
    const form = screen.getByRole("form", { name: en["documents.new_quote"] });
    const select = within(form).getByLabelText(en["documents.form.client"]);
    expect(select.hasAttribute("required")).toBe(true);
    expect(within(select).getAllByRole("option").map((option) => option.textContent)).toEqual([
      en["documents.form.choose"],
      "Voorbeeld BV",
      "Zonnig BV",
    ]);
    const user = userEvent.setup();
    await user.selectOptions(select, "Voorbeeld BV");
    await user.click(within(form).getByRole("button", { name: en["documents.form.create"] }));
    expect(create.create).toHaveBeenCalledTimes(1);
    expect(create.create).toHaveBeenCalledWith("quote", "c1");
    await vi.waitFor(() => expect(onCreated).toHaveBeenCalledWith("d9"));
  });

  it("asks for a client before creating and clears the error on choice", async () => {
    const create = createView();
    render(<NewDocumentForm kind="invoice" clients={clientsView()} create={create} onCreated={vi.fn()} locale="en" />);
    const select = screen.getByLabelText(en["documents.form.client"]);
    expect(screen.getByRole("heading", { level: 2 }).textContent).toBe(en["documents.new_invoice"]);
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: en["documents.form.create"] }));
    expect(create.create).not.toHaveBeenCalled();
    expect(select.getAttribute("aria-invalid")).toBe("true");
    const describedBy = select.getAttribute("aria-describedby") ?? "";
    expect(document.getElementById(describedBy)?.textContent).toBe(en["error.required"]);
    await user.selectOptions(select, "Zonnig BV");
    expect(select.hasAttribute("aria-invalid")).toBe(false);
    expect(select.hasAttribute("aria-describedby")).toBe(false);
  });

  it("does not hand over an id when creating fails and shows the errors", async () => {
    const onCreated = vi.fn();
    const create = createView({
      create: vi.fn(async () => undefined),
      fieldErrors: { client: ["client_archived", "unknown_client"] },
      formError: "forbidden",
    });
    render(<NewDocumentForm kind="invoice" clients={clientsView()} create={create} onCreated={onCreated} locale="en" />);
    const select = screen.getByLabelText(en["documents.form.client"]);
    const describedBy = select.getAttribute("aria-describedby") ?? "";
    expect(document.getElementById(describedBy)?.textContent).toBe(`${en["error.client_archived"]} ${en["error.unknown_client"]}`);
    expect(screen.getByText(en["error.forbidden"]).closest("[aria-live]")).toBeTruthy();
    const user = userEvent.setup();
    await user.selectOptions(select, "Zonnig BV");
    await user.click(screen.getByRole("button", { name: en["documents.form.create"] }));
    await vi.waitFor(() => expect(create.create).toHaveBeenCalledWith("invoice", "c2"));
    await Promise.resolve();
    expect(onCreated).not.toHaveBeenCalled();
  });

  it("shows the client list error and a busy create button", () => {
    render(
      <NewDocumentForm
        kind="quote"
        clients={clientsView({ formError: "unavailable" })}
        create={createView({ creating: true })}
        onCreated={vi.fn()}
        locale="en"
      />,
    );
    expect(screen.getByText(en["error.unavailable"])).toBeTruthy();
    expect(screen.getByRole("button", { name: en["documents.form.create"] }).getAttribute("aria-busy")).toBe("true");
  });
});

describe("NewDocument without clients (E4)", () => {
  it("says there are no clients and disables create", async () => {
    const create = createView();
    render(<NewDocumentForm kind="quote" clients={clientsView({ clients: [] })} create={create} onCreated={vi.fn()} locale="nl" />);
    expect(screen.getByText(nl["documents.form.no_clients"])).toBeTruthy();
    expect(screen.queryByRole("combobox")).toBeNull();
    const button = screen.getByRole("button", { name: nl["documents.form.create"] });
    expect(button.hasAttribute("disabled")).toBe(true);
    await userEvent.setup().click(button);
    expect(create.create).not.toHaveBeenCalled();
  });

  it("disables create while the clients load", () => {
    render(<NewDocumentForm kind="quote" clients={clientsView({ status: "loading", clients: [] })} create={createView()} onCreated={vi.fn()} locale="en" />);
    expect(screen.queryByText(en["documents.form.no_clients"])).toBeNull();
    expect(screen.getByRole("button", { name: en["documents.form.create"] }).hasAttribute("disabled")).toBe(true);
  });
});

function issued(): LinesDocument {
  return {
    id: "d1",
    kind: "invoice",
    status: "issued",
    number: "F-2026-0001",
    client_id: "c1",
    locale: "en",
    currency: "EUR",
    discount_basis_points: null,
    lines: [],
    totals: { lines_net: "0.00", allowance_total: "0.00", tax_exclusive: "0.00", vat_total: "0.00", payable: "0.00", breakdown: [] },
    optional_lines_net: "0.00",
    credit_notes: [],
    created_at: "2026-01-05T10:00:00Z",
    updated_at: "2026-01-05T10:00:00Z",
    version: 1,
  };
}

function renderPage(state: DocumentState, locale: "en" | "nl" = "en") {
  const onLink = vi.fn((event: MouseEvent<HTMLAnchorElement>, _href: string) => event.preventDefault());
  const headingRef = createRef<HTMLHeadingElement>();
  const result = render(
    <DocumentPage state={state} listHref="/documents" onLink={onLink} headingRef={headingRef} locale={locale}>
      <p>editor here</p>
    </DocumentPage>,
  );
  return { ...result, onLink, headingRef };
}

describe("DocumentPage", () => {
  it("shows the back link, the kind and number, the client, the status and the editor", async () => {
    const { onLink, headingRef } = renderPage({ status: "ready", document: issued(), clientName: "Voorbeeld BV" });
    const heading = screen.getByRole("heading", { level: 1 });
    expect(heading.textContent).toBe("Invoice F-2026-0001");
    expect(heading).toBe(headingRef.current);
    expect(heading.getAttribute("tabindex")).toBe("-1");
    expect(screen.getAllByRole("term").map((term) => term.textContent)).toEqual([en["documents.column.client"], en["documents.column.status"]]);
    expect(screen.getAllByRole("definition").map((value) => value.textContent)).toEqual(["Voorbeeld BV", "Issued"]);
    expect(screen.getByText("editor here")).toBeTruthy();
    const back = screen.getByRole("link", { name: en["documents.back"] });
    expect(back.getAttribute("href")).toBe("/documents");
    await userEvent.setup().click(back);
    expect(onLink.mock.calls[0]?.[1]).toBe("/documents");
  });

  it("calls a draft Draft in its heading", () => {
    renderPage({ status: "ready", document: { ...issued(), kind: "quote", status: "draft", number: null }, clientName: "Voorbeeld BV" }, "nl");
    expect(screen.getByRole("heading", { level: 1 }).textContent).toBe("Offerte Concept");
    expect(screen.getAllByRole("definition").map((value) => value.textContent)).toEqual(["Voorbeeld BV", "Concept"]);
  });

  it("shows the splash while loading", () => {
    renderPage({ status: "loading" });
    expect(screen.getByRole("status").textContent).toBe(en["shell.loading"]);
    expect(screen.queryByRole("heading")).toBeNull();
    expect(screen.queryByText("editor here")).toBeNull();
    expect(screen.getByRole("link", { name: en["documents.back"] })).toBeTruthy();
  });

  it("shows the not-found message as the heading with the back link", () => {
    const { headingRef } = renderPage({ status: "not_found" });
    const heading = screen.getByRole("heading", { level: 1 });
    expect(heading.textContent).toBe(en["documents.not_found"]);
    expect(heading).toBe(headingRef.current);
    expect(heading.getAttribute("tabindex")).toBe("-1");
    expect(screen.getByRole("link", { name: en["documents.back"] })).toBeTruthy();
    expect(screen.queryByText("editor here")).toBeNull();
  });

  it("announces other errors", () => {
    renderPage({ status: "error", formError: "forbidden" });
    expect(screen.getByText(en["error.forbidden"]).closest("[aria-live]")?.getAttribute("aria-live")).toBe("polite");
    expect(screen.queryByRole("heading")).toBeNull();
    expect(screen.queryByText("editor here")).toBeNull();
  });
});
