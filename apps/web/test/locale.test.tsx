import { createApiClient, type components } from "@app/api-client";
import { messages, type Locale } from "@app/i18n";
import { ApiProvider, SESSION_KEY } from "@app/logic";
import { QueryClient } from "@tanstack/react-query";
import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import { userEvent } from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { App } from "../src/App";

type Account = components["schemas"]["Account"];
type Respond = (request: Request) => Response | Promise<Response>;

const SESSION = "GET /api/v1/auth/session";
const META = "GET /api/v1/meta";
const LOGOUT = "POST /api/v1/auth/logout";
const DOCUMENTS = "GET /api/v1/documents";
const META_NAME = "Meta Name";

const dutchUser: Account = {
  user: { id: "u1", email: "owner@example.com", display_name: "Owner Person", locale: "nl" },
  organizations: [{ id: "o1", name: "First Org", slug: "first", role: "owner", default_locale: "en" }],
};

function json(status: number, body: unknown): Response {
  return new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
}

function anonymous(): Response {
  return json(401, { error: { code: "unauthorized", message: "unauthorized", request_id: "rid", fields: [] } });
}

function renderApp(routes: Record<string, Respond>, locale: Locale) {
  const known: Record<string, Respond> = {
    [META]: () => json(200, { name: META_NAME, slug: "meta-name", version: "1.0.0" }),
    [DOCUMENTS]: () => json(200, { documents: [], next_cursor: null }),
    ...routes,
  };
  const fetch = async (request: Request): Promise<Response> => {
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
  return queryClient;
}

beforeEach(() => {
  window.history.replaceState(null, "", "/");
  document.documentElement.lang = "";
  document.title = "before";
});

afterEach(cleanup);

describe("App locale (E2)", () => {
  it("shows Dutch for a user who saved nl with an English browser, and the browser language after sign-out", async () => {
    renderApp({ [SESSION]: () => json(200, { account: dutchUser, active_organization_id: "o1" }), [LOGOUT]: () => new Response(null, { status: 204 }) }, "en");
    const signOut = await screen.findByRole("button", { name: messages.nl["shell.sign_out"] });
    expect(document.documentElement.lang).toBe("nl");
    expect(screen.getByRole("heading", { level: 1, name: messages.nl["documents.title"] })).toBeTruthy();
    await userEvent.setup().click(signOut);
    expect(await screen.findByRole("heading", { level: 1, name: messages.en["auth.login.title"] })).toBeTruthy();
    expect(document.documentElement.lang).toBe("en");
  });

  it("switches to an organization's default when the user has no saved locale, without a reload", async () => {
    const { locale: _saved, ...user } = dutchUser.user;
    const organizations = [
      { id: "o1", name: "First Org", slug: "first", role: "owner", default_locale: "nl" },
      { id: "o2", name: "Second Org", slug: "second", role: "member", default_locale: "en" },
    ];
    const unsaved = { user, organizations };
    const queryClient = renderApp({ [SESSION]: () => json(200, { account: unsaved, active_organization_id: "o1" }) }, "en");
    expect(await screen.findByRole("heading", { level: 1, name: messages.nl["documents.title"] })).toBeTruthy();
    expect(document.documentElement.lang).toBe("nl");
    const session = queryClient.getQueryData<{ status: string }>(SESSION_KEY);
    act(() => queryClient.setQueryData(SESSION_KEY, { ...session, activeOrganizationId: "o2" }));
    expect(await screen.findByRole("heading", { level: 1, name: messages.en["documents.title"] })).toBeTruthy();
    expect(document.documentElement.lang).toBe("en");
  });

  it("uses the browser language while signed out", async () => {
    renderApp({ [SESSION]: anonymous }, "nl");
    expect(await screen.findByRole("heading", { level: 1, name: messages.nl["auth.login.title"] })).toBeTruthy();
    expect(document.documentElement.lang).toBe("nl");
  });
});

describe("App document title (R4)", () => {
  it("names the splash and the signed-in shell after the app", async () => {
    let finish: (response: Response) => void = () => undefined;
    renderApp({ [SESSION]: () => new Promise<Response>((done) => (finish = done)) }, "en");
    await waitFor(() => expect(document.title).toBe(META_NAME));
    document.title = "before";
    await act(async () => finish(json(200, { account: dutchUser, active_organization_id: "o1" })));
    expect(await screen.findByRole("banner")).toBeTruthy();
    expect(document.title).toBe(META_NAME);
  });

  it("titles the sign-in screen with the screen title and the app name", async () => {
    renderApp({ [SESSION]: anonymous }, "en");
    await waitFor(() => expect(document.title).toBe(`${messages.en["auth.login.title"]} · ${META_NAME}`));
    await userEvent.setup().click(screen.getByRole("button", { name: messages.en["auth.login.switch_to_register"] }));
    expect(document.title).toBe(`${messages.en["auth.register.title"]} · ${META_NAME}`);
  });
});
