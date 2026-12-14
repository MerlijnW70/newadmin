import { formatDate, formatMoney, messages, t } from "@app/i18n";
import { ApiProvider, useDocumentLines, type ApiClient, type LinesDocument, type SavedLine } from "@app/logic";
import { cleanup, render, screen, within } from "@testing-library/react";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { userEvent } from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import clientStyles from "../src/document/LineClient.module.css";
import tiersStyles from "../src/document/TiersPanel.module.css";
import scanStyles from "../src/document/LineScan.module.css";
import { LinesEditor } from "../src/index";

afterEach(cleanup);

const en = messages.en;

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
    optional_lines_net: "150.00",
    credit_notes: [],
    created_at: "2026-01-05T10:00:00Z",
    updated_at: "2026-01-05T10:00:00Z",
    version: 1,
    ...overrides,
  };
}

function stub() {
  const calls = { GET: vi.fn(), POST: vi.fn(), PUT: vi.fn(), DELETE: vi.fn() };
  return { client: calls as unknown as ApiClient, calls };
}

function Harness({ document }: { document: LinesDocument }) {
  const view = useDocumentLines(document);
  return <LinesEditor view={view} today="2026-03-02" locale="en" />;
}

function renderEditor(document: LinesDocument) {
  const { client, calls } = stub();
  const result = render(
    <ApiProvider client={client}>
      <Harness document={document} />
    </ApiProvider>,
  );
  return { ...result, calls };
}

function euro(cents: bigint): string {
  return formatMoney("en", cents, "EUR");
}

const PACKAGES = [
  { from_quantity: "500", unit_price: "95" },
  { from_quantity: "1000", unit_price: "135" },
];

const DATED = saved("a", 1, {
  description: "Workshop",
  details: "Morning session\nLunch included\nHandouts",
  period: { start: "2026-04-01", end: "2026-04-03", label: "Event" },
});

describe("scan view (E8)", () => {
  it("shows every line on one compact row with its details and date", async () => {
    const user = userEvent.setup();
    const { container, calls } = renderEditor(doc([DATED, saved("b", 2, { details: "One line" })]));
    await user.click(screen.getByRole("tab", { name: en["lines.view.scan"] }));
    const rows = screen.getAllByRole("button", { name: /Workshop|Item b/ });
    expect(rows).toHaveLength(2);
    expect(rows.every((row) => row.className.startsWith(scanStyles.line ?? "-"))).toBe(true);
    const range = t("en", "lines.date.period", { start: formatDate("en", "2026-04-01"), end: formatDate("en", "2026-04-03") });
    expect(within(rows[0]!).getByText(t("en", "lines.date.labelled", { label: "Event", date: range }))).toBeTruthy();
    expect(within(rows[0]!).getByText("Morning session")).toBeTruthy();
    expect(within(rows[0]!).getByText(t("en", "lines.details.more_other", { count: 2 }))).toBeTruthy();
    expect(within(rows[1]!).getByText("One line")).toBeTruthy();
    expect(within(rows[1]!).queryByText(/\+/)).toBeNull();
    expect(container.querySelectorAll("input")).toHaveLength(0);
    await user.click(rows[1]!);
    const description = screen.getByRole("textbox", { name: en["lines.column.description"] });
    expect((description as HTMLInputElement).value).toBe("Item b");
    expect(screen.getByRole("tab", { name: en["lines.view.write"] }).getAttribute("aria-selected")).toBe("true");
    expect(calls.PUT).not.toHaveBeenCalled();
  });

  it("opens a row by keyboard and moves through the views with the arrow keys", async () => {
    const user = userEvent.setup();
    renderEditor(doc([saved("a", 1), saved("b", 2, { details: "First\nSecond" })]));
    const write = screen.getByRole("tab", { name: en["lines.view.write"] });
    write.focus();
    await user.keyboard("{ArrowLeft}");
    expect(document.activeElement).toBe(screen.getByRole("tab", { name: en["lines.view.scan"] }));
    expect(screen.getByText(t("en", "lines.details.more_one", { count: 1 }))).toBeTruthy();
    await user.keyboard("{End}");
    expect(screen.getByRole("tab", { name: en["lines.view.client"] }).getAttribute("aria-selected")).toBe("true");
    await user.keyboard("{Home}{ArrowRight}");
    expect(document.activeElement).toBe(write);
    await user.keyboard("{ArrowLeft}");
    screen.getByRole("button", { name: /Item b/ }).focus();
    await user.keyboard("{Enter}");
    expect((screen.getByRole("textbox", { name: en["lines.column.description"] }) as HTMLInputElement).value).toBe("Item b");
  });

  it("opens an issued invoice read-only without the write view or the menu", () => {
    renderEditor(doc([DATED], { kind: "invoice", status: "issued" }));
    expect(screen.getAllByRole("tab").map((tab) => tab.textContent)).toEqual([en["lines.view.scan"], en["lines.view.client"]]);
    expect(screen.queryByRole("button", { name: en["lines.menu.open"] })).toBeNull();
    expect(screen.queryByRole("button", { name: /Workshop/ })).toBeNull();
    expect(screen.getByText("Workshop")).toBeTruthy();
    expect(screen.getByText(en["lines.totals.invoice"])).toBeTruthy();
  });
});

describe("client view (E9)", () => {
  const quote = doc([
    saved("p", 1, { description: "Flyers", quantity: "500", unit: "sheet", tier_mode: "package", tiers: PACKAGES, net: "95.00" }),
    saved("o", 2, { description: "Hosting", quantity: "1", unit_price: "150", net: "150.00", effective_unit_price: "150", optional: true }),
  ]);

  it("adds a ticked optional line and a larger package to the totals without saving", async () => {
    const user = userEvent.setup();
    const { calls } = renderEditor(quote);
    await user.click(screen.getByRole("tab", { name: en["lines.view.client"] }));
    const totals = within(screen.getByRole("complementary"));
    expect(totals.getByText(euro(11_495n))).toBeTruthy();
    expect(totals.getByText(t("en", "lines.totals.optional_one", { count: 1, amount: euro(15_000n) }))).toBeTruthy();
    const include = screen.getByRole("checkbox", { name: en["lines.client.include"] });
    expect(include.closest(`.${clientStyles.excluded}`)).not.toBeNull();
    await user.click(include);
    expect(totals.getByText(euro(24_500n))).toBeTruthy();
    expect(totals.getByText(euro(5_145n))).toBeTruthy();
    expect(totals.getByText(euro(29_645n))).toBeTruthy();
    expect(totals.queryByText(/optional/)).toBeNull();
    expect(include.closest(`.${clientStyles.excluded}`)).toBeNull();
    const options = within(screen.getByRole("group", { name: en["lines.client.choose"] })).getAllByRole("button");
    expect(options.map((option) => option.getAttribute("aria-pressed"))).toEqual(["true", "false"]);
    expect(options[1]?.textContent).toContain(euro(13_500n));
    expect(options[1]?.textContent).toContain("−29%");
    await user.click(options[1]!);
    expect(options.map((option) => option.getAttribute("aria-pressed"))).toEqual(["false", "true"]);
    expect(screen.getAllByText(euro(13_500n)).length).toBeGreaterThanOrEqual(2);
    expect(totals.getByText(euro(28_500n))).toBeTruthy();
    expect(totals.getByText(euro(34_485n))).toBeTruthy();
    expect(calls.PUT).not.toHaveBeenCalled();
    expect(calls.POST).not.toHaveBeenCalled();
    expect(calls.GET).not.toHaveBeenCalled();
  });
});

describe("option cards (R3, E3)", () => {
  const CSS = readFileSync(join(import.meta.dirname, "..", "src", "document", "LineClient.module.css"), "utf8");

  function rule(selector: string, from = 0): string[] {
    const start = CSS.indexOf(`${selector} {`, from);
    expect(start, selector).toBeGreaterThanOrEqual(0);
    return CSS.slice(CSS.indexOf("{", start) + 1, CSS.indexOf("}", start))
      .split("\n")
      .map((line) => line.trim())
      .filter(Boolean);
  }

  async function groups() {
    const user = userEvent.setup();
    const tiers = [
      { from_quantity: "10", unit_price: "9" },
      { from_quantity: "25", unit_price: "8" },
    ];
    renderEditor(
      doc([
        saved("p", 1, { description: "Flyers", quantity: "500", unit: "sheet", tier_mode: "package", tiers: PACKAGES, net: "95.00" }),
        saved("u", 2, { quantity: "5", unit_price: "10", tiers, net: "50.00" }),
      ]),
    );
    await user.click(screen.getByRole("tab", { name: en["lines.view.client"] }));
    return screen.getAllByRole("group", { name: en["lines.client.choose"] });
  }

  it("renders each line's cards inside one grid container with saving badges in the saving role", async () => {
    const [packages, units] = await groups();
    for (const [group, count, className] of [
      [packages!, 2, clientStyles.cards],
      [units!, 3, `${clientStyles.cards} ${clientStyles.three}`],
    ] as const) {
      const cards = within(group).getAllByRole("button");
      expect(cards).toHaveLength(count);
      const grid = cards[0]!.parentElement!;
      expect(grid.className).toBe(className);
      expect(cards.every((card) => card.parentElement === grid && card.className === clientStyles.card)).toBe(true);
      expect(group.querySelectorAll(`.${clientStyles.cards}`)).toHaveLength(1);
    }
    const badges = [packages!, units!].flatMap((group) => [...group.querySelectorAll(`.${clientStyles.saving}`)]);
    expect(badges.map((badge) => badge.textContent)).toEqual(["−29%", "−10%", "−20%"]);
    expect(badges.every((badge) => badge.className === clientStyles.saving)).toBe(true);
    expect(within(units!).getAllByRole("button")[0]!.textContent).toContain(en["lines.client.standard"]);
  });

  it("colours the saving badges with the saving tokens", () => {
    for (const path of ["LineClient.module.css", "TiersPanel.module.css"]) {
      const css = readFileSync(join(import.meta.dirname, "..", "src", "document", path), "utf8");
      const saving = /\.saving \{([^}]*)\}/.exec(css)?.[1] ?? "";
      expect(saving, path).toContain("  color: var(--color-saving);\n");
      expect(saving, path).toContain("  background: var(--color-saving-surface);\n");
    }
    expect(tiersStyles.saving).toBeTruthy();
  });

  it("stacks the cards in one column below the narrow breakpoint and in equal columns above it", () => {
    expect(rule(".cards")).toEqual(["display: grid;", "grid-template-columns: minmax(0, 1fr);", "gap: var(--space-2);"]);
    const media = CSS.indexOf("@media (min-width: 48rem) {");
    expect(media).toBeGreaterThan(0);
    expect(rule(".cards", media)).toEqual(["grid-template-columns: repeat(2, minmax(0, 1fr));"]);
    expect(rule(".three", media)).toEqual(["grid-template-columns: repeat(3, minmax(0, 1fr));"]);
  });

  it("keeps a card's text inside the card", () => {
    const card = rule(".card");
    expect(card).toEqual(expect.arrayContaining(["box-sizing: border-box;", "min-width: 0;", "width: 100%;", "overflow-wrap: anywhere;"]));
    expect(rule(".cardHead,\n.cardFoot")).toEqual(expect.arrayContaining(["flex-wrap: wrap;", "min-width: 0;"]));
    expect(rule(".cardHead > span,\n.cardFoot > span")).toEqual(["min-width: 0;"]);
  });
});

function totalsOf(net: string, tax: string, payable: string): Partial<LinesDocument> {
  return {
    totals: {
      lines_net: net,
      allowance_total: "0.00",
      tax_exclusive: net,
      vat_total: tax,
      payable,
      breakdown: [{ category: "S", basis_points: 2100, lines_net: net, allowance: "0.00", taxable: net, tax }],
    },
    optional_lines_net: "0.00",
  };
}

describe("client view unit tiers (E9)", () => {
  it("offers the base quantity as standard and every unit tier, and updates the totals without saving", async () => {
    const user = userEvent.setup();
    const tiers = [
      { from_quantity: "10", unit_price: "9" },
      { from_quantity: "25", unit_price: "8" },
    ];
    const { calls } = renderEditor(doc([saved("u", 1, { quantity: "5", unit_price: "10", tiers, net: "50.00" })], totalsOf("50.00", "10.50", "60.50")));
    await user.click(screen.getByRole("tab", { name: en["lines.view.client"] }));
    const totals = within(screen.getByRole("complementary"));
    expect(totals.getByText(euro(6_050n))).toBeTruthy();
    const options = within(screen.getByRole("group", { name: en["lines.client.choose"] })).getAllByRole("button");
    expect(options).toHaveLength(3);
    expect(options.map((option) => option.getAttribute("aria-pressed"))).toEqual(["true", "false", "false"]);
    expect(options[0]?.textContent).toContain(en["lines.client.standard"]);
    expect(options[0]?.textContent).not.toContain("%");
    expect(options[1]?.textContent).toContain(t("en", "lines.tiers.saving", { percent: 10 }));
    expect(options[1]?.textContent).toContain(euro(900n));
    expect(options[2]?.textContent).toContain(t("en", "lines.tiers.saving", { percent: 20 }));
    expect(options[2]?.textContent).toContain(euro(800n));
    await user.click(options[2]!);
    expect(options.map((option) => option.getAttribute("aria-pressed"))).toEqual(["false", "false", "true"]);
    expect(totals.getByText(euro(24_200n))).toBeTruthy();
    expect(screen.getAllByText(euro(20_000n)).length).toBeGreaterThanOrEqual(2);
    const again = within(screen.getByRole("group", { name: en["lines.client.choose"] })).getAllByRole("button");
    expect(again).toHaveLength(3);
    await user.click(again[0]!);
    expect(totals.getByText(euro(6_050n))).toBeTruthy();
    expect(again.map((option) => option.getAttribute("aria-pressed"))).toEqual(["true", "false", "false"]);
    expect(calls.PUT).not.toHaveBeenCalled();
    expect(calls.POST).not.toHaveBeenCalled();
    expect(calls.GET).not.toHaveBeenCalled();
  });

  it("offers no standard option at or above the first tier and no options on an invoice", async () => {
    const user = userEvent.setup();
    const tiers = [{ from_quantity: "10", unit_price: "9" }];
    renderEditor(doc([saved("u", 1, { quantity: "10", unit_price: "10", tiers, net: "90.00" })], totalsOf("90.00", "18.90", "108.90")));
    await user.click(screen.getByRole("tab", { name: en["lines.view.client"] }));
    const options = within(screen.getByRole("group", { name: en["lines.client.choose"] })).getAllByRole("button");
    expect(options).toHaveLength(1);
    expect(options[0]?.getAttribute("aria-pressed")).toBe("true");
    cleanup();
    renderEditor(doc([saved("u", 1, { quantity: "5", unit_price: "10", tiers, net: "50.00" })], { ...totalsOf("50.00", "10.50", "60.50"), kind: "invoice" }));
    await user.click(screen.getByRole("tab", { name: en["lines.view.client"] }));
    expect(screen.queryByRole("group", { name: en["lines.client.choose"] })).toBeNull();
  });
});

describe("discount and package rows", () => {
  it("marks discount lines and package prices in the scan and client views", async () => {
    const user = userEvent.setup();
    const lines = [
      saved("p", 1, { description: "Flyers", quantity: "1000", unit: "sheet", tier_mode: "package", tiers: PACKAGES, net: "135.00" }),
      saved("d", 2, { description: "Loyalty", kind: "discount", quantity: "1", unit_price: "-5", net: "-5.00", effective_unit_price: "-5" }),
      saved("u", 3, { description: "Envelopes", quantity: "150", tiers: [{ from_quantity: "100", unit_price: "0.9" }], unit_price: "1", net: "135.00", effective_unit_price: "0.9" }),
    ];
    const { container } = renderEditor(doc(lines));
    const write = screen.getByRole("tab", { name: en["lines.view.write"] });
    write.focus();
    await user.keyboard("{ArrowUp}");
    expect(screen.getByRole("tab", { name: en["lines.view.scan"] }).getAttribute("aria-selected")).toBe("true");
    const discount = container.querySelector('[data-kind="discount"]');
    expect(discount?.className).toBe(`${scanStyles.line} ${scanStyles.discount}`);
    expect(within(discount as HTMLElement).getByText(formatMoney("en", -500n, "EUR"), { selector: `.${scanStyles.net}` })).toBeTruthy();
    const flyers = screen.getByRole("button", { name: /Flyers/ });
    expect(within(flyers).getByText(t("en", "lines.tiers.summary_package", { quantity: "1,000", unit: en["unit.sheet"], price: euro(13_500n) })).className).toBe(scanStyles.applied);
    expect(within(flyers).getAllByText(en["lines.amount.unknown"])).toHaveLength(1);
    const envelopes = screen.getByRole("button", { name: /Envelopes/ });
    expect(within(envelopes).getByText(t("en", "lines.tiers.summary_unit", { quantity: "100", unit: en["unit.piece"], price: "€0.90" }))).toBeTruthy();
    expect(within(envelopes).getByText("€0.90", { exact: true })).toBeTruthy();
    await user.keyboard("{ArrowDown}");
    expect(screen.getByRole("tab", { name: en["lines.view.write"] }).getAttribute("aria-selected")).toBe("true");
    await user.click(screen.getByRole("tab", { name: en["lines.view.client"] }));
    expect(container.querySelector('[data-kind="discount"]')?.className).toBe(`${clientStyles.line} ${clientStyles.discount}`);
    expect(screen.queryByRole("checkbox")).toBeNull();
    expect(screen.getAllByRole("group", { name: en["lines.client.choose"] })).toHaveLength(2);
    expect(screen.getByText("Loyalty").className).toBe(clientStyles.title);
  });

  it("draws a discount row like a normal line with a normal title and green amounts (R2, E1)", () => {
    for (const path of ["LineScan.module.css", "LineClient.module.css"]) {
      const css = readFileSync(join(import.meta.dirname, "..", "src", "document", path), "utf8");
      const rules = [...css.matchAll(/([^{}]*)\{([^}]*)\}/g)].filter(([, selector]) => selector?.includes(".discount"));
      expect(rules.map(([, selector]) => selector?.trim()), path).toEqual([".discount .net,\n.discount .end"]);
      expect(rules[0]?.[2]?.trim(), path).toBe("color: var(--color-discount);");
      expect(css, path).not.toMatch(/\.discount\s*\{/);
      expect(css, path).not.toContain(".discount .title");
    }
  });

  it("opens a scan row with the space key and ignores other keys", async () => {
    const user = userEvent.setup();
    renderEditor(doc([saved("a", 1), saved("b", 2, { description: "" })]));
    await user.click(screen.getByRole("tab", { name: en["lines.view.scan"] }));
    const empty = screen.getByText(en["lines.description.placeholder"]);
    expect(empty.className).toBe(scanStyles.placeholder);
    const row = empty.closest('[role="button"]') as HTMLElement;
    row.focus();
    await user.keyboard("a");
    expect(screen.getByRole("tab", { name: en["lines.view.scan"] }).getAttribute("aria-selected")).toBe("true");
    await user.keyboard(" ");
    expect((screen.getByRole("textbox", { name: en["lines.column.description"] }) as HTMLInputElement).value).toBe("");
  });
});
