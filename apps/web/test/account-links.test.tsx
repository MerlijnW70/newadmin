import { createApiClient, type components } from "@app/api-client";
import { messages, type Locale } from "@app/i18n";
import { ApiProvider } from "@app/logic";
import { QueryClient } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import { userEvent } from "@testing-library/user-event";
import { StrictMode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { App } from "../src/App";

type Account = components["schemas"]["Account"];
type Respond = (request: Request) => Response | Promise<Response>;

const SESSION = "GET /api/v1/auth/session";
const META = "GET /api/v1/meta";
const LOGIN = "POST /api/v1/auth/login";
const REGISTER = "POST /api/v1/auth/register";
const VERIFY = "POST /api/v1/auth/verify-email";
const RESEND = "POST /api/v1/account/verify-email/resend";
const RESET_REQUEST = "POST /api/v1/auth/password-reset";
const RESET_CONFIRM = "POST /api/v1/auth/password-reset/confirm";
const TOKEN = "mail-token-1";

const account: Account = {
  user: { id: "u1", email: "owner@example.com", display_name: "Owner Person", locale: "en" },
  organizations: [{ id: "o1", name: "First Org", slug: "first", role: "owner", default_locale: "en" }],
};

function json(status: number, body: unknown): Response {
  return new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
}

function failure(status: number, code: string): Response {
  return json(status, { error: { code, message: code, request_id: "rid", fields: [] } });
}

function session(verified: boolean): Response {
  return json(200, { account, active_organization_id: "o1", email_verified: verified });
}

function anonymous(): Response {
  return failure(401, "unauthorized");
}

function noContent(status: number): Response {
  return new Response(null, { status });
}

function meta(): Response {
  return json(200, { name: "Example App", slug: "example-app", version: "1.0.0" });
}

function visit(path: string) {
  const url = new URL(path, "http://localhost:5180");
  const assign = vi.fn<(url: string) => void>();
  const replaceState = vi.fn<History["replaceState"]>();
  vi.stubGlobal("location", { pathname: url.pathname, search: url.search, hash: url.hash, assign });
  vi.stubGlobal("history", { state: null, replaceState });
  return { assign, replaceState };
}

function renderApp(routes: Record<string, Respond>, locale: Locale = "en") {
  const requests: Request[] = [];
  const known: Record<string, Respond> = {
    [META]: meta,
    "GET /api/v1/documents": () => json(200, { documents: [], next_cursor: null }),
    ...routes,
  };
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
    <StrictMode>
      <ApiProvider client={client} queryClient={queryClient}>
        <App locale={locale} />
      </ApiProvider>
    </StrictMode>,
  );
  const paths = () => requests.map((request) => `${request.method} ${new URL(request.url).pathname}`);
  const count = (path: string) => paths().filter((entry) => entry === path).length;
  return { requests, paths, count };
}

function title(): string | null {
  return screen.getByRole("heading", { level: 1 }).textContent;
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("fragment handling (R1, R2)", () => {
  it("removes the fragment from the real URL after load and keeps path and query", async () => {
    window.history.replaceState(null, "", `/verify-email?lang=en#token=${TOKEN}`);
    const { requests, count } = renderApp({ [SESSION]: anonymous, [VERIFY]: () => noContent(204) });
    expect(window.location.hash).toBe("");
    expect(window.location.pathname).toBe("/verify-email");
    expect(window.location.search).toBe("?lang=en");
    await waitFor(() => expect(screen.getByRole("status").textContent).toBe(messages.en["verify.verified"]));
    expect(count(VERIFY)).toBe(1);
    const verify = requests.find((request) => request.method === "POST");
    expect(await verify?.clone().json()).toEqual({ token: TOKEN });
    window.history.replaceState(null, "", "/");
  });
});

describe("verify-email route (R2, R3)", () => {
  it("verifies signed out and continues to the home page", async () => {
    const { assign, replaceState } = visit(`/verify-email#token=${TOKEN}`);
    const { count } = renderApp({ [SESSION]: anonymous, [VERIFY]: () => noContent(204) }, "nl");
    expect(title()).toBe(messages.nl["verify.title"]);
    expect(replaceState).toHaveBeenCalledWith(null, "", "/verify-email");
    await waitFor(() => expect(screen.getByRole("status").textContent).toBe(messages.nl["verify.verified"]));
    await userEvent.setup().click(screen.getByRole("button", { name: messages.nl["verify.continue"] }));
    expect(assign).toHaveBeenCalledExactlyOnceWith("/");
    expect(count(VERIFY)).toBe(1);
    expect(count(SESSION)).toBe(1);
  });

  it("verifies signed in as someone else and refreshes that session (E2)", async () => {
    visit(`/verify-email#token=${TOKEN}`);
    let finish: (response: Response) => void = () => undefined;
    const { count } = renderApp({
      [SESSION]: () => session(false),
      [VERIFY]: () => new Promise<Response>((done) => (finish = done)),
    });
    await waitFor(() => expect(count(SESSION)).toBe(1));
    await waitFor(() => expect(count(VERIFY)).toBe(1));
    await new Promise((done) => setTimeout(done, 20));
    finish(noContent(204));
    await waitFor(() => expect(count(SESSION)).toBe(2));
    expect(screen.getByRole("status").textContent).toBe(messages.en["verify.verified"]);
    expect(screen.queryByRole("button", { name: messages.en["shell.sign_out"] })).toBeNull();
  });

  it("shows the invalid state for a used link (E1)", async () => {
    visit(`/verify-email#token=${TOKEN}`);
    renderApp({ [SESSION]: anonymous, [VERIFY]: () => failure(400, "token_invalid") });
    await waitFor(() => expect(screen.getByRole("alert").textContent).toBe(messages.en["verify.invalid"]));
    expect(title()).toBe(messages.en["verify.title"]);
  });

  it("shows the invalid state without calling the API when there is no token (E3)", async () => {
    visit("/verify-email");
    const { paths } = renderApp({ [SESSION]: () => session(false) });
    expect(screen.getByRole("alert").textContent).toBe(messages.en["verify.invalid"]);
    await waitFor(() => expect(new Set(paths())).toEqual(new Set([SESSION, META])));
  });
});

describe("reset-password route (R2, R5)", () => {
  it("sets a new password signed out and signs in from the done state", async () => {
    const { assign } = visit(`/reset-password#token=${TOKEN}`);
    const { requests } = renderApp({ [SESSION]: anonymous, [RESET_CONFIRM]: () => noContent(204) });
    const password = crypto.randomUUID();
    const user = userEvent.setup();
    expect(title()).toBe(messages.en["reset.confirm.title"]);
    await user.type(screen.getByLabelText(messages.en["field.new_password"]), password);
    await user.type(screen.getByLabelText(messages.en["field.repeat_password"]), password);
    await user.click(screen.getByRole("button", { name: messages.en["reset.confirm.submit"] }));
    await waitFor(() => expect(screen.getByRole("status").textContent).toBe(messages.en["reset.confirm.done"]));
    const confirm = requests.find((request) => request.method === "POST");
    expect(await confirm?.clone().json()).toEqual({ token: TOKEN, new_password: password });
    await user.click(screen.getByRole("button", { name: messages.en["auth.login.submit"] }));
    expect(assign).toHaveBeenCalledExactlyOnceWith("/");
  });

  it("shows the reset page signed in instead of the shell", async () => {
    visit(`/reset-password#token=${TOKEN}`);
    const { count } = renderApp({ [SESSION]: () => session(false) }, "nl");
    await waitFor(() => expect(count(SESSION)).toBe(1));
    await waitFor(() => expect(title()).toBe(messages.en["reset.confirm.title"]));
    expect(screen.queryByRole("button", { name: messages.en["shell.sign_out"] })).toBeNull();
  });

  it("offers a new link for an invalid token and goes back to the home page (E1)", async () => {
    const { assign } = visit(`/reset-password#token=${TOKEN}`);
    const { count } = renderApp({
      [SESSION]: anonymous,
      [RESET_CONFIRM]: () => failure(400, "token_invalid"),
      [RESET_REQUEST]: () => noContent(202),
    });
    const password = crypto.randomUUID();
    const user = userEvent.setup();
    await user.type(screen.getByLabelText(messages.en["field.new_password"]), password);
    await user.type(screen.getByLabelText(messages.en["field.repeat_password"]), password);
    await user.click(screen.getByRole("button", { name: messages.en["reset.confirm.submit"] }));
    await user.click(await screen.findByRole("button", { name: messages.en["reset.request_new_link"] }));
    expect(title()).toBe(messages.en["reset.request.title"]);
    await user.type(screen.getByLabelText(messages.en["field.email"]), "owner@example.com");
    await user.click(screen.getByRole("button", { name: messages.en["reset.request.submit"] }));
    await waitFor(() => expect(screen.getByRole("status").textContent).toBe(messages.en["reset.request.sent"]));
    expect(count(RESET_REQUEST)).toBe(1);
    await user.click(screen.getByRole("button", { name: messages.en["auth.back_to_login"] }));
    expect(assign).toHaveBeenCalledExactlyOnceWith("/");
  });

  it("shows the invalid state without calling the API when there is no token (E3)", async () => {
    visit("/reset-password#token=");
    const { paths } = renderApp({ [SESSION]: anonymous });
    expect(screen.getByRole("alert").textContent).toBe(messages.en["reset.confirm.invalid"]);
    await waitFor(() => expect(new Set(paths())).toEqual(new Set([SESSION, META])));
  });
});

describe("login and shell (R4, R6)", () => {
  it("requests a reset link from the login screen and returns to sign in", async () => {
    visit("/");
    const { count } = renderApp({ [SESSION]: anonymous, [RESET_REQUEST]: () => failure(404, "not_found") });
    const user = userEvent.setup();
    await user.click(await screen.findByRole("button", { name: messages.en["auth.login.forgot_password"] }));
    expect(title()).toBe(messages.en["reset.request.title"]);
    await user.type(screen.getByLabelText(messages.en["field.email"]), "nobody@example.com");
    await user.click(screen.getByRole("button", { name: messages.en["reset.request.submit"] }));
    await waitFor(() => expect(screen.getByRole("status").textContent).toBe(messages.en["reset.request.sent"]));
    expect(count(RESET_REQUEST)).toBe(1);
    await user.click(screen.getByRole("button", { name: messages.en["auth.back_to_login"] }));
    expect(title()).toBe(messages.en["auth.login.title"]);
  });

  it("shows the verify notice when unverified and resends the link", async () => {
    visit("/");
    const { count } = renderApp({ [SESSION]: () => session(false), [RESEND]: () => noContent(202) });
    const notice = await screen.findByRole("region", { name: messages.en["verify.title"] });
    const button = within(notice).getByRole("button", { name: messages.en["verify.notice.resend"] });
    await userEvent.setup().click(button);
    await waitFor(() => expect(within(notice).getByRole("status").textContent).toBe(messages.en["verify.notice.sent"]));
    expect(button.hasAttribute("disabled")).toBe(false);
    expect(button.getAttribute("aria-disabled")).toBe("true");
    expect(document.activeElement).toBe(button);
    expect(count(RESEND)).toBe(1);
  });

  it("hides the notice after a 409 email_already_verified", async () => {
    visit("/");
    let verified = false;
    const { count } = renderApp({
      [SESSION]: () => session(verified),
      [RESEND]: () => {
        verified = true;
        return failure(409, "email_already_verified");
      },
    });
    const notice = await screen.findByRole("region", { name: messages.en["verify.title"] });
    await userEvent.setup().click(within(notice).getByRole("button"));
    await waitFor(() => expect(screen.queryByRole("region")).toBeNull());
    expect(count(SESSION)).toBe(2);
    expect(screen.getByRole("banner")).toBeTruthy();
  });

  it("shows no notice for a verified session", async () => {
    visit("/");
    renderApp({ [SESSION]: () => session(true) });
    expect(await screen.findByRole("banner")).toBeTruthy();
    expect(screen.queryByRole("region")).toBeNull();
  });

  it("shows the notice right after registering, without a reload (R6b)", async () => {
    visit("/");
    let registered = false;
    let finishSession: (response: Response) => void = () => undefined;
    const { count } = renderApp({
      [SESSION]: () => {
        if (!registered) return anonymous();
        return new Promise<Response>((done) => (finishSession = done));
      },
      [REGISTER]: () => {
        registered = true;
        return json(201, { account, active_organization_id: "o1", csrf_token: "fresh" });
      },
    });
    const user = userEvent.setup();
    await user.click(await screen.findByRole("button", { name: messages.en["auth.login.switch_to_register"] }));
    await user.type(screen.getByLabelText(messages.en["field.email"]), "new@example.com");
    await user.type(screen.getByLabelText(messages.en["field.password"]), crypto.randomUUID());
    await user.type(screen.getByLabelText(messages.en["field.display_name"]), "New Person");
    await user.type(screen.getByLabelText(messages.en["field.organization_name"]), "New Org");
    await user.click(screen.getByRole("button", { name: messages.en["auth.register.submit"] }));
    expect(await screen.findByRole("button", { name: messages.en["shell.sign_out"] })).toBeTruthy();
    expect(screen.queryByRole("region")).toBeNull();
    await waitFor(() => expect(count(SESSION)).toBe(2));
    finishSession(session(false));
    expect(await screen.findByRole("region", { name: messages.en["verify.title"] })).toBeTruthy();
    expect(count(REGISTER)).toBe(1);
  });

  it("refreshes the session after signing in and hides the notice for a verified user", async () => {
    visit("/");
    let loggedIn = false;
    const { count } = renderApp({
      [SESSION]: () => (loggedIn ? session(true) : anonymous()),
      [LOGIN]: () => {
        loggedIn = true;
        return json(200, { account, active_organization_id: "o1", csrf_token: "fresh" });
      },
    });
    const user = userEvent.setup();
    await user.type(await screen.findByLabelText(messages.en["field.email"]), "owner@example.com");
    await user.type(screen.getByLabelText(messages.en["field.password"]), crypto.randomUUID());
    await user.click(screen.getByRole("button", { name: messages.en["auth.login.submit"] }));
    expect(await screen.findByRole("button", { name: messages.en["shell.sign_out"] })).toBeTruthy();
    await waitFor(() => expect(count(SESSION)).toBe(2));
    expect(screen.queryByRole("region")).toBeNull();
  });
});
