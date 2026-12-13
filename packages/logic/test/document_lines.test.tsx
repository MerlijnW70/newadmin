import type { components } from "@app/api-client";
import { act, cleanup, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { useDocumentLines, type LinesDocument, type SavedLine } from "../src/index";
import { bodyOf, errorResponse, fakeServer, jsonResponse, renderWithApi, type FakeServer } from "./helpers";

afterEach(cleanup);

type Respond = (request: Request) => Response | Promise<Response>;
type Totals = components["schemas"]["DocumentTotals"];

const DOC = "/api/v1/documents/d1";
const LINES = `${DOC}/lines`;

function saved(id: string, position: number, overrides: Partial<SavedLine> = {}): SavedLine {
  return {
    id,
    position,
    description: `Item ${id}`,
    quantity: "2",
    unit: "piece",
    unit_price: "10",
    vat: { category: "S", basis_points: 2100 },
    net: "20.00",
    kind: "item",
    optional: false,
    tiers: [],
    effective_unit_price: "10",
    next_tier: null,
    details: null,
    period: null,
    tier_mode: "unit",
    ...overrides,
  };
}

const TOTALS: Totals = {
  lines_net: "40.00",
  allowance_total: "0.00",
  tax_exclusive: "40.00",
  vat_total: "8.40",
  payable: "48.40",
  breakdown: [{ category: "S", basis_points: 2100, lines_net: "40.00", allowance: "0.00", taxable: "40.00", tax: "8.40" }],
};

function doc(lines: SavedLine[], overrides: Partial<LinesDocument> = {}): LinesDocument {
  return {
    id: "d1",
    kind: "quote",
    status: "draft",
    client_id: "c1",
    locale: "nl",
    currency: "EUR",
    discount_basis_points: null,
    lines,
    totals: TOTALS,
    optional_lines_net: "0.00",
    credit_notes: [],
    created_at: "2026-01-05T10:00:00Z",
    updated_at: "2026-01-05T10:00:00Z",
    version: 1,
    ...overrides,
  };
}

const TWO = doc([saved("a", 1), saved("b", 2)]);

function renderLines(document: LinesDocument, routes: Record<string, Respond> = {}) {
  const server = fakeServer(routes);
  return { server, ...renderWithApi(() => useDocumentLines(document), server) };
}

function sent(server: FakeServer, key: string): Request[] {
  return server.requests.filter((request) => `${request.method} ${new URL(request.url).pathname}` === key);
}

describe("useDocumentLines saving (E1)", () => {
  it("saves the active line once when another line is picked and shows the server's net", async () => {
    const answer = doc([saved("a", 1, { unit_price: "30", net: "60.00", effective_unit_price: "30" }), saved("b", 2)], { version: 2 });
    const { result, server } = renderLines(TWO, { [`PUT ${LINES}/a`]: () => jsonResponse(200, answer) });
    expect(result.current.mode).toBe("write");
    expect(result.current.activeKey).toBe("a");
    act(() => result.current.edit({ unitPrice: "30" }));
    expect(result.current.rows[0]?.net).toBe("60.00");
    expect(result.current.rows[0]?.dirty).toBe(true);
    expect(server.requests).toHaveLength(0);
    act(() => result.current.select("b"));
    await waitFor(() => expect(result.current.activeKey).toBe("b"));
    expect(server.paths()).toEqual([`PUT ${LINES}/a`]);
    expect(await bodyOf(server.requests[0])).toEqual({
      version: 1,
      line: {
        description: "Item a",
        quantity: "2",
        unit: "piece",
        unit_price: "30",
        vat: { category: "S", basis_points: 2100 },
        kind: "item",
        optional: false,
        tier_mode: "unit",
        tiers: [],
        details: null,
        period: null,
      },
    });
    expect(result.current.rows[0]).toMatchObject({ net: "60.00", dirty: false, active: false });
    expect(result.current.document.version).toBe(2);
    expect(result.current.totals.total).toBe("48.40");
  });

  it("sends nothing when the active line did not change", async () => {
    const { result, server } = renderLines(TWO);
    act(() => result.current.leave());
    act(() => result.current.select("b"));
    await waitFor(() => expect(result.current.activeKey).toBe("b"));
    expect(server.requests).toHaveLength(0);
    expect(result.current.panel).toBeUndefined();
  });

  it("saves on leave and keeps the line active with the server values", async () => {
    const answer = doc([saved("a", 1, { description: "Saved", net: "20.00" }), saved("b", 2)], { version: 2 });
    const { result, server } = renderLines(TWO, { [`PUT ${LINES}/a`]: () => jsonResponse(200, answer) });
    act(() => result.current.edit({ description: "Saved", details: "Two lines\nof text", periodStart: "2026-02-01" }));
    act(() => result.current.leave());
    await waitFor(() => expect(result.current.document.version).toBe(2));
    const body = (await bodyOf(server.requests[0])) as { line: { details: string; period: unknown } };
    expect(body.line.details).toBe("Two lines\nof text");
    expect(body.line.period).toEqual({ start: "2026-02-01", end: null, label: null });
    expect(result.current.draft?.description).toBe("Saved");
    expect(result.current.activeKey).toBe("a");
  });

  it("saves before switching view", async () => {
    const answer = doc([saved("a", 1, { quantity: "3", net: "30.00" }), saved("b", 2)], { version: 2 });
    const { result, server } = renderLines(TWO, { [`PUT ${LINES}/a`]: () => jsonResponse(200, answer) });
    act(() => result.current.edit({ quantity: "3" }));
    act(() => result.current.setMode("scan"));
    await waitFor(() => expect(result.current.mode).toBe("scan"));
    expect(server.paths()).toEqual([`PUT ${LINES}/a`]);
    expect(result.current.activeKey).toBeUndefined();
    act(() => result.current.select("b"));
    await waitFor(() => expect(result.current.mode).toBe("write"));
    expect(result.current.activeKey).toBe("b");
  });
});

describe("useDocumentLines field errors (E2)", () => {
  it("maps a package quantity refused by the server onto the quantity field and keeps the chosen value", async () => {
    const packages = [
      { from_quantity: "500", unit_price: "95" },
      { from_quantity: "1000", unit_price: "135" },
    ];
    const start = doc([saved("a", 1, { quantity: "500", tier_mode: "package", tiers: packages, net: "95.00" })]);
    const refuse = () =>
      errorResponse(422, "validation_failed", [
        { field: "line.quantity", code: "package_quantity_not_a_tier", message: "x" },
        { field: "line.tiers[1].unit_price", code: "invalid_price", message: "x" },
      ]);
    const { result } = renderLines(start, { [`PUT ${LINES}/a`]: refuse });
    expect(result.current.panel).toBe("tiers");
    act(() => result.current.edit({ quantity: "1000" }));
    expect(result.current.rows[0]?.preview.errors).toEqual({});
    expect(result.current.rows[0]?.net).toBe("135.00");
    act(() => result.current.leave());
    await waitFor(() => expect(result.current.focusField).toBe("quantity"));
    expect(result.current.fieldErrors).toEqual({ quantity: "package_quantity_not_a_tier", "tiers[1].unit_price": "invalid_price" });
    expect(result.current.draft?.quantity).toBe("1000");
    expect(result.current.formError).toBeUndefined();
    act(() => result.current.edit({ quantity: "500" }));
    expect(result.current.fieldErrors).toEqual({ "tiers[1].unit_price": "invalid_price" });
    expect(result.current.focusField).toBeUndefined();
    act(() => result.current.edit({ tiers: [] }));
    expect(result.current.fieldErrors).toEqual({});
  });

  it("maps an invalid quantity on a unit line onto the quantity field and keeps the typed value", async () => {
    const refuse = () => errorResponse(422, "validation_failed", [{ field: "line.quantity", code: "invalid_quantity", message: "x" }]);
    const { result } = renderLines(TWO, { [`PUT ${LINES}/a`]: refuse });
    act(() => result.current.edit({ quantity: "2.00005" }));
    expect(result.current.rows[0]?.preview.errors).toEqual({ quantity: "invalid_quantity" });
    act(() => result.current.leave());
    await waitFor(() => expect(result.current.focusField).toBe("quantity"));
    expect(result.current.fieldErrors).toEqual({ quantity: "invalid_quantity" });
    expect(result.current.draft?.quantity).toBe("2.00005");
  });

  it("stays on the line when a save fails and reports errors without fields", async () => {
    const { result } = renderLines(TWO, { [`PUT ${LINES}/a`]: () => errorResponse(409, "not_editable") });
    act(() => result.current.edit({ quantity: "4" }));
    act(() => result.current.select("b"));
    await waitFor(() => expect(result.current.formError).toBe("not_editable"));
    expect(result.current.activeKey).toBe("a");
    expect(result.current.fieldErrors).toEqual({});
  });

  it("reports an unreachable server as unavailable", async () => {
    const { result } = renderLines(TWO, {
      [`PUT ${LINES}/a`]: () => {
        throw new TypeError("offline");
      },
    });
    act(() => result.current.edit({ quantity: "4" }));
    act(() => result.current.leave());
    await waitFor(() => expect(result.current.formError).toBe("unavailable"));
  });
});

describe("useDocumentLines version conflict (E3)", () => {
  it("reloads the document and keeps the unsaved description", async () => {
    const fresh = doc([saved("a", 1, { unit_price: "12", net: "24.00" }), saved("b", 2)], { version: 3 });
    const { result, server } = renderLines(TWO, {
      [`PUT ${LINES}/a`]: () => errorResponse(409, "stale_version"),
      [`GET ${DOC}`]: () => jsonResponse(200, fresh),
    });
    act(() => result.current.edit({ description: "My new words" }));
    act(() => result.current.leave());
    await waitFor(() => expect(result.current.notice).toBe("changed"));
    expect(server.paths()).toEqual([`PUT ${LINES}/a`, `GET ${DOC}`]);
    expect(result.current.document.version).toBe(3);
    expect(result.current.draft).toMatchObject({ id: "a", description: "My new words", unitPrice: "12" });
    expect(result.current.rows[0]?.dirty).toBe(true);
    expect(result.current.activeKey).toBe("a");
  });

  it("keeps a line that disappeared as a new line", async () => {
    const fresh = doc([saved("b", 1)], { version: 3 });
    const { result } = renderLines(TWO, {
      [`PUT ${LINES}/a`]: () => errorResponse(409, "stale_version"),
      [`GET ${DOC}`]: () => jsonResponse(200, fresh),
    });
    act(() => result.current.edit({ description: "Kept" }));
    act(() => result.current.leave());
    await waitFor(() => expect(result.current.notice).toBe("changed"));
    expect(result.current.draft).toMatchObject({ id: undefined, key: "new", description: "Kept" });
    expect(result.current.rows.map((row) => row.draft.key)).toEqual(["new", "b"]);
  });

  it("clears the notice after the next save", async () => {
    let calls = 0;
    const fresh = doc([saved("a", 1), saved("b", 2)], { version: 3 });
    const { result } = renderLines(TWO, {
      [`PUT ${LINES}/a`]: () => (calls++ === 0 ? errorResponse(409, "stale_version") : jsonResponse(200, { ...fresh, version: 4 })),
      [`GET ${DOC}`]: () => jsonResponse(200, fresh),
    });
    act(() => result.current.edit({ description: "Again" }));
    act(() => result.current.leave());
    await waitFor(() => expect(result.current.notice).toBe("changed"));
    act(() => result.current.leave());
    await waitFor(() => expect(result.current.notice).toBeUndefined());
    expect(result.current.document.version).toBe(4);
  });
});

describe("useDocumentLines issued documents (E4)", () => {
  it("opens an issued invoice read-only in the scan view", async () => {
    const issued = doc([saved("a", 1)], { kind: "invoice", status: "issued" });
    const { result, server } = renderLines(issued);
    expect(result.current).toMatchObject({ mode: "scan", editable: false, modes: ["scan", "client"], draft: undefined });
    expect(result.current.docKind).toBe("invoice");
    act(() => result.current.setMode("write"));
    act(() => result.current.select("a"));
    act(() => result.current.edit({ quantity: "9" }));
    await act(async () => Promise.resolve());
    expect(result.current.mode).toBe("scan");
    expect(result.current.rows[0]?.draft.quantity).toBe("2");
    act(() => result.current.setMode("client"));
    await waitFor(() => expect(result.current.mode).toBe("client"));
    expect(server.requests).toHaveLength(0);
  });
});

describe("useDocumentLines line commands", () => {
  it("adds a new line after the active one and posts it with its position on leave", async () => {
    const answer = doc([saved("a", 1), saved("n", 2, { description: "Fresh" }), saved("b", 3)], { version: 2 });
    const { result, server } = renderLines(TWO, { [`POST ${LINES}`]: () => jsonResponse(201, answer) });
    act(() => result.current.add());
    await waitFor(() => expect(result.current.activeKey).toBe("new"));
    expect(result.current.rows.map((row) => row.draft.key)).toEqual(["a", "new", "b"]);
    expect(result.current.totals.total).toBeDefined();
    act(() => result.current.select("b"));
    await waitFor(() => expect(result.current.activeKey).toBe("b"));
    expect(server.requests).toHaveLength(0);
    act(() => result.current.add());
    await waitFor(() => expect(result.current.activeKey).toBe("new"));
    expect(result.current.draft?.position).toBe(3);
    act(() => result.current.select("a"));
    await waitFor(() => expect(result.current.activeKey).toBe("a"));
    act(() => result.current.add());
    await waitFor(() => expect(result.current.activeKey).toBe("new"));
    act(() => result.current.edit({ description: "Fresh" }));
    act(() => result.current.leave());
    await waitFor(() => expect(result.current.activeKey).toBe("n"));
    const body = (await bodyOf(server.requests[0])) as { version: number; position: number; line: { description: string } };
    expect(body).toMatchObject({ version: 1, position: 2, line: { description: "Fresh" } });
  });

  it("starts an empty document with one new line and keeps a single empty new line", async () => {
    const { result, server } = renderLines(doc([]));
    expect(result.current.draft).toMatchObject({ key: "new", position: 1 });
    act(() => result.current.remove());
    act(() => result.current.add());
    await act(async () => Promise.resolve());
    expect(result.current.rows.map((row) => row.draft.key)).toEqual(["new"]);
    expect(result.current.draft?.position).toBe(1);
    expect(server.requests).toHaveLength(0);
  });

  it("leaves one new empty line after deleting the last line", async () => {
    const { result } = renderLines(doc([saved("a", 1)]), { [`DELETE ${LINES}/a`]: () => jsonResponse(200, doc([], { version: 2 })) });
    act(() => result.current.setMode("scan"));
    await waitFor(() => expect(result.current.mode).toBe("scan"));
    act(() => result.current.remove());
    await waitFor(() => expect(result.current.document.version).toBe(2));
    expect(result.current.draft).toMatchObject({ key: "new", position: 1 });
  });

  it("duplicates by adding a copy right after the line", async () => {
    const answer = doc([saved("a", 1), saved("c", 2), saved("b", 3)], { version: 2 });
    const { result, server } = renderLines(TWO, { [`POST ${LINES}`]: () => jsonResponse(201, answer) });
    act(() => result.current.duplicate());
    await waitFor(() => expect(result.current.activeKey).toBe("c"));
    expect(await bodyOf(server.requests[0])).toMatchObject({ version: 1, position: 2, line: { description: "Item a" } });
  });

  it("deletes with the version and activates the line before it", async () => {
    const answer = doc([saved("a", 1)], { version: 2 });
    const { result, server } = renderLines(TWO, { [`DELETE ${LINES}/b`]: () => jsonResponse(200, answer) });
    act(() => result.current.select("b"));
    await waitFor(() => expect(result.current.activeKey).toBe("b"));
    act(() => result.current.remove());
    await waitFor(() => expect(result.current.activeKey).toBe("a"));
    expect(new URL(server.requests[0]?.url ?? "").searchParams.get("version")).toBe("1");
    expect(sent(server, `DELETE ${LINES}/b`)).toHaveLength(1);
  });

  it("moves the active line with the version", async () => {
    const answer = doc([saved("b", 1), saved("a", 2)], { version: 2 });
    const { result, server } = renderLines(TWO, { [`POST ${LINES}/a/move`]: () => jsonResponse(200, answer) });
    act(() => result.current.move(1));
    await waitFor(() => expect(result.current.draft?.position).toBe(2));
    expect(await bodyOf(server.requests[0])).toEqual({ version: 1, position: 2 });
    expect(result.current.rows.map((row) => row.draft.key)).toEqual(["b", "a"]);
    expect(result.current.activeKey).toBe("a");
  });

  it("opens the tiers panel when a line with tiers is picked", async () => {
    const tiered = doc([saved("a", 1), saved("b", 2, { tiers: [{ from_quantity: "10", unit_price: "9" }] })]);
    const { result } = renderLines(tiered);
    act(() => result.current.select("b"));
    await waitFor(() => expect(result.current.panel).toBe("tiers"));
    act(() => result.current.setPanel("details"));
    expect(result.current.panel).toBe("details");
  });
});

describe("useDocumentLines client view", () => {
  it("previews client choices without sending anything", async () => {
    const packages = [
      { from_quantity: "500", unit_price: "95" },
      { from_quantity: "1000", unit_price: "135" },
    ];
    const quote = doc(
      [saved("p", 1, { quantity: "500", tier_mode: "package", tiers: packages, net: "95.00" }), saved("o", 2, { quantity: "1", unit_price: "150", net: "150.00", optional: true })],
      { optional_lines_net: "150.00" },
    );
    const { result, server } = renderLines(quote);
    act(() => result.current.setMode("client"));
    await waitFor(() => expect(result.current.mode).toBe("client"));
    expect(result.current.totals.total).toBe("48.40");
    act(() => result.current.toggleIncluded("o"));
    expect(result.current.included.has("o")).toBe(true);
    expect(result.current.totals).toMatchObject({ subtotal: "245.00", total: "296.45", optionalCount: 0 });
    act(() => result.current.chooseQuantity("p", "1000"));
    expect(result.current.rows[0]).toMatchObject({ net: "135.00", dirty: true });
    expect(result.current.totals.subtotal).toBe("285.00");
    act(() => result.current.toggleIncluded("o"));
    expect(result.current.totals).toMatchObject({ subtotal: "135.00", optionalCount: 1, optionalNet: "150.00" });
    act(() => result.current.setMode("scan"));
    await waitFor(() => expect(result.current.mode).toBe("scan"));
    expect(result.current.rows[0]?.draft.quantity).toBe("500");
    expect(server.requests).toHaveLength(0);
  });
});

describe("useDocumentLines repeated saves", () => {
  it("does not resend a refused line until it changes", async () => {
    const refuse = () => errorResponse(422, "validation_failed", [{ field: "line.quantity", code: "invalid_quantity", message: "x" }]);
    const { result, server } = renderLines(TWO, { [`PUT ${LINES}/a`]: refuse });
    act(() => result.current.edit({ quantity: "1.00001" }));
    act(() => result.current.leave());
    act(() => result.current.select("b"));
    await waitFor(() => expect(result.current.fieldErrors).toEqual({ quantity: "invalid_quantity" }));
    act(() => result.current.leave());
    await act(async () => Promise.resolve());
    expect(server.paths()).toEqual([`PUT ${LINES}/a`]);
    expect(result.current.activeKey).toBe("a");
    act(() => result.current.edit({ quantity: "1.0001" }));
    act(() => result.current.leave());
    await waitFor(() => expect(server.paths()).toHaveLength(2));
  });

  it("tries again after the server could not be reached", async () => {
    let calls = 0;
    const { result, server } = renderLines(TWO, {
      [`PUT ${LINES}/a`]: () => {
        calls += 1;
        if (calls === 1) throw new TypeError("offline");
        return jsonResponse(200, { ...TWO, version: 2 });
      },
    });
    act(() => result.current.edit({ quantity: "4" }));
    act(() => result.current.leave());
    await waitFor(() => expect(result.current.formError).toBe("unavailable"));
    act(() => result.current.leave());
    await waitFor(() => expect(result.current.document.version).toBe(2));
    expect(server.paths()).toEqual([`PUT ${LINES}/a`, `PUT ${LINES}/a`]);
    expect(result.current.formError).toBeUndefined();
  });

  it("reports a failed reload after a conflict", async () => {
    const { result } = renderLines(TWO, {
      [`PUT ${LINES}/a`]: () => errorResponse(409, "stale_version"),
      [`GET ${DOC}`]: () => errorResponse(500, "internal"),
    });
    act(() => result.current.edit({ description: "Lost?" }));
    act(() => result.current.leave());
    await waitFor(() => expect(result.current.formError).toBe("unavailable"));
    expect(result.current.notice).toBeUndefined();
    expect(result.current.draft?.description).toBe("Lost?");
  });

  it("does not run line commands on an unsaved new line", async () => {
    const { result, server } = renderLines(doc([]));
    act(() => result.current.duplicate());
    act(() => result.current.move(1));
    act(() => result.current.move(-1));
    await act(async () => Promise.resolve());
    expect(server.requests).toHaveLength(0);
    expect(result.current.draft?.key).toBe("new");
  });
});
