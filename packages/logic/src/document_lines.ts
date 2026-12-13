import { ApiError, unwrap, type components } from "@app/api-client";
import { useMutation } from "@tanstack/react-query";
import { useRef, useState } from "react";
import {
  centsText,
  divideRounded,
  normalizeDecimal,
  parseScaled,
  plainText,
  previewLine,
  previewTotals,
  serverTotals,
  type DocKind,
  type LineKind,
  type LinePreview,
  type TierMode,
  type TierText,
  type TotalsLine,
  type TotalsPreview,
  type VatKey,
} from "./line_preview";
import { useApiClient } from "./provider";

export type LinesDocument = components["schemas"]["Document"];
export type SavedLine = components["schemas"]["DocumentLine"];
export type LineUnit = components["schemas"]["Unit"];
type LineInput = components["schemas"]["LineInput"];

export type LinesMode = "scan" | "write" | "client";
export type LinePanel = "details" | "tiers" | "date";
export type LinesNotice = "changed";

export interface LineDraft {
  readonly key: string;
  readonly id: string | undefined;
  readonly position: number;
  readonly description: string;
  readonly quantity: string;
  readonly unit: LineUnit;
  readonly unitPrice: string;
  readonly vat: VatKey;
  readonly kind: LineKind;
  readonly optional: boolean;
  readonly tierMode: TierMode;
  readonly tiers: readonly TierText[];
  readonly details: string;
  readonly periodStart: string;
  readonly periodEnd: string;
  readonly periodLabel: string;
}

export type DraftChange = Partial<Omit<LineDraft, "key" | "id" | "position">>;

export interface LineRow {
  readonly draft: LineDraft;
  readonly active: boolean;
  readonly dirty: boolean;
  readonly preview: LinePreview;
  readonly net: string | undefined;
  readonly effectiveUnitPrice: string | undefined;
}

export interface DocumentLinesView {
  readonly document: LinesDocument;
  readonly docKind: DocKind;
  readonly editable: boolean;
  readonly modes: readonly LinesMode[];
  readonly mode: LinesMode;
  readonly rows: readonly LineRow[];
  readonly activeKey: string | undefined;
  readonly draft: LineDraft | undefined;
  readonly panel: LinePanel | undefined;
  readonly fieldErrors: Readonly<Record<string, string>>;
  readonly focusField: string | undefined;
  readonly notice: LinesNotice | undefined;
  readonly formError: string | undefined;
  readonly saving: boolean;
  readonly totals: TotalsPreview;
  readonly included: ReadonlySet<string>;
  setMode(mode: LinesMode): void;
  setPanel(panel: LinePanel | undefined): void;
  edit(change: DraftChange): void;
  select(key: string): void;
  leave(): void;
  add(): void;
  duplicate(): void;
  remove(): void;
  move(offset: -1 | 1): void;
  toggleIncluded(key: string): void;
  chooseQuantity(key: string, quantity: string): void;
}

export const NEW_LINE = "new";
export const DRAFT_STATUS = "draft";
export const STALE_VERSION = "stale_version";

export const UNITS: readonly LineUnit[] = [
  ...["piece", "hour", "day", "week", "month", "year", "kilometre", "metre"] as const,
  ...["square_metre", "cubic_metre", "kilogram", "litre", "lump_sum", "sheet", "set"] as const,
];

export const VAT_CHOICES: readonly VatKey[] = [
  { category: "S", basisPoints: 2100 },
  { category: "S", basisPoints: 900 },
  { category: "Z", basisPoints: 0 },
];

const ALL_MODES: readonly LinesMode[] = ["scan", "write", "client"];
const READ_MODES: readonly LinesMode[] = ["scan", "client"];
const LINE_FIELD = "line.";

export function draftOf(line: SavedLine): LineDraft {
  return {
    key: line.id,
    id: line.id,
    position: line.position,
    description: line.description,
    quantity: line.quantity,
    unit: line.unit,
    unitPrice: line.unit_price,
    vat: { category: line.vat.category, basisPoints: line.vat.basis_points },
    kind: line.kind === "discount" ? "discount" : "item",
    optional: line.optional,
    tierMode: line.tier_mode,
    tiers: line.tiers.map((tier) => ({ fromQuantity: tier.from_quantity, unitPrice: tier.unit_price })),
    details: line.details ?? "",
    periodStart: line.period?.start ?? "",
    periodEnd: line.period?.end ?? "",
    periodLabel: line.period?.label ?? "",
  };
}

export function emptyDraft(position: number): LineDraft {
  return {
    key: NEW_LINE,
    id: undefined,
    position,
    description: "",
    quantity: "1",
    unit: "piece",
    unitPrice: "0",
    vat: VAT_CHOICES[0] ?? { category: "S", basisPoints: 2100 },
    kind: "item",
    optional: false,
    tierMode: "unit",
    tiers: [],
    details: "",
    periodStart: "",
    periodEnd: "",
    periodLabel: "",
  };
}

function orNull(text: string): string | null {
  return text.trim() === "" ? null : text;
}

export function inputOf(draft: LineDraft): LineInput {
  const period = [draft.periodStart, draft.periodEnd, draft.periodLabel].some((part) => part.trim() !== "")
    ? { start: orNull(draft.periodStart), end: orNull(draft.periodEnd), label: orNull(draft.periodLabel) }
    : null;
  return {
    description: draft.description,
    quantity: normalizeDecimal(draft.quantity),
    unit: draft.unit,
    unit_price: normalizeDecimal(draft.unitPrice),
    vat: { category: draft.vat.category, basis_points: draft.vat.basisPoints },
    kind: draft.kind,
    optional: draft.optional,
    tier_mode: draft.tierMode,
    tiers: draft.tiers.map((tier) => ({
      from_quantity: normalizeDecimal(tier.fromQuantity),
      unit_price: normalizeDecimal(tier.unitPrice),
    })),
    details: orNull(draft.details),
    period,
  };
}

export function totalsLineOf(draft: LineDraft): TotalsLine {
  return { ...draft, id: draft.key };
}

function same(a: LineDraft, b: LineDraft): boolean {
  return JSON.stringify(inputOf(a)) === JSON.stringify(inputOf(b));
}

function scaled(text: string, factor: bigint, divisor: bigint): string | undefined {
  const value = parseScaled(text, 10n ** 20n);
  return value === undefined ? undefined : plainText(divideRounded(value * factor, divisor));
}

function price(text: string, factor: bigint, divisor: bigint): string | undefined {
  const value = parseScaled(text, 10n ** 20n);
  return value === undefined ? undefined : centsText(divideRounded(value * factor, divisor * 100n));
}

export function defaultTiers(draft: LineDraft): TierText[] {
  const base = (parseScaled(draft.quantity, 10n ** 20n) ?? 0n) > 0n ? draft.quantity : "10";
  const unit = (parseScaled(draft.unitPrice, 10n ** 20n) ?? 0n) > 0n ? draft.unitPrice : "50";
  return [
    { fromQuantity: scaled(base, 2n, 1n) ?? "20", unitPrice: price(unit, 9n, 10n) ?? "45.00" },
    { fromQuantity: scaled(base, 5n, 1n) ?? "50", unitPrice: price(unit, 8n, 10n) ?? "40.00" },
  ];
}

export function nextTier(draft: LineDraft): TierText {
  const last = draft.tiers[draft.tiers.length - 1];
  if (last === undefined) return { fromQuantity: "10", unitPrice: draft.unitPrice };
  const factor = draft.tierMode === "package" ? [3n, 2n] : [9n, 10n];
  return {
    fromQuantity: scaled(last.fromQuantity, 2n, 1n) ?? last.fromQuantity,
    unitPrice: price(last.unitPrice, factor[0] ?? 1n, factor[1] ?? 1n) ?? last.unitPrice,
  };
}

export function discountChange(draft: LineDraft): DraftChange {
  const value = parseScaled(draft.unitPrice, 10n ** 20n);
  if (draft.kind === "discount") {
    return { kind: "item", unitPrice: value !== undefined && value < 0n ? plainText(-value) : draft.unitPrice };
  }
  const negative = value !== undefined && value > 0n ? plainText(-value) : draft.unitPrice;
  return { kind: "discount", optional: false, tiers: [], tierMode: "unit", unitPrice: negative };
}

export function tierModeChange(draft: LineDraft, tierMode: TierMode): DraftChange {
  if (tierMode === "unit") return { tierMode };
  const sizes = draft.tiers.map((tier) => parseScaled(tier.fromQuantity, 10n ** 20n));
  const quantity = parseScaled(draft.quantity, 10n ** 20n);
  const first = draft.tiers[0];
  const matches = quantity !== undefined && sizes.includes(quantity < 0n ? -quantity : quantity);
  return matches || first === undefined ? { tierMode } : { tierMode, quantity: first.fromQuantity };
}

function fieldOf(key: string): string {
  return key.replace(/[A-Z]/g, (letter) => `_${letter.toLowerCase()}`).replace(/^period_/, "period.");
}

function withoutFields(errors: Record<string, string>, change: DraftChange): Record<string, string> {
  const fields = Object.keys(change).map(fieldOf);
  return Object.fromEntries(Object.entries(errors).filter(([field]) => !fields.some((name) => field.startsWith(name))));
}

function lineErrors(error: ApiError): Record<string, string> {
  const pairs = error.fields.filter(({ field }) => field.startsWith(LINE_FIELD));
  return Object.fromEntries(pairs.map(({ field, code }) => [field.slice(LINE_FIELD.length), code]));
}

function overlay(saved: LineDraft | undefined, typed: LineDraft, base: LineDraft | undefined): LineDraft {
  const target = saved ?? { ...typed, key: NEW_LINE, id: undefined };
  const changed = Object.entries(typed).filter(([key, value]) => {
    const original: unknown = base === undefined ? undefined : base[key as keyof LineDraft];
    return JSON.stringify(original) !== JSON.stringify(value);
  });
  return { ...target, ...Object.fromEntries(changed), key: target.key, id: target.id, position: target.position };
}

function initialDraft(document: LinesDocument): LineDraft | undefined {
  if (document.status !== DRAFT_STATUS) return undefined;
  const first = document.lines[0];
  return first === undefined ? emptyDraft(1) : draftOf(first);
}

function docKindOf(document: LinesDocument): DocKind {
  return document.kind === "quote" ? "quote" : "invoice";
}

export function useDocumentLines(initial: LinesDocument): DocumentLinesView {
  const client = useApiClient();
  const [document, setDocument] = useState(initial);
  const [draft, setDraft] = useState<LineDraft | undefined>(() => initialDraft(initial));
  const [mode, setModeState] = useState<LinesMode>(initial.status === DRAFT_STATUS ? "write" : "scan");
  const [panel, setPanel] = useState<LinePanel | undefined>(() => (initial.lines[0]?.tiers.length ? "tiers" : undefined));
  const [fieldErrors, setFieldErrors] = useState<Record<string, string>>({});
  const [focusField, setFocusField] = useState<string | undefined>(undefined);
  const [notice, setNotice] = useState<LinesNotice | undefined>(undefined);
  const [formError, setFormError] = useState<string | undefined>(undefined);
  const [included, setIncluded] = useState<ReadonlySet<string>>(new Set());
  const [quantities, setQuantities] = useState<Readonly<Record<string, string>>>({});
  const latest = useRef({ document, draft });
  latest.current = { document, draft };
  const queue = useRef<Promise<boolean>>(Promise.resolve(true));
  const failed = useRef<string | undefined>(undefined);
  const answered = useRef(false);
  const mutation = useMutation({ mutationFn: async (send: () => Promise<LinesDocument>) => send() });
  const editable = document.status === DRAFT_STATUS;
  const id = document.id;

  function apply(next: LinesDocument, nextDraft: LineDraft | undefined) {
    latest.current = { document: next, draft: nextDraft };
    setDocument(next);
    setDraft(nextDraft);
    setFieldErrors({});
    setFocusField(undefined);
    setFormError(undefined);
  }

  async function reload(typed: LineDraft | undefined) {
    const fresh = unwrap(await client.GET("/api/v1/documents/{id}", { params: { path: { id } } }));
    const saved = fresh.lines.find((line) => line.id === typed?.id);
    const before = latest.current.document.lines.find((line) => line.id === typed?.id);
    const kept = typed === undefined ? undefined : overlay(saved && draftOf(saved), typed, before && draftOf(before));
    apply(fresh, kept);
    setNotice("changed");
  }

  async function send(request: (version: number) => Promise<LinesDocument>, typed: LineDraft | undefined) {
    try {
      const next = await mutation.mutateAsync(() => request(latest.current.document.version));
      setNotice(undefined);
      return next;
    } catch (error) {
      answered.current = error instanceof ApiError;
      if (error instanceof ApiError && error.code === STALE_VERSION) {
        await reload(typed).catch(() => setFormError("unavailable"));
        return undefined;
      }
      const errors = error instanceof ApiError ? lineErrors(error) : {};
      setFieldErrors(errors);
      setFocusField(Object.keys(errors)[0]);
      setFormError(error instanceof ApiError ? (Object.keys(errors).length > 0 ? undefined : error.code) : "unavailable");
      return undefined;
    }
  }

  function commit(): Promise<boolean> {
    const next = queue.current.then(commitNow);
    queue.current = next;
    return next;
  }

  async function commitNow(): Promise<boolean> {
    const current = latest.current.draft;
    if (!editable || current === undefined) return true;
    const saved = latest.current.document.lines.find((line) => line.id === current.id);
    if (saved !== undefined && same(draftOf(saved), current)) return true;
    if (saved === undefined && same(emptyDraft(current.position), current)) return true;
    const line = inputOf(current);
    const attempt = JSON.stringify([current.key, line]);
    if (attempt === failed.current) return false;
    const next = await send(
      async (version) =>
        saved === undefined
          ? unwrap(await client.POST("/api/v1/documents/{id}/lines", { params: { path: { id } }, body: { version, line, position: current.position } }))
          : unwrap(await client.PUT("/api/v1/documents/{id}/lines/{line_id}", { params: { path: { id, line_id: saved.id } }, body: { version, line } })),
      current,
    );
    if (next === undefined) {
      failed.current = latest.current.draft === current && answered.current ? attempt : undefined;
      return false;
    }
    const stored = next.lines.find((entry) => (saved === undefined ? entry.position === current.position : entry.id === saved.id));
    apply(next, stored === undefined ? undefined : draftOf(stored));
    return true;
  }

  function activate(next: LinesDocument, line: SavedLine | undefined) {
    apply(next, line === undefined ? (next.lines.length === 0 ? emptyDraft(1) : undefined) : draftOf(line));
    setPanel(line !== undefined && line.tiers.length > 0 ? "tiers" : undefined);
  }

  async function select(key: string) {
    if (!editable) return;
    if (key === latest.current.draft?.key) return setModeState("write");
    if (!(await commit())) return;
    const { document: current } = latest.current;
    activate(current, current.lines.find((line) => line.id === key));
    setModeState("write");
  }

  async function add() {
    if (!(await commit())) return;
    const { document: current, draft: active } = latest.current;
    if (active !== undefined && active.id === undefined) return;
    const position = active === undefined ? current.lines.length + 1 : active.position + 1;
    apply(current, emptyDraft(position));
    setPanel(undefined);
  }

  async function duplicate() {
    if (!(await commit())) return;
    const active = latest.current.draft;
    if (active?.id === undefined) return;
    const line = inputOf(active);
    const position = active.position + 1;
    const next = await send(
      async (version) => unwrap(await client.POST("/api/v1/documents/{id}/lines", { params: { path: { id } }, body: { version, line, position } })),
      undefined,
    );
    if (next !== undefined) activate(next, next.lines.find((entry) => entry.position === position));
  }

  async function remove() {
    const active = latest.current.draft;
    if (active === undefined) return;
    const { document: current } = latest.current;
    const neighbour = (lines: readonly SavedLine[]) => lines.find((line) => line.position === Math.max(1, active.position - 1));
    if (active.id === undefined) return activate(current, neighbour(current.lines));
    const lineId = active.id;
    const next = await send(
      async (version) =>
        unwrap(await client.DELETE("/api/v1/documents/{id}/lines/{line_id}", { params: { path: { id, line_id: lineId }, query: { version } } })),
      undefined,
    );
    if (next !== undefined) activate(next, neighbour(next.lines));
  }

  async function move(offset: -1 | 1) {
    if (!(await commit())) return;
    const active = latest.current.draft;
    if (active?.id === undefined) return;
    const lineId = active.id;
    const position = active.position + offset;
    const next = await send(
      async (version) =>
        unwrap(await client.POST("/api/v1/documents/{id}/lines/{line_id}/move", { params: { path: { id, line_id: lineId } }, body: { version, position } })),
      undefined,
    );
    if (next !== undefined) apply(next, latest.current.draft && { ...latest.current.draft, position: next.lines.find((line) => line.id === lineId)?.position ?? position });
  }

  async function setMode(next: LinesMode) {
    if (next === "write" && !editable) return;
    if (mode === "write" && !(await commit())) return;
    setModeState(next);
  }

  const savedRows = document.lines.map(draftOf);
  const withDraft = draft === undefined || draft.id !== undefined
    ? savedRows.map((row) => (draft !== undefined && row.id === draft.id ? draft : row))
    : [...savedRows.slice(0, draft.position - 1), draft, ...savedRows.slice(draft.position - 1)];
  const drafts = mode === "client" ? withDraft.map((row) => ({ ...row, quantity: quantities[row.key] ?? row.quantity })) : withDraft;
  const rows = drafts.map((row): LineRow => {
    const saved = document.lines.find((line) => line.id === row.id);
    const preview = previewLine(row);
    const dirty = saved === undefined || !same(draftOf(saved), row);
    return {
      draft: row,
      active: mode === "write" && row.key === draft?.key,
      dirty,
      preview,
      net: dirty ? preview.net : saved.net,
      effectiveUnitPrice: dirty ? preview.effectiveUnitPrice : saved.effective_unit_price,
    };
  });
  const clientChoices = mode === "client" && (included.size > 0 || Object.keys(quantities).length > 0);
  const totals = rows.some((row) => row.dirty) || clientChoices
    ? previewTotals(rows.map((row) => totalsLineOf(row.draft)), { docKind: docKindOf(document), documentDiscount: document.discount_basis_points, included: mode === "client" ? included : new Set() })
    : serverTotals(document);

  return {
    document,
    docKind: docKindOf(document),
    editable,
    modes: editable ? ALL_MODES : READ_MODES,
    mode,
    rows,
    activeKey: mode === "write" ? draft?.key : undefined,
    draft,
    panel,
    fieldErrors,
    focusField,
    notice,
    formError,
    saving: mutation.isPending,
    totals,
    included,
    setMode: (next) => void setMode(next),
    setPanel,
    edit(change) {
      if (latest.current.draft === undefined) return;
      const next = { ...latest.current.draft, ...change };
      latest.current = { ...latest.current, draft: next };
      setDraft(next);
      failed.current = undefined;
      setFieldErrors((errors) => withoutFields(errors, change));
      setFocusField(undefined);
    },
    select: (key) => void select(key),
    leave: () => void commit(),
    add: () => void add(),
    duplicate: () => void duplicate(),
    remove: () => void remove(),
    move: (offset) => void move(offset),
    toggleIncluded(key) {
      setIncluded((current) => {
        const next = new Set(current);
        if (!next.delete(key)) next.add(key);
        return next;
      });
    },
    chooseQuantity(key, quantity) {
      setQuantities((current) => ({ ...current, [key]: quantity }));
    },
  };
}
