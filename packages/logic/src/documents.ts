import { ApiError, unwrap, type components } from "@app/api-client";
import { useInfiniteQuery, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import type { LinesDocument } from "./document_lines";
import { fieldErrorsFrom, formErrorFrom, type ErrorCode, type FieldErrors } from "./form";
import { useApiClient, type ApiClient } from "./provider";

export type DocumentSummary = components["schemas"]["DocumentSummary"];
export type DocumentKind = components["schemas"]["DocumentKind"];
export type DocumentStatus = components["schemas"]["DocumentStatus"];
export type DocumentFilter = "all" | "quote" | "invoice";
export type NewDocumentKind = "quote" | "invoice";
export type ClientField = "client";

export interface ClientOption {
  readonly id: string;
  readonly name: string;
}

export interface DocumentListView {
  readonly status: "loading" | "ready" | "error";
  readonly documents: readonly DocumentSummary[];
  readonly hasMore: boolean;
  readonly loadingMore: boolean;
  readonly formError: ErrorCode | undefined;
  loadMore(): void;
}

export interface ClientOptionsView {
  readonly status: "loading" | "ready" | "error";
  readonly clients: readonly ClientOption[];
  readonly formError: ErrorCode | undefined;
}

export interface CreateDocumentView {
  readonly creating: boolean;
  readonly formError: ErrorCode | undefined;
  readonly fieldErrors: FieldErrors<ClientField>;
  create(kind: NewDocumentKind, clientId: string): Promise<string | undefined>;
}

export type DocumentState =
  | { readonly status: "loading" }
  | { readonly status: "not_found" }
  | { readonly status: "error"; readonly formError: ErrorCode }
  | { readonly status: "ready"; readonly document: LinesDocument; readonly clientName: string };

interface LoadedDocument {
  readonly document: LinesDocument;
  readonly clientName: string;
}

export const DOCUMENTS_KEY = "documents";
export const DOCUMENT_KEY = "document";
export const CLIENT_OPTIONS_KEY = "client-options";
export const PAGE_SIZE = 50;

const NOT_FOUND = 404;
const NO_DOCUMENTS: readonly DocumentSummary[] = [];
const NO_CLIENTS: readonly ClientOption[] = [];
const CLIENT_FIELDS: ReadonlyMap<string, ClientField> = new Map([["client_id", "client"]]);

export function businessToday(now: Date, timeZone: string | undefined): string {
  const format = new Intl.DateTimeFormat("en-CA", { timeZone, year: "numeric", month: "2-digit", day: "2-digit" });
  const parts = Object.fromEntries(format.formatToParts(now).map((part) => [part.type, part.value]));
  return `${parts.year}-${parts.month}-${parts.day}`;
}

export function isNotFound(error: unknown): boolean {
  return error instanceof ApiError && error.status === NOT_FOUND;
}

export function useDocumentList({ kind }: { kind?: NewDocumentKind }): DocumentListView {
  const client = useApiClient();
  const query = useInfiniteQuery({
    queryKey: [DOCUMENTS_KEY, kind ?? "all"],
    initialPageParam: "",
    queryFn: async ({ pageParam }) => {
      const filter = kind === undefined ? {} : { kind };
      const cursor = pageParam === "" ? {} : { cursor: pageParam };
      return unwrap(await client.GET("/api/v1/documents", { params: { query: { limit: PAGE_SIZE, ...filter, ...cursor } } }));
    },
    getNextPageParam: (page) => page.next_cursor ?? undefined,
  });
  const pages = query.data?.pages;
  return {
    status: pages !== undefined ? "ready" : query.isError ? "error" : "loading",
    documents: pages === undefined ? NO_DOCUMENTS : pages.flatMap((page) => page.documents),
    hasMore: query.hasNextPage,
    loadingMore: query.isFetchingNextPage,
    formError: query.isError ? formErrorFrom(query.error) : undefined,
    loadMore() {
      if (query.hasNextPage && !query.isFetchingNextPage) void query.fetchNextPage();
    },
  };
}

async function allClients(client: ApiClient): Promise<ClientOption[]> {
  const clients: ClientOption[] = [];
  let cursor: string | undefined;
  do {
    const after = cursor === undefined ? {} : { cursor };
    const page = unwrap(await client.GET("/api/v1/clients", { params: { query: { archived: false, limit: PAGE_SIZE, ...after } } }));
    clients.push(...page.clients.map(({ id, name }) => ({ id, name })));
    cursor = page.next_cursor ?? undefined;
  } while (cursor !== undefined);
  return clients.sort((a, b) => a.name.localeCompare(b.name));
}

export function useClientOptions(): ClientOptionsView {
  const client = useApiClient();
  const query = useQuery({ queryKey: [CLIENT_OPTIONS_KEY], queryFn: () => allClients(client) });
  return {
    status: query.status === "pending" ? "loading" : query.status === "error" ? "error" : "ready",
    clients: query.data ?? NO_CLIENTS,
    formError: query.isError ? formErrorFrom(query.error) : undefined,
  };
}

export function useCreateDocument(): CreateDocumentView {
  const client = useApiClient();
  const queryClient = useQueryClient();
  const [fieldErrors, setFieldErrors] = useState<FieldErrors<ClientField>>({});
  const [formError, setFormError] = useState<ErrorCode | undefined>(undefined);
  const mutation = useMutation({
    mutationFn: async ({ kind, clientId }: { kind: NewDocumentKind; clientId: string }) =>
      unwrap(await client.POST("/api/v1/documents", { body: { kind, header: { client_id: clientId } } })),
  });
  return {
    creating: mutation.isPending,
    formError,
    fieldErrors,
    async create(kind, clientId) {
      setFieldErrors({});
      setFormError(undefined);
      try {
        const created = await mutation.mutateAsync({ kind, clientId });
        void queryClient.invalidateQueries({ queryKey: [DOCUMENTS_KEY] });
        return created.id;
      } catch (error) {
        const errors = fieldErrorsFrom(error, CLIENT_FIELDS);
        setFieldErrors(errors.client === undefined ? {} : { client: errors.client });
        setFormError(formErrorFrom(error, CLIENT_FIELDS));
        return undefined;
      }
    },
  };
}

async function loadDocument(client: ApiClient, id: string): Promise<LoadedDocument> {
  const document = unwrap(await client.GET("/api/v1/documents/{id}", { params: { path: { id } } }));
  if (document.buyer) return { document, clientName: document.buyer.name };
  const owner = unwrap(await client.GET("/api/v1/clients/{id}", { params: { path: { id: document.client_id } } }));
  return { document, clientName: owner.name };
}

export function useDocument(id: string): DocumentState {
  const client = useApiClient();
  const query = useQuery({ queryKey: [DOCUMENT_KEY, id], queryFn: () => loadDocument(client, id) });
  if (query.status === "pending") return { status: "loading" };
  if (query.status === "error") {
    if (isNotFound(query.error)) return { status: "not_found" };
    return { status: "error", formError: formErrorFrom(query.error) ?? "unavailable" };
  }
  return { status: "ready", document: query.data.document, clientName: query.data.clientName };
}
