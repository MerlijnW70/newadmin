import type { components } from "@app/api-client";
import { act, cleanup, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import {
  businessToday,
  useClientOptions,
  useCreateDocument,
  useDocument,
  useDocumentList,
  type DocumentSummary,
  type LinesDocument,
} from "../src/index";
import { bodyOf, errorResponse, fakeServer, jsonResponse, renderWithApi } from "./helpers";

afterEach(cleanup);

type Client = components["schemas"]["Client"];

const LIST = "GET /api/v1/documents";
const CLIENTS = "GET /api/v1/clients";
const CREATE = "POST /api/v1/documents";

function summary(id: string, overrides: Partial<DocumentSummary> = {}): DocumentSummary {
  return {
    id,
    kind: "invoice",
    status: "draft",
    client_id: "c1",
    client_name: "Voorbeeld BV",
    locale: "nl",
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

function client(id: string, name: string): Client {
  return {
    id,
    name,
    kind: "company",
    address: { street: null, postal_code: null, city: null, country_code: "NL" },
    document_locale: "nl",
    payment_term_days: 14,
    created_at: "2026-01-05T10:00:00Z",
    updated_at: "2026-01-05T10:00:00Z",
    version: 1,
  };
}

function doc(overrides: Partial<LinesDocument> = {}): LinesDocument {
  return {
    id: "d1",
    kind: "quote",
    status: "draft",
    client_id: "c1",
    locale: "nl",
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

function query(request: Request | undefined): Record<string, string> {
  if (request === undefined) throw new Error("no request was sent");
  return Object.fromEntries(new URL(request.url).searchParams);
}

describe("useDocumentList", () => {
  it("loads the first page of all documents with a limit and no kind", async () => {
    const server = fakeServer({ [LIST]: () => jsonResponse(200, { documents: [summary("d1"), summary("d2")], next_cursor: null }) });
    const { result } = renderWithApi(() => useDocumentList({}), server);
    expect(result.current).toMatchObject({ status: "loading", documents: [], hasMore: false, formError: undefined });
    await waitFor(() => expect(result.current.status).toBe("ready"));
    expect(result.current.documents.map((document) => document.id)).toEqual(["d1", "d2"]);
    expect(result.current.hasMore).toBe(false);
    expect(result.current.formError).toBeUndefined();
    expect(query(server.requests[0])).toEqual({ limit: "50" });
    act(() => result.current.loadMore());
    await act(async () => Promise.resolve());
    expect(server.requests).toHaveLength(1);
  });

  it("asks for one kind and follows next_cursor with load more, appending the page", async () => {
    let release: () => void = () => undefined;
    const server = fakeServer({
      [LIST]: (request) => {
        if (new URL(request.url).searchParams.get("cursor") === null) {
          return jsonResponse(200, { documents: [summary("d1")], next_cursor: "next-1" });
        }
        return new Promise<Response>((done) => {
          release = () => done(jsonResponse(200, { documents: [summary("d2")], next_cursor: null }));
        });
      },
    });
    const { result } = renderWithApi(() => useDocumentList({ kind: "invoice" }), server);
    await waitFor(() => expect(result.current.hasMore).toBe(true));
    expect(query(server.requests[0])).toEqual({ limit: "50", kind: "invoice" });
    expect(result.current.loadingMore).toBe(false);
    act(() => result.current.loadMore());
    await waitFor(() => expect(result.current.loadingMore).toBe(true));
    act(() => result.current.loadMore());
    expect(server.requests).toHaveLength(2);
    expect(query(server.requests[1])).toEqual({ limit: "50", kind: "invoice", cursor: "next-1" });
    act(() => release());
    await waitFor(() => expect(result.current.loadingMore).toBe(false));
    expect(result.current.documents.map((document) => document.id)).toEqual(["d1", "d2"]);
    expect(result.current.hasMore).toBe(false);
  });

  it("gives the error state with the error code when the list fails", async () => {
    const server = fakeServer({ [LIST]: () => errorResponse(403, "forbidden") });
    const { result } = renderWithApi(() => useDocumentList({}), server);
    await waitFor(() => expect(result.current.status).toBe("error"));
    expect(result.current.formError).toBe("forbidden");
    expect(result.current.documents).toEqual([]);
  });

  it("keeps the loaded rows and reports the error when load more fails", async () => {
    const server = fakeServer({
      [LIST]: (request) =>
        new URL(request.url).searchParams.get("cursor") === null
          ? jsonResponse(200, { documents: [summary("d1")], next_cursor: "next-1" })
          : errorResponse(403, "forbidden"),
    });
    const { result } = renderWithApi(() => useDocumentList({}), server);
    await waitFor(() => expect(result.current.hasMore).toBe(true));
    act(() => result.current.loadMore());
    await waitFor(() => expect(result.current.formError).toBe("forbidden"));
    expect(result.current.status).toBe("ready");
    expect(result.current.documents.map((document) => document.id)).toEqual(["d1"]);
  });
});

describe("useClientOptions", () => {
  it("loads every page of active clients sorted by name", async () => {
    const server = fakeServer({
      [CLIENTS]: (request) =>
        new URL(request.url).searchParams.get("cursor") === null
          ? jsonResponse(200, { clients: [client("c2", "Zonnig BV"), client("c1", "Voorbeeld BV")], next_cursor: "page-2" })
          : jsonResponse(200, { clients: [client("c3", "Atelier Voorbeeld")], next_cursor: null }),
    });
    const { result } = renderWithApi(() => useClientOptions(), server);
    expect(result.current).toEqual({ status: "loading", clients: [], formError: undefined });
    await waitFor(() => expect(result.current.status).toBe("ready"));
    expect(result.current.clients).toEqual([
      { id: "c3", name: "Atelier Voorbeeld" },
      { id: "c1", name: "Voorbeeld BV" },
      { id: "c2", name: "Zonnig BV" },
    ]);
    expect(result.current.formError).toBeUndefined();
    expect(server.requests.map(query)).toEqual([
      { archived: "false", limit: "50" },
      { archived: "false", limit: "50", cursor: "page-2" },
    ]);
  });

  it("gives the error state with the error code", async () => {
    const server = fakeServer({ [CLIENTS]: () => errorResponse(403, "forbidden") });
    const { result } = renderWithApi(() => useClientOptions(), server);
    await waitFor(() => expect(result.current.status).toBe("error"));
    expect(result.current).toEqual({ status: "error", clients: [], formError: "forbidden" });
  });
});

describe("useCreateDocument", () => {
  it("posts the kind and the client and gives the new id", async () => {
    let release: () => void = () => undefined;
    const server = fakeServer({
      [CREATE]: () => new Promise<Response>((done) => (release = () => done(jsonResponse(201, doc({ id: "d9" }))))),
      [LIST]: () => jsonResponse(200, { documents: [], next_cursor: null }),
    });
    const { result, queryClient } = renderWithApi(() => useCreateDocument(), server);
    queryClient.setQueryData(["documents", "all"], { pages: [], pageParams: [] });
    expect(result.current).toMatchObject({ creating: false, formError: undefined, fieldErrors: {} });
    let created: Promise<string | undefined> = Promise.resolve(undefined);
    act(() => {
      created = result.current.create("quote", "c1");
    });
    await waitFor(() => expect(result.current.creating).toBe(true));
    act(() => release());
    expect(await created).toBe("d9");
    await waitFor(() => expect(result.current.creating).toBe(false));
    expect(server.paths().filter((path) => path === CREATE)).toHaveLength(1);
    expect(await bodyOf(server.requests[0])).toEqual({ kind: "quote", header: { client_id: "c1" } });
    expect(queryClient.getQueryState(["documents", "all"])?.isInvalidated).toBe(true);
  });

  it("maps a client field error to the client field and clears it on the next try", async () => {
    let answer = errorResponse(422, "validation_failed", [{ field: "client_id", code: "client_archived", message: "archived" }]);
    const server = fakeServer({ [CREATE]: () => answer });
    const { result } = renderWithApi(() => useCreateDocument(), server);
    let created: string | undefined = "unset";
    await act(async () => {
      created = await result.current.create("invoice", "c2");
    });
    expect(created).toBeUndefined();
    expect(result.current.fieldErrors).toEqual({ client: ["client_archived"] });
    expect(result.current.formError).toBeUndefined();
    answer = errorResponse(503, "unavailable");
    await act(async () => {
      created = await result.current.create("invoice", "c2");
    });
    expect(result.current.fieldErrors).toEqual({});
    expect(result.current.formError).toBe("unavailable");
  });

  it("keeps other field errors as the form error", async () => {
    const server = fakeServer({
      [CREATE]: () => errorResponse(422, "validation_failed", [{ field: "kind", code: "invalid_kind", message: "kind" }]),
    });
    const { result } = renderWithApi(() => useCreateDocument(), server);
    await act(async () => {
      await result.current.create("quote", "c1");
    });
    expect(result.current.fieldErrors).toEqual({});
    expect(result.current.formError).toBe("invalid_kind");
  });
});

describe("useDocument", () => {
  it("loads a draft and the name of its client", async () => {
    const server = fakeServer({
      "GET /api/v1/documents/d1": () => jsonResponse(200, doc()),
      "GET /api/v1/clients/c1": () => jsonResponse(200, client("c1", "Voorbeeld BV")),
    });
    const { result } = renderWithApi(() => useDocument("d1"), server);
    expect(result.current).toEqual({ status: "loading" });
    await waitFor(() => expect(result.current.status).toBe("ready"));
    expect(result.current).toEqual({ status: "ready", document: doc(), clientName: "Voorbeeld BV" });
    expect(server.paths()).toEqual(["GET /api/v1/documents/d1", "GET /api/v1/clients/c1"]);
  });

  it("uses the buyer snapshot of an issued document without loading the client", async () => {
    const buyer = { name: "Voorbeeld Snapshot BV", kind: "company", address: { street: null, postal_code: null, city: null, country_code: "NL" } };
    const issued = doc({ status: "issued", number: "F-2026-0001", buyer });
    const server = fakeServer({ "GET /api/v1/documents/d1": () => jsonResponse(200, issued) });
    const { result } = renderWithApi(() => useDocument("d1"), server);
    await waitFor(() => expect(result.current.status).toBe("ready"));
    expect(result.current).toMatchObject({ clientName: "Voorbeeld Snapshot BV" });
    expect(server.paths()).toEqual(["GET /api/v1/documents/d1"]);
  });

  it("gives the not-found state on a 404", async () => {
    const server = fakeServer({ "GET /api/v1/documents/gone": () => errorResponse(404, "not_found") });
    const { result } = renderWithApi(() => useDocument("gone"), server);
    await waitFor(() => expect(result.current.status).not.toBe("loading"));
    expect(result.current).toEqual({ status: "not_found" });
  });

  it("gives the error state with its code for other failures", async () => {
    const server = fakeServer({ "GET /api/v1/documents/d1": () => errorResponse(403, "forbidden") });
    const { result } = renderWithApi(() => useDocument("d1"), server);
    await waitFor(() => expect(result.current.status).not.toBe("loading"));
    expect(result.current).toEqual({ status: "error", formError: "forbidden" });
  });
});

describe("businessToday", () => {
  it("gives the calendar day in the given time zone", () => {
    const late = new Date("2026-03-01T23:30:00Z");
    expect(businessToday(late, "Europe/Amsterdam")).toBe("2026-03-02");
    expect(businessToday(late, "UTC")).toBe("2026-03-01");
    expect(businessToday(new Date("2026-11-05T08:00:00Z"), "Europe/Amsterdam")).toBe("2026-11-05");
  });
});
