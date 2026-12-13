import createClient, { type Client } from "openapi-fetch";
import { readBrowserCsrfToken } from "./csrf";
import type { paths } from "./generated/schema";

export const CSRF_HEADER = "x-csrf-token";

const CSRF_EXEMPT_METHODS = new Set(["GET", "HEAD", "OPTIONS"]);

export interface ApiClientOptions {
  baseUrl: string;
  fetch?: (input: Request) => Promise<Response>;
  getCsrfToken?: () => string | undefined;
}

export function requiresCsrf(method: string): boolean {
  return !CSRF_EXEMPT_METHODS.has(method);
}

export function createApiClient({ getCsrfToken = readBrowserCsrfToken, ...options }: ApiClientOptions): Client<paths> {
  const client = createClient<paths>({ ...options, credentials: "same-origin" });
  client.use({
    onRequest({ request }) {
      const token = requiresCsrf(request.method) ? getCsrfToken() : undefined;
      if (token !== undefined) request.headers.set(CSRF_HEADER, token);
    },
  });
  return client;
}
