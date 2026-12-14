import { errorMessage, formatMoney, messages, type Locale } from "@app/i18n";
import { ApiProvider, useDocumentLines, type ApiClient, type LinesDocument, type SavedLine } from "@app/logic";
import { tokens } from "@app/tokens";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import { userEvent } from "@testing-library/user-event";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import { LinesEditor } from "../src/index";
import menuStyles from "../src/document/LineMenu.module.css";
import writeStyles from "../src/document/LineWrite.module.css";

afterEach(cleanup);

const en = messages.en;
const DOCUMENT_DIR = join(import.meta.dirname, "..", "src", "document");
const PACKAGES = [
  { from_quantity: "500", unit_price: "95" },
  { from_quantity: "1000", unit_price: "135" },
  { from_quantity: "2500", unit_price: "195" },
];

type Answer = { data: LinesDocument; response: Response } | { error: unknown; response: Response };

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

function doc(lines: SavedLine[], overrides: Partial<LinesDocument> = {}): LinesDocument {
  return {
    id: "d1",
    kind: "quote",
    status: "draft",
    client_id: "c1",
    locale: "en",
    currency: "EUR",
    discount_basis_points: null,
    lines,
    totals: {
      lines_net: "95.00",
      allowance_total: "0.00",
      tax_exclusive: "95.00",
      vat_total: "19.95",
      payable: "114.95",
      breakdown: [{ category: "S", basis_points: 2100, lines_net: "95.00", allowance: "0.00", taxable: "95.00", tax: "19.95" }],
    },
    optional_lines_net: "0.00",
    credit_notes: [],
    created_at: "2026-01-05T10:00:00Z",
    updated_at: "2026-01-05T10:00:00Z",
    version: 1,
    ...overrides,
  };
}

function refused(field: string, code: string): Answer {
  const body = { error: { code: "validation_failed", message: "x", request_id: "r", fields: [{ field, code, message: "x" }] } };
  return { error: body, response: new Response(null, { status: 422 }) };
}

const FAILED: Answer = { error: {}, response: new Response(null, { status: 500 }) };

function stub(put: () => Answer = () => FAILED, post: () => Answer = () => FAILED) {
  const calls = {
    GET: vi.fn(),
    POST: vi.fn(async (..._args: unknown[]) => post()),
    PUT: vi.fn(async (..._args: unknown[]) => put()),
    DELETE: vi.fn(async (..._args: unknown[]) => post()),
  };
  return { client: calls as unknown as ApiClient, calls };
}

function Harness({ document, locale }: { document: LinesDocument; locale: Locale }) {
  const view = useDocumentLines(document);
  return <LinesEditor view={view} today="2026-03-02" locale={locale} />;
}

function renderEditor(document: LinesDocument, client: ApiClient, locale: Locale = "en") {
  return render(
    <ApiProvider client={client}>
      <Harness document={document} locale={locale} />
    </ApiProvider>,
  );
}

function menuItems(menu: HTMLElement): HTMLElement[] {
  return [...menu.querySelectorAll<HTMLElement>('[role^="menuitem"]')];
}

function euro(cents: bigint): string {
  return formatMoney("en", cents, "EUR");
}

describe("write view preview (E5)", () => {
  it("previews the package net when a package quantity is chosen and marks it as the default choice", async () => {
    const user = userEvent.setup();
    const { client, calls } = stub();
    renderEditor(doc([saved("p", 1, { quantity: "500", tier_mode: "package", tiers: PACKAGES, net: "95.00", unit: "sheet" })]), client);
    const net = screen.getByRole("status", { name: en["lines.column.net"] });
    expect(net.textContent).toBe(euro(9_500n));
    const radios = screen.getAllByRole("radio", { name: en["lines.tiers.default_choice"] });
    expect(radios.map((radio) => radio.getAttribute("aria-checked"))).toEqual(["true", "false", "false"]);
    expect(screen.queryByRole("textbox", { name: en["lines.column.quantity"] })).toBeNull();
    const quantity = screen.getByRole("combobox", { name: en["lines.column.quantity"] }) as HTMLSelectElement;
    expect([...quantity.options].map((option) => option.textContent)).toEqual(["500", "1,000", "2,500"]);
    await user.selectOptions(quantity, "2500");
    expect(quantity.value).toBe("2500");
    expect(net.textContent).toBe(euro(19_500n));
    expect(radios.map((radio) => radio.getAttribute("aria-checked"))).toEqual(["false", "false", "true"]);
    expect(screen.getByText(en["lines.price.package"])).toBeTruthy();
    expect(within(screen.getByRole("complementary")).getByText(euro(23_595n))).toBeTruthy();
    expect(calls.PUT).not.toHaveBeenCalled();
    await user.click(radios[1]!);
    expect(quantity.value).toBe("1000");
    expect(net.textContent).toBe(euro(13_500n));
  });

  it("keeps a package quantity the server refused in the select with its error", async () => {
    const user = userEvent.setup();
    const { client } = stub(() => refused("line.quantity", "package_quantity_not_a_tier"));
    renderEditor(doc([saved("p", 1, { quantity: "750", tier_mode: "package", tiers: PACKAGES, net: "95.00" })]), client);
    const quantity = screen.getByRole("combobox", { name: en["lines.column.quantity"] }) as HTMLSelectElement;
    expect([...quantity.options].map((option) => option.value)).toEqual(["750", "500", "1000", "2500"]);
    await user.selectOptions(quantity, "1000");
    await user.selectOptions(quantity, "2500");
    await user.click(document.body);
    const message = await screen.findByText(errorMessage("en", "package_quantity_not_a_tier"));
    expect(quantity.value).toBe("2500");
    expect(quantity.getAttribute("aria-invalid")).toBe("true");
    expect(quantity.getAttribute("aria-describedby")).toBe(message.id);
    await waitFor(() => expect(document.activeElement).toBe(quantity));
  });

  it("previews the unit tier price while typing a quantity", async () => {
    const user = userEvent.setup();
    const tiers = [
      { from_quantity: "10", unit_price: "9" },
      { from_quantity: "25", unit_price: "8" },
    ];
    const { client, calls } = stub();
    renderEditor(doc([saved("u", 1, { quantity: "5", tiers, net: "50.00" })]), client);
    const quantity = screen.getByRole("textbox", { name: en["lines.column.quantity"] });
    await user.clear(quantity);
    await user.type(quantity, "30");
    expect(screen.getByRole("status", { name: en["lines.column.net"] }).textContent).toBe(euro(24_000n));
    const radios = screen.getAllByRole("radio", { name: en["lines.tiers.default_choice"] });
    expect(radios.map((radio) => radio.getAttribute("aria-checked"))).toEqual(["false", "true"]);
    const chosen = radios[1]!.closest("[data-tier]") as HTMLElement;
    expect((within(chosen).getByRole("textbox", { name: en["lines.tiers.unit_price"] }) as HTMLInputElement).value).toBe("8");
    expect(document.activeElement).toBe(quantity);
    expect(calls.PUT).not.toHaveBeenCalled();
  });

  it("shows the live saving per unit tier and edits tiers in the panel", async () => {
    const user = userEvent.setup();
    const tiers = [{ from_quantity: "100", unit_price: "9" }];
    renderEditor(doc([saved("t", 1, { quantity: "50", tiers, net: "500.00" })]), stub().client);
    expect(screen.getByText("−10%")).toBeTruthy();
    await user.click(screen.getByRole("button", { name: en["lines.tiers.add"] }));
    const froms = screen.getAllByRole("textbox", { name: en["lines.tiers.from_quantity"] });
    expect(froms.map((input) => (input as HTMLInputElement).value)).toEqual(["100", "200"]);
    expect(screen.getAllByRole("textbox", { name: en["lines.tiers.unit_price"] }).map((input) => (input as HTMLInputElement).value)).toEqual(["9", "8.10"]);
    await user.clear(froms[1]!);
    await user.type(froms[1]!, "50");
    expect(screen.getByText(en["error.tiers_not_ascending"])).toBeTruthy();
    expect(screen.getByRole("button", { name: en["lines.tiers.chip"].replace("{count}", "2") })).toBeTruthy();
    await user.click(screen.getByRole("button", { name: en["lines.tiers.mode_package"] }));
    expect(screen.getAllByRole("textbox", { name: en["lines.tiers.package_quantity"] })).toHaveLength(2);
    await user.click(screen.getAllByRole("button", { name: en["lines.tiers.remove"] })[0]!);
    expect(screen.getAllByRole("radio")).toHaveLength(1);
    await user.click(screen.getByRole("button", { name: en["lines.tiers.remove"] }));
    expect(screen.queryByRole("button", { name: en["lines.tiers.add"] })).toBeNull();
    expect(screen.getByRole("textbox", { name: en["lines.column.price"] })).toBeTruthy();
  });
});

describe("row menu by keyboard (E6)", () => {
  it("opens with Enter, moves with arrows, skips disabled items and closes with Escape", async () => {
    const user = userEvent.setup();
    renderEditor(doc([saved("a", 1), saved("b", 2)]), stub().client);
    const trigger = screen.getByRole("button", { name: en["lines.menu.open"] });
    trigger.focus();
    await user.keyboard("{Enter}");
    const menu = screen.getByRole("menu");
    expect(trigger.getAttribute("aria-expanded")).toBe("true");
    const items = menuItems(menu);
    expect(items.map((item) => item.textContent)).toEqual([
      en["lines.menu.tiers"],
      en["lines.menu.date"],
      en["lines.menu.optional"],
      en["lines.menu.discount"],
      en["lines.menu.move_up"],
      en["lines.menu.move_down"],
      en["lines.menu.duplicate"],
      en["lines.menu.delete"],
    ]);
    expect(items[4]?.getAttribute("aria-disabled")).toBe("true");
    expect(items[5]?.getAttribute("aria-disabled")).toBeNull();
    expect(document.activeElement).toBe(items[0]);
    await user.keyboard("{ArrowDown}");
    expect(document.activeElement).toBe(items[1]);
    await user.keyboard("{ArrowDown}{ArrowDown}{ArrowDown}");
    expect(document.activeElement).toBe(items[5]);
    await user.keyboard("{ArrowUp}");
    expect(document.activeElement).toBe(items[3]);
    await user.keyboard("{End}");
    expect(document.activeElement).toBe(items[7]);
    await user.keyboard("{ArrowDown}");
    expect(document.activeElement).toBe(items[0]);
    await user.keyboard("{ArrowUp}");
    expect(document.activeElement).toBe(items[7]);
    await user.keyboard("{Home}");
    expect(document.activeElement).toBe(items[0]);
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("menu")).toBeNull();
    expect(document.activeElement).toBe(trigger);
    expect(trigger.getAttribute("aria-expanded")).toBe("false");
    expect(menuStyles.danger).toBeDefined();
  });

  it("runs a command and closes the menu", async () => {
    const user = userEvent.setup();
    renderEditor(doc([saved("a", 1)]), stub().client);
    await user.click(screen.getByRole("button", { name: en["lines.menu.open"] }));
    await user.click(screen.getByRole("menuitemcheckbox", { name: en["lines.menu.date"] }));
    expect(screen.queryByRole("menu")).toBeNull();
    expect((screen.getByLabelText(en["lines.date.start"]) as HTMLInputElement).value).toBe("2026-03-02");
    await user.click(screen.getByRole("button", { name: en["lines.date.range"] }));
    expect((screen.getByLabelText(en["lines.date.end"]) as HTMLInputElement).value).toBe("2026-03-02");
    await user.click(screen.getByRole("button", { name: en["lines.date.remove"] }));
    expect(screen.queryByLabelText(en["lines.date.start"])).toBeNull();
    await user.click(screen.getByRole("button", { name: en["lines.menu.open"] }));
    await user.click(screen.getByRole("menuitemcheckbox", { name: en["lines.menu.optional"] }));
    expect(screen.getByText(en["lines.optional.notice"])).toBeTruthy();
    await user.click(screen.getByRole("button", { name: en["lines.optional.remove"] }));
    expect(screen.queryByText(en["lines.optional.notice"])).toBeNull();
    await user.click(screen.getByRole("button", { name: en["lines.action.details"] }));
    await user.type(screen.getByRole("textbox", { name: en["lines.details.title"] }), "Printed on both sides");
    expect(screen.getByRole("button", { name: en["lines.action.details"] }).getAttribute("aria-pressed")).toBe("true");
    await user.click(screen.getByRole("button", { name: en["lines.panel.close"] }));
    expect(screen.queryByRole("textbox", { name: en["lines.details.title"] })).toBeNull();
  });
});

describe("discount line (E7)", () => {
  it("turns the row into a discount and shows the server's refusal of a positive price", async () => {
    const user = userEvent.setup();
    const { client, calls } = stub(() => refused("line.unit_price", "discount_must_be_negative"));
    const { container } = renderEditor(doc([saved("a", 1, { tiers: [{ from_quantity: "10", unit_price: "9" }] })]), client);
    await user.click(screen.getByRole("button", { name: en["lines.menu.open"] }));
    await user.click(screen.getByRole("menuitemcheckbox", { name: en["lines.menu.discount"] }));
    const row = container.querySelector('[data-kind="discount"]');
    expect(row?.className).toBe(`${writeStyles.line} ${writeStyles.discount}`);
    expect(screen.queryByRole("button", { name: en["lines.tiers.add"] })).toBeNull();
    await user.click(screen.getByRole("button", { name: en["lines.menu.open"] }));
    const names = menuItems(screen.getByRole("menu")).map((item) => item.textContent);
    expect(names).not.toContain(en["lines.menu.tiers"]);
    expect(names).not.toContain(en["lines.menu.optional"]);
    expect(screen.getByRole("menuitemcheckbox", { name: en["lines.menu.discount"] }).getAttribute("aria-checked")).toBe("true");
    await user.keyboard("{Escape}");
    const price = screen.getByRole("textbox", { name: en["lines.column.price"] });
    expect((price as HTMLInputElement).value).toBe("-10");
    await user.clear(price);
    await user.type(price, "5");
    await user.click(document.body);
    const message = await screen.findByText(errorMessage("en", "discount_must_be_negative"));
    expect(price.getAttribute("aria-invalid")).toBe("true");
    expect(price.getAttribute("aria-describedby")).toBe(message.id);
    await waitFor(() => expect(document.activeElement).toBe(price));
    expect(calls.PUT).toHaveBeenCalledTimes(1);
  });
});

describe("discount line colours (R2, E1)", () => {
  it("keeps the green marker and amounts and leaves the title in the normal text colour", () => {
    const css = readFileSync(join(DOCUMENT_DIR, "LineWrite.module.css"), "utf8");
    const rules = [...css.matchAll(/([^{}]*)\{([^}]*)\}/g)]
      .filter(([, selector]) => selector?.includes(".discount"))
      .map(([, selector, body]) => [selector?.trim(), body?.trim()]);
    expect(rules).toEqual([
      [".discount", "border-left-color: var(--color-discount);"],
      [".discount .number,\n.discount .net,\n.discount .symbol", "color: var(--color-discount);"],
    ]);
  });
});

describe("package quantity select (R3, E2)", () => {
  function packageSelect(tiers: SavedLine["tiers"]): HTMLSelectElement {
    const { client } = stub();
    renderEditor(doc([saved("p", 1, { quantity: "500", tier_mode: "package", tiers, net: "95.00", unit: "sheet" })]), client, "nl");
    return screen.getByRole("combobox", { name: messages.nl["lines.column.quantity"] }) as HTMLSelectElement;
  }

  it("lists every package quantity in full, formatted in the locale", () => {
    const quantity = packageSelect(PACKAGES);
    expect([...quantity.options].map((option) => option.textContent)).toEqual(["500", "1.000", "2.500"]);
    expect([...quantity.options].map((option) => option.value)).toEqual(["500", "1000", "2500"]);
  });

  it("shows the longest package quantity in full beside the unit select", () => {
    const quantity = packageSelect([...PACKAGES.slice(0, 2), { from_quantity: "25000", unit_price: "1500" }]);
    expect([...quantity.options].map((option) => option.textContent)).toEqual(["500", "1.000", "25.000"]);
    expect(quantity.className).toBe(`${writeStyles.input} ${writeStyles.number} ${writeStyles.packageQuantity}`);
    const unit = screen.getByRole("combobox", { name: messages.nl["lines.field.unit"] });
    expect(unit.parentElement).toBe(quantity.parentElement);
    expect(quantity.nextElementSibling).toBe(unit);
  });

  it("sizes the select to its longest option instead of stretching or shrinking it", () => {
    const css = readFileSync(join(DOCUMENT_DIR, "LineWrite.module.css"), "utf8");
    const rule = /\.quantity \.packageQuantity \{([^}]*)\}/.exec(css)?.[1] ?? "";
    expect(rule.split("\n").map((line) => line.trim()).filter(Boolean)).toEqual(["flex: none;", "width: auto;"]);
    expect(css.indexOf(".quantity .packageQuantity {")).toBeGreaterThan(css.indexOf(".quantity .number {"));
  });
});

describe("responsive layout", () => {
  it("uses only the breakpoint tokens in the document stylesheets", () => {
    const allowed = Object.values(tokens.breakpoint);
    const files = readdirSync(DOCUMENT_DIR).filter((file) => file.endsWith(".module.css"));
    expect(files.length).toBeGreaterThanOrEqual(7);
    const queries = files.flatMap((file) => [...readFileSync(join(DOCUMENT_DIR, file), "utf8").matchAll(/@media[^{]*/g)].map((match) => match[0]));
    expect(queries.length).toBeGreaterThan(0);
    for (const query of queries) expect(query).toMatch(/^@media \(min-width: [\d.]+rem\) $/);
    const widths = queries.map((query) => /min-width: ([\d.]+rem)/.exec(query)?.[1]);
    for (const width of widths) expect(allowed).toContain(width);
    expect(widths).toContain(tokens.breakpoint.wide);
    expect(widths).toContain(tokens.breakpoint.narrow);
  });
});

describe("write view commands", () => {
  it("runs the line commands of the menu against the endpoints", async () => {
    const user = userEvent.setup();
    const answer = doc([saved("a", 1), saved("c", 2), saved("b", 3)], { version: 2 });
    const { client, calls } = stub(undefined, () => ({ data: answer, response: new Response(null, { status: 200 }) }));
    renderEditor(doc([saved("a", 1), saved("b", 2)]), client);
    const run = async (name: string) => {
      await user.click(screen.getByRole("button", { name: en["lines.menu.open"] }));
      await user.click(screen.getByRole("menuitem", { name }));
    };
    await run(en["lines.menu.duplicate"]);
    await waitFor(() => expect(calls.POST).toHaveBeenCalledTimes(1));
    expect(calls.POST.mock.calls[0]).toEqual([
      "/api/v1/documents/{id}/lines",
      expect.objectContaining({ body: expect.objectContaining({ version: 1, position: 2 }) }),
    ]);
    await waitFor(() => expect((screen.getByRole("textbox", { name: en["lines.column.description"] }) as HTMLInputElement).value).toBe("Item c"));
    await run(en["lines.menu.move_down"]);
    await waitFor(() => expect(calls.POST).toHaveBeenCalledTimes(2));
    expect(calls.POST.mock.calls[1]?.[0]).toBe("/api/v1/documents/{id}/lines/{line_id}/move");
    await run(en["lines.menu.move_up"]);
    await waitFor(() => expect(calls.POST).toHaveBeenCalledTimes(3));
    expect(calls.POST.mock.calls[2]?.[1]).toMatchObject({ body: { version: 2, position: 1 } });
    await run(en["lines.menu.delete"]);
    await waitFor(() => expect(calls.DELETE).toHaveBeenCalledTimes(1));
    expect(calls.DELETE.mock.calls[0]?.[1]).toMatchObject({ params: { path: { id: "d1", line_id: "c" }, query: { version: 2 } } });
  });

  it("proposes default tiers, edits unit and VAT, and adds a line", async () => {
    const user = userEvent.setup();
    const { client, calls } = stub();
    renderEditor(doc([saved("a", 1, { vat: { category: "AE", basis_points: 0 } })]), client);
    await user.click(screen.getByRole("button", { name: en["lines.menu.open"] }));
    await user.click(screen.getByRole("menuitemcheckbox", { name: en["lines.menu.tiers"] }));
    expect(screen.getAllByRole("textbox", { name: en["lines.tiers.from_quantity"] }).map((input) => (input as HTMLInputElement).value)).toEqual(["4", "10"]);
    await user.click(screen.getByRole("button", { name: en["lines.tiers.clear"] }));
    expect(screen.queryByRole("textbox", { name: en["lines.tiers.from_quantity"] })).toBeNull();
    const vat = screen.getByRole("combobox", { name: en["lines.column.vat"] }) as HTMLSelectElement;
    expect([...vat.options].map((option) => option.textContent)).toEqual(["21%", "9%", "0%", "0%"]);
    expect(vat.value).toBe("AE:0");
    await user.selectOptions(vat, "S:900");
    expect(vat.value).toBe("S:900");
    const unit = screen.getByRole("combobox", { name: en["lines.field.unit"] }) as HTMLSelectElement;
    expect(unit.options).toHaveLength(15);
    await user.selectOptions(unit, "hour");
    expect(unit.value).toBe("hour");
    expect([...unit.options].map((option) => option.textContent)).toContain(en["unit.hour"]);
    await user.click(screen.getByRole("button", { name: en["lines.action.add"] }));
    await waitFor(() => expect(calls.PUT).toHaveBeenCalledTimes(1));
    expect(screen.getByRole("alert").textContent).toBe(errorMessage("en", "unknown_error"));
  });
});

describe("version conflict notice", () => {
  it("announces that the document changed and keeps the typed description", async () => {
    const user = userEvent.setup();
    const stale = { error: { error: { code: "stale_version", message: "x", request_id: "r" } }, response: new Response(null, { status: 409 }) };
    const fresh = doc([saved("a", 1, { unit_price: "12" })], { version: 4 });
    const calls = { GET: vi.fn(async () => ({ data: fresh, response: new Response() })), POST: vi.fn(), PUT: vi.fn(async () => stale), DELETE: vi.fn() };
    renderEditor(doc([saved("a", 1)]), calls as unknown as ApiClient);
    const description = screen.getByRole("textbox", { name: en["lines.column.description"] });
    await user.clear(description);
    await user.type(description, "Typed text");
    await user.click(document.body);
    const notice = await screen.findByText(en["lines.notice.changed"]);
    expect(notice.parentElement?.getAttribute("aria-live")).toBe("polite");
    expect((description as HTMLInputElement).value).toBe("Typed text");
    expect((screen.getByRole("textbox", { name: en["lines.column.price"] }) as HTMLInputElement).value).toBe("12");
    expect(screen.queryByRole("alert")).toBeNull();
  });
});

describe("zero price on a new line (E5)", () => {
  it("clears the zero on focus so typing gives the price, not a number glued to the zero", async () => {
    const user = userEvent.setup();
    const { client, calls } = stub();
    renderEditor(doc([]), client);
    const price = screen.getByRole("textbox", { name: en["lines.column.price"] }) as HTMLInputElement;
    expect(price.value).toBe("0");
    await user.click(price);
    expect(price.value).toBe("");
    await user.type(price, "95");
    expect(price.value).toBe("95");
    expect(screen.getByRole("status", { name: en["lines.column.net"] }).textContent).toBe(euro(9_500n));
    const quantity = screen.getByRole("textbox", { name: en["lines.column.quantity"] }) as HTMLInputElement;
    await user.click(quantity);
    expect(quantity.value).toBe("1");
    expect(price.value).toBe("95");
    expect(calls.POST).not.toHaveBeenCalled();
  });
});
