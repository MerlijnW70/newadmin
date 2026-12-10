import { createApiClient, type components } from "@app/api-client";
import { QueryClient } from "@tanstack/react-query";
import { renderHook } from "@testing-library/react";
import type { ReactNode } from "react";
import { ApiProvider } from "../src/index";

export const BASE_URL = "https://api.test";

type Account = components["schemas"]["Account"];
type Respond = (request: Request) => Response | Promise<Response>;

export const account: Account = {
  user: { id: "u1", email: "owner@example.test", display_name: "Owner", locale: "nl" },
  organizations: [
    { id: "o1", name: "First", slug: "first", role: "owner", default_locale: "nl" },
    { id: "o2", name: "Second", slug: "second", role: "member", default_locale: "nl" },
  ],
};

export function jsonResponse(status: number, body: unknown): Response {
  return new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
}

export function errorResponse(
  status: number,
  code: string,
  fields: components["schemas"]["FieldErrorBody"][] = [],
): Response {
  return jsonResponse(status, { error: { code, message: code, request_id: "rid", fields } });
}

export function sessionResponse(activeOrganizationId: string | null = "o1"): Response {
  return jsonResponse(200, { account, active_organization_id: activeOrganizationId });
}

export function issuedResponse(status = 200): Response {
  return jsonResponse(status, { account, active_organization_id: "o1", csrf_token: "fresh" });
}

export interface FakeServer {
  fetch: (request: Request) => Promise<Response>;
  requests: Request[];
  paths(): string[];
}

export function fakeServer(routes: Record<string, Respond>): FakeServer {
  const requests: Request[] = [];
  const fetch = async (request: Request): Promise<Response> => {
    requests.push(request);
    const key = `${request.method} ${new URL(request.url).pathname}`;
    const respond = routes[key];
    if (respond === undefined) throw new Error(`unexpected request ${key}`);
    return respond(request);
  };
  return {
    fetch,
    requests,
    paths: () => requests.map((request) => `${request.method} ${new URL(request.url).pathname}`),
  };
}

export function createTestQueryClient(): QueryClient {
  return new QueryClient({ defaultOptions: { queries: { retryDelay: 0 } } });
}

export function renderWithApi<Result>(hook: () => Result, server: FakeServer) {
  const queryClient = createTestQueryClient();
  const client = createApiClient({ baseUrl: BASE_URL, fetch: server.fetch, getCsrfToken: () => "token" });
  const wrapper = ({ children }: { children: ReactNode }) => (
    <ApiProvider client={client} queryClient={queryClient}>
      {children}
    </ApiProvider>
  );
  return { ...renderHook(hook, { wrapper }), queryClient };
}

export async function bodyOf(request: Request | undefined): Promise<unknown> {
  if (request === undefined) throw new Error("no request was sent");
  return request.clone().json();
}
