import { createApiClient, type components } from "@app/api-client";
import { DEFAULT_LOCALE, messages, type Locale } from "@app/i18n";
import { ApiProvider } from "@app/logic";
import { QueryClient } from "@tanstack/react-query";
import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import { userEvent } from "@testing-library/user-event";
import { existsSync, mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "../src/App";
import { DEFAULT_BACKEND_URL, readEnv } from "../src/env";
import { REPO_ROOT } from "../vite.config";

type Account = components["schemas"]["Account"];
type Respond = (request: Request) => Response | Promise<Response>;

const WEB_ROOT = join(import.meta.dirname, "..");
const DIST = join(WEB_ROOT, "dist");
const BUILD_HINT = "run pnpm --filter @app/web run build first";
const SESSION = "GET /api/v1/auth/session";
const META = "GET /api/v1/meta";
const LOGIN = "POST /api/v1/auth/login";
const LOGOUT = "POST /api/v1/auth/logout";
const REGISTER = "POST /api/v1/auth/register";
const DOCUMENTS = "GET /api/v1/documents";
const META_NAME = "Meta Name";

const account: Account = {
  user: { id: "u1", email: "owner@example.test", display_name: "Owner Person", locale: "en" },
  organizations: [
    { id: "o1", name: "First Org", slug: "first", role: "owner", default_locale: "en" },
    { id: "o2", name: "Second Org", slug: "second", role: "member", default_locale: "en" },
  ],
};

function json(status: number, body: unknown): Response {
  return new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
}

function failure(status: number, code: string): Response {
  return json(status, { error: { code, message: code, request_id: "rid", fields: [] } });
}

function noDocuments(): Response {
  return json(200, { documents: [], next_cursor: null });
}

function meta(): Response {
  return json(200, { name: META_NAME, slug: "meta-name", version: "1.0.0" });
}

function fakeServer(routes: Record<string, Respond>) {
  const requests: Request[] = [];
  const fetch = async (request: Request): Promise<Response> => {
    requests.push(request);
    const key = `${request.method} ${new URL(request.url).pathname}`;
    const respond = routes[key];
    if (respond === undefined) throw new Error(`unexpected request ${key}`);
    return respond(request);
  };
  const paths = () => requests.map((request) => `${request.method} ${new URL(request.url).pathname}`);
  return { fetch, requests, paths };
}

function renderApp(routes: Record<string, Respond>, locale: Locale = "en") {
  const server = fakeServer({ [DOCUMENTS]: noDocuments, ...routes });
  const client = createApiClient({ baseUrl: "http://app.test", fetch: server.fetch, getCsrfToken: () => "test-csrf" });
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const result = render(
    <ApiProvider client={client} queryClient={queryClient}>
      <App locale={locale} />
    </ApiProvider>,
  );
  return { ...result, server };
}

async function register() {
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: messages.en["auth.login.switch_to_register"] }));
  await user.type(screen.getByLabelText(messages.en["field.email"]), "owner@example.test");
  await user.type(screen.getByLabelText(messages.en["field.password"]), "correct horse battery");
  await user.type(screen.getByLabelText(messages.en["field.display_name"]), "Owner Person");
  await user.type(screen.getByLabelText(messages.en["field.organization_name"]), "First Org");
  await user.click(screen.getByRole("button", { name: messages.en["auth.register.submit"] }));
  return user;
}

function heading(level: number): string | null {
  return screen.getByRole("heading", { level }).textContent;
}

function listHeading(): string | null {
  return within(screen.getByRole("main")).getByRole("heading", { level: 1 }).textContent;
}

function announced(text: string) {
  expect(screen.getByText(text).closest("[aria-live]")?.getAttribute("aria-live")).toBe("polite");
}

beforeEach(() => {
  document.title = "before";
});

afterEach(cleanup);

describe("App session gate", () => {
  it("shows the localized splash while the session loads", async () => {
    renderApp({ [SESSION]: () => new Promise<Response>(() => undefined), [META]: meta }, "nl");
    expect(screen.getByRole("status").textContent).toBe(messages.nl["shell.loading"]);
    await waitFor(() => expect(document.title).toBe(META_NAME));
    expect(screen.queryByRole("form")).toBeNull();
  });

  it("shows login with the meta name as heading and document title on a 401 (E3)", async () => {
    const { server } = renderApp({ [SESSION]: () => failure(401, "unauthorized"), [META]: meta });
    await waitFor(() => expect(screen.getByText(META_NAME).tagName).toBe("P"));
    expect(heading(1)).toBe(messages.en["auth.login.title"]);
    expect(document.title).toBe(`${messages.en["auth.login.title"]} · ${META_NAME}`);
    expect(document.querySelector('[aria-live="polite"]')?.textContent).toBe("");
    expect(server.paths().sort()).toEqual([SESSION, META]);
  });

  it("switches between login and register and back (E3)", async () => {
    renderApp({ [SESSION]: () => failure(401, "unauthorized"), [META]: meta });
    const user = userEvent.setup();
    await user.click(await screen.findByRole("button", { name: messages.en["auth.login.switch_to_register"] }));
    expect(heading(1)).toBe(messages.en["auth.register.title"]);
    expect(screen.getByLabelText(messages.en["field.organization_name"])).toBeTruthy();
    await user.click(screen.getByRole("button", { name: messages.en["auth.register.switch_to_login"] }));
    expect(heading(1)).toBe(messages.en["auth.login.title"]);
    expect(screen.queryByLabelText(messages.en["field.organization_name"])).toBeNull();
  });

  it("keeps what each form was given when switching modes", async () => {
    renderApp({ [SESSION]: () => failure(401, "unauthorized"), [META]: meta });
    const user = userEvent.setup();
    await user.type(await screen.findByLabelText(messages.en["field.email"]), "login@example.test");
    await user.click(screen.getByRole("button", { name: messages.en["auth.login.switch_to_register"] }));
    expect(screen.getByLabelText<HTMLInputElement>(messages.en["field.email"]).value).toBe("");
    await user.type(screen.getByLabelText(messages.en["field.display_name"]), "New Person");
    await user.click(screen.getByRole("button", { name: messages.en["auth.register.switch_to_login"] }));
    expect(screen.getByLabelText<HTMLInputElement>(messages.en["field.email"]).value).toBe("login@example.test");
    await user.click(screen.getByRole("button", { name: messages.en["auth.login.switch_to_register"] }));
    expect(screen.getByLabelText<HTMLInputElement>(messages.en["field.display_name"]).value).toBe("New Person");
  });

  it("shows the neutral check-your-email state on a 202 and links back to sign-in", async () => {
    const { server } = renderApp({
      [SESSION]: () => failure(401, "unauthorized"),
      [META]: meta,
      [REGISTER]: () => new Response(null, { status: 202, headers: { "content-length": "0" } }),
    });
    const user = await register();
    await waitFor(() => expect(heading(1)).toBe(messages.en["auth.register.pending.title"]));
    expect(screen.getByRole("status").textContent).toBe(messages.en["auth.register.pending"]);
    expect(server.paths().filter((path) => path === REGISTER)).toHaveLength(1);
    expect(server.paths().filter((path) => path === SESSION)).toHaveLength(1);
    await user.click(screen.getByRole("button", { name: messages.en["auth.back_to_login"] }));
    expect(heading(1)).toBe(messages.en["auth.login.title"]);
  });

  it("signs in after a 201 from register", async () => {
    let registered = false;
    renderApp({
      [SESSION]: () => (registered ? json(200, { account, active_organization_id: "o1" }) : failure(401, "unauthorized")),
      [META]: meta,
      [REGISTER]: () => {
        registered = true;
        return json(201, { account, active_organization_id: "o1", csrf_token: "fresh", password_change_required: false });
      },
    });
    await register();
    const header = await screen.findByRole("banner");
    expect(within(header).getByRole("heading", { level: 1 }).textContent).toBe(META_NAME);
    expect(screen.queryByRole("heading", { name: messages.en["auth.register.pending.title"] })).toBeNull();
  });

  it("uses the neutral fallback name in the layout and the title until meta is known", async () => {
    renderApp({ [SESSION]: () => failure(401, "unauthorized"), [META]: () => failure(500, "internal") }, "nl");
    await waitFor(() => expect(heading(1)).toBe(messages.nl["auth.login.title"]));
    expect(screen.getByText(messages.nl["shell.app_name_fallback"]).tagName).toBe("P");
    const fallback = `${messages.nl["auth.login.title"]} · ${messages.nl["shell.app_name_fallback"]}`;
    expect(document.title).toBe(fallback);
  });

  it("signs in, shows the active organization and signs out with the CSRF header (E4)", async () => {
    let loggedIn = false;
    const { server } = renderApp({
      [SESSION]: () => (loggedIn ? json(200, { account, active_organization_id: "o2" }) : failure(401, "unauthorized")),
      [META]: meta,
      [LOGIN]: () => {
        loggedIn = true;
        return json(200, { account, active_organization_id: "o2", csrf_token: "fresh" });
      },
      [LOGOUT]: () => {
        loggedIn = false;
        return new Response(null, { status: 204 });
      },
    });
    const user = userEvent.setup();
    await user.type(await screen.findByLabelText(messages.en["field.email"]), "owner@example.test");
    await user.type(screen.getByLabelText(messages.en["field.password"]), "correct horse battery");
    await user.click(screen.getByRole("button", { name: messages.en["auth.login.submit"] }));
    const header = await screen.findByRole("banner");
    expect(within(header).getByRole("heading", { level: 1 }).textContent).toBe(META_NAME);
    const values = within(header).getAllByRole("definition").map((value) => value.textContent);
    expect(values).toEqual(["Second Org", "Owner Person"]);
    expect(listHeading()).toBe(messages.en["documents.title"]);
    await waitFor(() => expect(server.paths().filter((path) => path === SESSION)).toHaveLength(2));
    const loginRequest = server.requests.find((request) => new URL(request.url).pathname === "/api/v1/auth/login");
    expect(await loginRequest?.clone().json()).toEqual({ email: "owner@example.test", password: "correct horse battery" });
    await user.click(screen.getByRole("button", { name: messages.en["shell.sign_out"] }));
    await waitFor(() => expect(heading(1)).toBe(messages.en["auth.login.title"]));
    const logout = server.requests.find((request) => new URL(request.url).pathname === "/api/v1/auth/logout");
    expect(logout?.method).toBe("POST");
    expect(logout?.headers.get("x-csrf-token")).toBe("test-csrf");
    expect(server.paths().filter((path) => path === LOGOUT)).toHaveLength(1);
    expect(screen.queryByRole("button", { name: messages.en["shell.sign_out"] })).toBeNull();
  });

  it("marks sign-out busy while the logout request is pending", async () => {
    renderApp({
      [SESSION]: () => json(200, { account, active_organization_id: "o1" }),
      [META]: meta,
      [LOGOUT]: () => new Promise<Response>(() => undefined),
    });
    const user = userEvent.setup();
    const button = await screen.findByRole("button", { name: messages.en["shell.sign_out"] });
    expect(button.hasAttribute("aria-busy")).toBe(false);
    await user.click(button);
    await waitFor(() => expect(button.getAttribute("aria-busy")).toBe("true"));
    expect(button.hasAttribute("disabled")).toBe(false);
    expect(document.activeElement).toBe(button);
  });

  it("shows the signed-in shell and loads no consent request outside the consent path (R2)", async () => {
    const { server } = renderApp({ [SESSION]: () => json(200, { account, active_organization_id: "o1" }), [META]: meta });
    expect(window.location.pathname).not.toBe("/oauth/consent");
    expect(await screen.findByRole("banner")).toBeTruthy();
    expect(listHeading()).toBe(messages.en["documents.title"]);
    await waitFor(() => expect(server.paths().sort()).toEqual([SESSION, DOCUMENTS, META]));
  });

  it("shows no organization when the active one is unknown", async () => {
    renderApp({ [SESSION]: () => json(200, { account, active_organization_id: null }), [META]: meta }, "nl");
    const header = await screen.findByRole("banner");
    expect(within(header).getAllByRole("definition").map((value) => value.textContent)).toEqual(["Owner Person"]);
    expect(within(header).getByRole("button").textContent).toBe(messages.en["shell.sign_out"]);
  });

  it("shows login with the localized unavailable alert when the session fails (E5)", async () => {
    renderApp({ [SESSION]: () => failure(503, "unavailable"), [META]: meta }, "nl");
    await screen.findByText(messages.nl["error.unavailable"]);
    announced(messages.nl["error.unavailable"]);
    expect(heading(1)).toBe(messages.nl["auth.login.title"]);
    await userEvent.setup().type(screen.getByLabelText(messages.nl["field.email"]), "a");
    announced(messages.nl["error.unavailable"]);
  });

  it("prefers the login form's own error over the unavailable fallback", async () => {
    renderApp({
      [SESSION]: () => failure(503, "unavailable"),
      [META]: meta,
      [LOGIN]: () => failure(401, "unauthorized"),
    });
    const user = userEvent.setup();
    await user.type(await screen.findByLabelText(messages.en["field.email"]), "owner@example.test");
    await user.type(screen.getByLabelText(messages.en["field.password"]), "wrong password");
    await user.click(screen.getByRole("button", { name: messages.en["auth.login.submit"] }));
    await screen.findByText(messages.en["error.invalid_credentials"]);
    announced(messages.en["error.invalid_credentials"]);
  });
});

describe("App sign-in flows (046)", () => {
  const CHANGE = "PUT /api/v1/account/password";
  const MFA = "POST /api/v1/auth/login/mfa";

  it("shows only the forced password change and then the normal shell (E3)", async () => {
    let required = true;
    const { server } = renderApp({
      [SESSION]: () => json(200, { account, active_organization_id: "o1", password_change_required: required }),
      [META]: meta,
      [CHANGE]: () => {
        required = false;
        return new Response(null, { status: 204 });
      },
    });
    const user = userEvent.setup();
    const current = await screen.findByLabelText(messages.en["password_change.current_label"]);
    expect(heading(1)).toBe(messages.en["password_change.title"]);
    expect(screen.getByText(messages.en["password_change.required_notice"])).toBeTruthy();
    expect(screen.queryByText(messages.en["shell.user"])).toBeNull();
    expect(screen.queryByText(messages.en["documents.title"])).toBeNull();
    await user.type(current, "old horse battery staple");
    await user.type(screen.getByLabelText(messages.en["field.new_password"]), "new horse battery staple");
    await user.type(screen.getByLabelText(messages.en["field.repeat_password"]), "new horse battery staple");
    await user.click(screen.getByRole("button", { name: messages.en["reset.confirm.submit"] }));
    expect(await screen.findByRole("heading", { level: 1, name: messages.en["documents.title"] })).toBeTruthy();
    const header = screen.getByRole("banner");
    expect(within(header).getAllByRole("definition").map((value) => value.textContent)).toEqual(["First Org", "Owner Person"]);
    expect(listHeading()).toBe(messages.en["documents.title"]);
    const change = server.requests.find((request) => request.method === "PUT");
    expect(await change?.clone().json()).toEqual({
      current_password: "old horse battery staple",
      new_password: "new horse battery staple",
    });
    expect(server.paths().filter((path) => path === SESSION)).toHaveLength(2);
  });

  it("keeps sign-out available on the forced password change", async () => {
    renderApp({
      [SESSION]: () => json(200, { account, active_organization_id: "o1", password_change_required: true }),
      [META]: meta,
      [LOGOUT]: () => new Response(null, { status: 204 }),
    });
    await userEvent.setup().click(await screen.findByRole("button", { name: messages.en["shell.sign_out"] }));
    await waitFor(() => expect(heading(1)).toBe(messages.en["auth.login.title"]));
  });

  it("shows a failed sign-out in the shell", async () => {
    renderApp({
      [SESSION]: () => json(200, { account, active_organization_id: "o1" }),
      [META]: meta,
      [LOGOUT]: () => failure(503, "unavailable"),
    });
    await userEvent.setup().click(await screen.findByRole("button", { name: messages.en["shell.sign_out"] }));
    await screen.findByText(messages.en["error.unavailable"]);
    announced(messages.en["error.unavailable"]);
    expect(screen.getByRole("banner")).toBeTruthy();
  });

  it("returns to sign-in when a later request answers 401 (E6)", async () => {
    renderApp({
      [SESSION]: () => json(200, { account, active_organization_id: "o1", email_verified: false }),
      [META]: meta,
      "POST /api/v1/account/verify-email/resend": () => failure(401, "unauthorized"),
    });
    await userEvent.setup().click(await screen.findByRole("button", { name: messages.en["verify.notice.resend"] }));
    await waitFor(() => expect(heading(1)).toBe(messages.en["auth.login.title"]));
    expect(screen.queryByText(messages.en["documents.title"])).toBeNull();
  });

  it("signs in with a second factor", async () => {
    let loggedIn = false;
    renderApp({
      [SESSION]: () => (loggedIn ? json(200, { account, active_organization_id: "o1" }) : failure(401, "unauthorized")),
      [META]: meta,
      [LOGIN]: () => json(202, { challenge: "challenge-1" }),
      [MFA]: () => {
        loggedIn = true;
        return json(200, { account, active_organization_id: "o1", csrf_token: "fresh", password_change_required: false });
      },
    });
    const user = userEvent.setup();
    await user.type(await screen.findByLabelText(messages.en["field.email"]), "owner@example.com");
    await user.type(screen.getByLabelText(messages.en["field.password"]), "correct horse battery");
    await user.click(screen.getByRole("button", { name: messages.en["auth.login.submit"] }));
    await user.type(await screen.findByLabelText(messages.en["mfa.code_label"]), "123456");
    await user.click(screen.getByRole("button", { name: messages.en["mfa.submit"] }));
    expect(await screen.findByRole("heading", { level: 1, name: messages.en["documents.title"] })).toBeTruthy();
  });
});

describe("main", () => {
  it("renders the app against relative URLs with the negotiated locale", async () => {
    const container = document.createElement("div");
    container.id = "root";
    document.body.append(container);
    const server = fakeServer({ [SESSION]: () => failure(401, "unauthorized"), [META]: meta });
    const BaseRequest = globalThis.Request;
    vi.stubGlobal(
      "Request",
      class extends BaseRequest {
        constructor(input: string, init?: RequestInit) {
          super(new URL(input, window.location.href), init);
        }
      },
    );
    vi.stubGlobal("fetch", server.fetch);
    vi.spyOn(window.navigator, "languages", "get").mockReturnValue(["en-GB", "nl"]);
    await act(async () => {
      await import("../src/main");
    });
    await waitFor(() => expect(within(container).getByText(META_NAME).tagName).toBe("P"));
    expect(document.documentElement.lang).toBe("en");
    expect(within(container).getByRole("heading", { level: 1 }).textContent).toBe(messages.en["auth.login.title"]);
    expect(server.requests.map((request) => new URL(request.url).origin)).toEqual(
      server.requests.map(() => window.location.origin),
    );
    expect(server.paths().sort()).toEqual([SESSION, META]);
    container.remove();
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });
});

describe("vite config", () => {
  it("defaults the backend URL when none is set", () => {
    const empty = mkdtempSync(join(tmpdir(), "web-env-"));
    vi.stubEnv("APP_BACKEND_URL", undefined);
    expect(DEFAULT_BACKEND_URL).toBe("http://127.0.0.1:8080");
    expect(readEnv("test", empty)).toEqual({ APP_BACKEND_URL: DEFAULT_BACKEND_URL });
    vi.stubEnv("APP_BACKEND_URL", "");
    expect(readEnv("test", empty)).toEqual({ APP_BACKEND_URL: DEFAULT_BACKEND_URL });
    vi.unstubAllEnvs();
    rmSync(empty, { recursive: true });
  });
});

function appIdentity(): string[] {
  const toml = readFileSync(join(REPO_ROOT, "app.toml"), "utf8");
  const values = ["name", "slug"].map((key) => new RegExp(`^${key}\\s*=\\s*"([^"]+)"`, "m").exec(toml)?.[1]);
  const present = values.filter((value) => value !== undefined);
  expect(present).toHaveLength(2);
  return present;
}

function distFiles(): Array<{ path: string; text: string }> {
  if (!existsSync(join(DIST, "index.html"))) throw new Error(`apps/web/dist/index.html is missing: ${BUILD_HINT}`);
  return readdirSync(DIST, { recursive: true, encoding: "utf8" })
    .filter((path) => path.endsWith(".js") || path.endsWith(".html") || path.endsWith(".css"))
    .map((path) => ({ path: path.replaceAll("\\", "/"), text: readFileSync(join(DIST, path), "utf8") }));
}

describe("build output (E6)", () => {
  it("contains index.html and the built JS", () => {
    const paths = distFiles().map((file) => file.path);
    expect(paths).toContain("index.html");
    expect(paths.some((path) => path.startsWith("assets/") && path.endsWith(".js"))).toBe(true);
  });

  it("contains no backend URL and no product name", () => {
    const identity = appIdentity();
    for (const { path, text } of distFiles()) {
      expect(text, path).not.toContain("127.0.0.1:8080");
      for (const value of identity) expect(text.toLowerCase(), path).not.toContain(value.toLowerCase());
    }
  });

  it("has no inline script or style and the default lang in index.html", () => {
    for (const html of [readFileSync(join(WEB_ROOT, "index.html"), "utf8"), readFileSync(join(DIST, "index.html"), "utf8")]) {
      const scripts = [...html.matchAll(/<script\b[^>]*>([\s\S]*?)<\/script>/g)];
      expect(scripts.length).toBeGreaterThan(0);
      for (const [tag = "", body = ""] of scripts) {
        expect(tag).toMatch(/\bsrc="/);
        expect(body.trim()).toBe("");
      }
      expect(html).not.toMatch(/<style\b|\bstyle\s*=/);
      expect([...html.matchAll(/\blang\s*=\s*"([^"]*)"/g)].map((match) => match[1])).toEqual([DEFAULT_LOCALE]);
    }
  });
});

describe("app sources", () => {
  it("have no CSS files and no inline styles", () => {
    const files = readdirSync(WEB_ROOT, { withFileTypes: true })
      .filter((entry) => entry.name !== "node_modules" && entry.name !== "dist")
      .flatMap((entry) =>
        entry.isDirectory()
          ? readdirSync(join(WEB_ROOT, entry.name), { recursive: true, encoding: "utf8" }).map((path) => `${entry.name}/${path}`)
          : [entry.name],
      )
      .map((path) => path.replaceAll("\\", "/"));
    expect(files.filter((path) => path.endsWith(".css"))).toEqual([]);
    const sources = files.filter((path) => path.startsWith("src/"));
    expect(sources.sort()).toEqual([
      "src/AccountLinkScreen.tsx",
      "src/App.tsx",
      "src/AuthScreen.tsx",
      "src/ConsentScreen.tsx",
      "src/DocumentScreen.tsx",
      "src/DocumentsScreen.tsx",
      "src/env.ts",
      "src/main.tsx",
      "src/navigation.ts",
    ]);
    for (const path of sources) expect(readFileSync(join(WEB_ROOT, path), "utf8"), path).not.toMatch(/\bstyle\s*=/);
  });

  it("import the token stylesheet once and then the base stylesheet once (E3)", () => {
    const lines = readFileSync(join(WEB_ROOT, "src", "main.tsx"), "utf8").split("\n");
    const stylesheets = lines.filter((line) => /\.css["']/.test(line));
    expect(stylesheets).toEqual(['import "@app/tokens/tokens.css";', 'import "@app/design-web/base.css";']);
    expect(lines.slice(0, 2)).toEqual(stylesheets);
  });
});
