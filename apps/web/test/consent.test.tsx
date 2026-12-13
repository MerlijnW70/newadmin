import { createApiClient, type components } from "@app/api-client";
import { messages, type Locale } from "@app/i18n";
import { ApiProvider } from "@app/logic";
import { QueryClient } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import { userEvent } from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { App } from "../src/App";

type Account = components["schemas"]["Account"];
type Respond = (request: Request) => Response | Promise<Response>;

const REQUEST_ID = "7f1c2a9e-0000-4000-8000-000000000001";
const SESSION = "GET /api/v1/auth/session";
const META = "GET /api/v1/meta";
const LOGIN = "POST /api/v1/auth/login";
const DOCUMENTS = "GET /api/v1/documents";
const LOAD = `GET /api/v1/oauth/requests/${REQUEST_ID}`;
const DECIDE = `POST /api/v1/oauth/requests/${REQUEST_ID}/decision`;
const REDIRECT = "https://client.example.com/cb?code=abc&state=xyz";

const account: Account = {
  user: { id: "u1", email: "owner@example.com", display_name: "Owner Person", locale: "en" },
  organizations: [{ id: "o1", name: "First Org", slug: "first", role: "owner", default_locale: "en" }],
};

const consentRequest: components["schemas"]["ConsentRequestBody"] = {
  client_name: "Example Agent",
  redirect_host: "client.example.com",
  scopes: ["tools:read"],
  organizations: [{ id: "o1", name: "First Org", role: "owner", tools: ["list_clients"] }],
};

function json(status: number, body: unknown): Response {
  return new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
}

function failure(status: number, code: string): Response {
  return json(status, { error: { code, message: code, request_id: "rid", fields: [] } });
}

function signedIn(): Response {
  return json(200, { account, active_organization_id: "o1" });
}

function meta(): Response {
  return json(200, { name: "Example App", slug: "example-app", version: "1.0.0" });
}

function visit(path: string) {
  const url = new URL(path, "http://localhost:5180");
  const assign = vi.fn<(url: string) => void>();
  vi.stubGlobal("location", { pathname: url.pathname, search: url.search, assign });
  return assign;
}

function renderApp(path: string, routes: Record<string, Respond>, locale: Locale = "en") {
  const assign = visit(path);
  const requests: Request[] = [];
  const known: Record<string, Respond> = { [META]: meta, [DOCUMENTS]: () => json(200, { documents: [], next_cursor: null }), ...routes };
  const fetch = async (request: Request): Promise<Response> => {
    requests.push(request);
    const key = `${request.method} ${new URL(request.url).pathname}`;
    const respond = known[key];
    if (respond === undefined) throw new Error(`unexpected request ${key}`);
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
  return { assign, requests, paths };
}

function title(): string | null {
  return screen.getByRole("heading", { level: 1 }).textContent;
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("consent route (R2)", () => {
  it("shows the consent screen for the request and navigates to redirect_to on approve", async () => {
    const { assign, requests, paths } = renderApp(`/oauth/consent?request=${REQUEST_ID}`, {
      [SESSION]: signedIn,
      [LOAD]: () => json(200, consentRequest),
      [DECIDE]: () => json(200, { redirect_to: REDIRECT }),
    });
    expect(await screen.findByText("Example Agent")).toBeTruthy();
    expect(title()).toBe(messages.en["consent.title"]);
    expect(screen.queryByRole("button", { name: messages.en["shell.sign_out"] })).toBeNull();
    await userEvent.setup().click(screen.getByRole("button", { name: messages.en["consent.approve"] }));
    await waitFor(() => expect(assign).toHaveBeenCalledExactlyOnceWith(REDIRECT));
    expect(screen.getByRole("status").textContent).toBe(messages.en["consent.redirecting"]);
    const decision = requests.find((request) => request.method === "POST");
    expect(decision?.headers.get("x-csrf-token")).toBe("test-csrf");
    expect(await decision?.clone().json()).toEqual({ approve: true, organization_id: "o1" });
    expect(paths().filter((path) => path === LOAD)).toHaveLength(1);
  });

  it("shows the login on the consent path when anonymous, then the consent screen after signing in", async () => {
    let loggedIn = false;
    const { paths } = renderApp(`/oauth/consent?request=${REQUEST_ID}`, {
      [SESSION]: () => (loggedIn ? signedIn() : failure(401, "unauthorized")),
      [LOGIN]: () => {
        loggedIn = true;
        return json(200, { account, active_organization_id: "o1", csrf_token: "fresh" });
      },
      [LOAD]: () => json(200, consentRequest),
    });
    const user = userEvent.setup();
    await user.type(await screen.findByLabelText(messages.en["field.email"]), "owner@example.com");
    expect(title()).toBe(messages.en["auth.login.title"]);
    expect(paths()).not.toContain(LOAD);
    await user.type(screen.getByLabelText(messages.en["field.password"]), "correct horse battery");
    await user.click(screen.getByRole("button", { name: messages.en["auth.login.submit"] }));
    expect(await screen.findByText("Example Agent")).toBeTruthy();
    expect(title()).toBe(messages.en["consent.title"]);
    expect(paths().filter((path) => path === LOGIN)).toHaveLength(1);
  });

  it("shows the login with the unavailable alert when the session fails on the consent path", async () => {
    const { paths } = renderApp(`/oauth/consent?request=${REQUEST_ID}`, {
      [SESSION]: () => failure(503, "unavailable"),
    });
    const message = await screen.findByText(messages.en["error.unavailable"]);
    expect(message.closest("[aria-live]")?.getAttribute("aria-live")).toBe("polite");
    expect(title()).toBe(messages.en["auth.login.title"]);
    expect(paths()).not.toContain(LOAD);
  });

  it("shows the expired state without a request parameter", async () => {
    for (const path of ["/oauth/consent", "/oauth/consent?request=", "/oauth/consent?other=1"]) {
      const { paths } = renderApp(path, { [SESSION]: signedIn }, "nl");
      await waitFor(() => expect(title()).toBe(messages.en["consent.expired"]));
      expect(screen.getByText(messages.en["consent.expired_hint"])).toBeTruthy();
      expect(screen.queryByRole("button")).toBeNull();
      expect(new Set(paths())).toEqual(new Set([SESSION, META]));
      cleanup();
    }
  });

  it("shows the expired state when the request is unknown", async () => {
    renderApp(`/oauth/consent?request=${REQUEST_ID}`, {
      [SESSION]: signedIn,
      [LOAD]: () => failure(410, "oauth_request_expired"),
    });
    await waitFor(() => expect(title()).toBe(messages.en["consent.expired"]));
  });

  it("keeps the signed-in shell on every other path", async () => {
    for (const path of ["/", `/oauth/consent/?request=${REQUEST_ID}`, `/oauth/authorize?request=${REQUEST_ID}`]) {
      const { paths } = renderApp(path, { [SESSION]: signedIn });
      expect(await screen.findByRole("banner")).toBeTruthy();
      expect(within(screen.getByRole("main")).getByRole("heading", { level: 1 }).textContent).toBe(messages.en["documents.title"]);
      await waitFor(() => expect(paths().sort()).toEqual([SESSION, DOCUMENTS, META]));
      cleanup();
    }
  });
});
