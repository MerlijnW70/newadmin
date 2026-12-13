import { createApiClient, type components } from "@app/api-client";
import { messages, type Locale } from "@app/i18n";
import { ApiProvider } from "@app/logic";
import { QueryClient } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { userEvent } from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { App } from "../src/App";
import { documentPath, routeOf } from "../src/navigation";

type Account = components["schemas"]["Account"];
type Document = components["schemas"]["Document"];
type Summary = components["schemas"]["DocumentSummary"];
type Respond = (request: Request) => Response | Promise<Response>;

const en = messages.en;
const SESSION = "GET /api/v1/auth/session";
const META = "GET /api/v1/meta";
const LIST = "GET /api/v1/documents";

const account: Account = {
  user: { id: "u1", email: "owner@example.com", display_name: "Owner Person", locale: "en" },
  organizations: [{ id: "o1", name: "First Org", slug: "first", role: "owner", default_locale: "en" }],
};

function json(status: number, body: unknown): Response {
  return new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
}

function summary(id: string, overrides: Partial<Summary> = {}): Summary {
  return {
    id,
    kind: "quote",
    status: "draft",
    client_id: "c1",
    client_name: "Voorbeeld BV",
    locale: "en",
    currency: "EUR",
    payable: "121.00",
    number: null,
    issue_date: null,
    related_document_id: null,
    created_at: "2026-01-05T10:00:00Z",
    updated_at: "2026-01-05T10:00:00Z",
    ...overrides,
  };
}

function doc(id: string, overrides: Partial<Document> = {}): Document {
  return {
    id,
    kind: "quote",
    status: "draft",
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
    ...overrides,
  };
}

const CLIENT = {
  id: "c1",
  name: "Voorbeeld BV",
  kind: "company",
  address: { street: null, postal_code: null, city: null, country_code: "NL" },
  document_locale: "en",
  payment_term_days: 14,
  created_at: "2026-01-05T10:00:00Z",
  updated_at: "2026-01-05T10:00:00Z",
  version: 1,
};

function renderApp(routes: Record<string, Respond>, locale: Locale = "en") {
  const requests: Request[] = [];
  const known: Record<string, Respond> = {
    [SESSION]: () => json(200, { account, active_organization_id: "o1" }),
    [META]: () => json(200, { name: "Example App", slug: "example-app", version: "1.0.0", business_time_zone: "Europe/Amsterdam" }),
    [LIST]: () => json(200, { documents: [summary("d1")], next_cursor: null }),
    "GET /api/v1/clients/c1": () => json(200, CLIENT),
    ...routes,
  };
  const fetch = async (request: Request): Promise<Response> => {
    requests.push(request);
    const respond = known[`${request.method} ${new URL(request.url).pathname}`];
    if (respond === undefined) throw new Error(`unexpected request ${request.method} ${request.url}`);
    return respond(request);
  };
  const client = createApiClient({ baseUrl: "http://app.test", fetch, getCsrfToken: () => "test-csrf" });
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(
    <ApiProvider client={client} queryClient={queryClient}>
      <App locale={locale} />
    </ApiProvider>,
  );
  const paths = () => requests.map((request) => `${request.method} ${new URL(request.url).pathname}`);
  return { requests, paths };
}

function screenHeading(): HTMLElement {
  return within(screen.getByRole("main")).getByRole("heading", { level: 1 });
}

function tabs(): string[] {
  return screen.getAllByRole("tab").map((tab) => tab.textContent ?? "");
}

beforeEach(() => {
  window.history.replaceState(null, "", "/");
});

afterEach(cleanup);

describe("navigation", () => {
  it("routes the list paths and document paths", () => {
    expect(routeOf("/")).toEqual({ screen: "list" });
    expect(routeOf("/documents")).toEqual({ screen: "list" });
    expect(routeOf("/elsewhere")).toEqual({ screen: "list" });
    expect(routeOf("/documents/d1")).toEqual({ screen: "document", id: "d1" });
    expect(routeOf("/documents/d1/extra")).toEqual({ screen: "list" });
    expect(routeOf("/x/documents/d1")).toEqual({ screen: "list" });
    expect(documentPath("d1")).toBe("/documents/d1");
  });

  it("leaves focus alone on the first load", async () => {
    renderApp({});
    expect(await screen.findByRole("link", { name: en["documents.draft"] })).toBeTruthy();
    expect(screenHeading().textContent).toBe(en["documents.title"]);
    expect(document.activeElement).toBe(document.body);
  });

  it("keeps the browser's behaviour for modified and non-primary clicks", async () => {
    renderApp({});
    const link = await screen.findByRole("link", { name: en["documents.draft"] });
    for (const init of [{ ctrlKey: true }, { metaKey: true }, { shiftKey: true }, { altKey: true }, { button: 1 }]) {
      expect(fireEvent.click(link, init)).toBe(true);
    }
    expect(window.location.pathname).toBe("/");
    expect(screenHeading().textContent).toBe(en["documents.title"]);
  });
});

describe("documents through the app (E5)", () => {
  it("opens a deep link straight into the document with its editor", async () => {
    window.history.replaceState(null, "", "/documents/d1");
    const { paths } = renderApp({ "GET /api/v1/documents/d1": () => json(200, doc("d1")) });
    await waitFor(() => expect(screenHeading().textContent).toBe("Quote Draft"));
    expect(tabs()).toEqual([en["lines.view.scan"], en["lines.view.write"], en["lines.view.client"]]);
    expect(screen.getByRole("tab", { selected: true }).textContent).toBe(en["lines.view.write"]);
    expect(screen.getAllByRole("definition").map((value) => value.textContent)).toContain("Voorbeeld BV");
    expect(paths()).not.toContain(LIST);
    expect(paths()).toContain("GET /api/v1/documents/d1");
  });

  it("goes from the list to a document and back with focus on each heading", async () => {
    renderApp({ "GET /api/v1/documents/d1": () => json(200, doc("d1")) });
    const user = userEvent.setup();
    await user.click(await screen.findByRole("link", { name: en["documents.draft"] }));
    expect(window.location.pathname).toBe("/documents/d1");
    await waitFor(() => expect(screenHeading().textContent).toBe("Quote Draft"));
    expect(document.activeElement).toBe(screenHeading());
    expect(screen.getByRole("tablist")).toBeTruthy();
    await act(async () => {
      window.history.back();
      await new Promise((done) => window.addEventListener("popstate", done, { once: true }));
    });
    expect(window.location.pathname).toBe("/");
    await waitFor(() => expect(screenHeading().textContent).toBe(en["documents.title"]));
    expect(document.activeElement).toBe(screenHeading());
    await user.click(screen.getByRole("link", { name: en["documents.draft"] }));
    await waitFor(() => expect(screenHeading().textContent).toBe("Quote Draft"));
    await user.click(screen.getByRole("link", { name: en["documents.back"] }));
    expect(window.location.pathname).toBe("/documents");
    await waitFor(() => expect(document.activeElement).toBe(screenHeading()));
    expect(screenHeading().textContent).toBe(en["documents.title"]);
  });

  it("gives another document fresh editor state", async () => {
    window.history.replaceState(null, "", "/documents/d1");
    renderApp({
      "GET /api/v1/documents/d1": () => json(200, doc("d1")),
      "GET /api/v1/documents/d2": () => json(200, doc("d2", { kind: "invoice", status: "issued", number: "F-2026-0001" })),
    });
    await waitFor(() => expect(screen.getByRole("tab", { selected: true }).textContent).toBe(en["lines.view.write"]));
    await act(async () => {
      window.history.pushState(null, "", "/documents/d2");
      window.dispatchEvent(new PopStateEvent("popstate"));
    });
    await waitFor(() => expect(screenHeading().textContent).toBe("Invoice F-2026-0001"));
    expect(screen.getByRole("tab", { selected: true }).textContent).toBe(en["lines.view.scan"]);
  });

  it("creates a new quote from the list and opens it", async () => {
    const created = doc("d9");
    const { requests } = renderApp({
      "GET /api/v1/clients": () => json(200, { clients: [CLIENT], next_cursor: null }),
      "POST /api/v1/documents": () => json(201, created),
      "GET /api/v1/documents/d9": () => json(200, created),
    });
    const user = userEvent.setup();
    await user.click(await screen.findByRole("button", { name: en["documents.new_quote"] }));
    await user.selectOptions(await screen.findByLabelText(en["documents.form.client"]), "Voorbeeld BV");
    await user.click(screen.getByRole("button", { name: en["documents.form.create"] }));
    await waitFor(() => expect(window.location.pathname).toBe("/documents/d9"));
    await waitFor(() => expect(screenHeading().textContent).toBe("Quote Draft"));
    const posts = requests.filter((request) => request.method === "POST");
    expect(posts).toHaveLength(1);
    expect(await posts[0]?.clone().json()).toEqual({ kind: "quote", header: { client_id: "c1" } });
  });

  it("filters the list on invoices", async () => {
    const { requests } = renderApp({});
    const user = userEvent.setup();
    await user.selectOptions(await screen.findByLabelText(en["documents.filter"]), en["documents.filter.invoice"]);
    await waitFor(() => expect(requests.some((request) => new URL(request.url).searchParams.get("kind") === "invoice")).toBe(true));
  });
});

describe("unknown documents (E6)", () => {
  it("shows the not-found message and the back link without an error", async () => {
    window.history.replaceState(null, "", "/documents/nope");
    renderApp({
      "GET /api/v1/documents/nope": () => json(404, { error: { code: "not_found", message: "nf", request_id: "rid", fields: [] } }),
    });
    await waitFor(() => expect(screenHeading().textContent).toBe(en["documents.not_found"]));
    expect(screen.getByRole("link", { name: en["documents.back"] }).getAttribute("href")).toBe("/documents");
    expect(screen.queryByText(en["error.not_found"])).toBeNull();
    expect(screen.queryByRole("tablist")).toBeNull();
  });
});

describe("issued documents (E7)", () => {
  it("opens an issued invoice in the scan view without a write view", async () => {
    window.history.replaceState(null, "", "/documents/d2");
    const buyer = { name: "Voorbeeld BV", kind: "company", address: { street: null, postal_code: null, city: null, country_code: "NL" } };
    const { paths } = renderApp(
      { "GET /api/v1/documents/d2": () => json(200, doc("d2", { kind: "invoice", status: "issued", number: "F-2026-0001", buyer })) },
    );
    await waitFor(() => expect(screenHeading().textContent).toBe("Invoice F-2026-0001"));
    expect(tabs()).toEqual([en["lines.view.scan"], en["lines.view.client"]]);
    expect(screen.getByRole("tab", { selected: true }).textContent).toBe(en["lines.view.scan"]);
    expect(paths()).not.toContain("GET /api/v1/clients/c1");
  });
});
