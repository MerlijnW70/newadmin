import type { components } from "@app/api-client";
import { act, cleanup, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { useOauthConsent, type ConsentView } from "../src/index";
import { bodyOf, errorResponse, fakeServer, jsonResponse, renderWithApi, sessionResponse } from "./helpers";

afterEach(cleanup);

type ConsentRequestBody = components["schemas"]["ConsentRequestBody"];
type Respond = (request: Request) => Response | Promise<Response>;

const REQUEST_ID = "7f1c2a9e-0000-4000-8000-000000000001";
const SESSION = "GET /api/v1/auth/session";
const LOAD = `GET /api/v1/oauth/requests/${REQUEST_ID}`;
const DECIDE = `POST /api/v1/oauth/requests/${REQUEST_ID}/decision`;
const REAUTH = "POST /api/v1/account/reauth";
const REDIRECT = "https://client.example.com/cb?code=abc&state=xyz";

const request: ConsentRequestBody = {
  client_name: "Example Agent",
  redirect_host: "client.example.com",
  scopes: ["tools:read", "tools:propose"],
  organizations: [
    { id: "o1", name: "First", role: "owner", tools: ["list_clients", "propose_invoice"] },
    { id: "o2", name: "Second", role: "member", tools: ["list_clients"] },
  ],
};

function deferred() {
  let resolve: (response: Response) => void = () => undefined;
  const promise = new Promise<Response>((done) => {
    resolve = done;
  });
  return { promise, resolve };
}

function renderConsent(routes: Record<string, Respond>, requestId: string | null = REQUEST_ID, active = "o1") {
  const navigate = vi.fn<(url: string) => void>();
  const server = fakeServer({
    [SESSION]: () => sessionResponse(active),
    [LOAD]: () => jsonResponse(200, request),
    ...routes,
  });
  const rendered = renderWithApi(() => useOauthConsent(requestId, { navigate }), server);
  return { ...rendered, server, navigate };
}

async function ready(result: { current: ConsentView }) {
  await waitFor(() => expect(result.current.status).toBe("ready"));
}

function sent(server: { paths(): string[] }, path: string): number {
  return server.paths().filter((entry) => entry === path).length;
}

describe("useOauthConsent loading", () => {
  it("loads the request and exposes it", async () => {
    const { result, server } = renderConsent({});
    expect(result.current.status).toBe("loading");
    await ready(result);
    expect(result.current.clientName).toBe("Example Agent");
    expect(result.current.redirectHost).toBe("client.example.com");
    expect(result.current.scopes).toEqual(["tools:read", "tools:propose"]);
    expect(result.current.organizations).toEqual(request.organizations);
    expect(result.current.needsPassword).toBe(false);
    expect(result.current.password).toBe("");
    expect(result.current.formError).toBeUndefined();
    expect(result.current.submitting).toBe(false);
    expect(sent(server, LOAD)).toBe(1);
  });

  it("shows empty texts until the request is loaded", () => {
    const { result } = renderConsent({ [LOAD]: () => new Promise<Response>(() => undefined) });
    expect(result.current.clientName).toBe("");
    expect(result.current.redirectHost).toBe("");
    expect(result.current.scopes).toEqual([]);
    expect(result.current.organizations).toEqual([]);
    expect(result.current.selectedOrganizationId).toBeUndefined();
  });

  it("is expired when the request answers 410", async () => {
    const { result } = renderConsent({ [LOAD]: () => errorResponse(410, "oauth_request_expired") });
    await waitFor(() => expect(result.current.status).toBe("expired"));
    expect(result.current.formError).toBeUndefined();
  });

  it("is an error with the code when the request fails otherwise", async () => {
    const { result } = renderConsent({ [LOAD]: () => errorResponse(403, "forbidden") });
    await waitFor(() => expect(result.current.status).toBe("error"));
    expect(result.current.formError).toBe("forbidden");
  });

  it("is an unavailable error when the network fails", async () => {
    const { result } = renderConsent({ [LOAD]: () => Promise.reject(new TypeError("failed to fetch")) });
    await waitFor(() => expect(result.current.status).toBe("error"), { timeout: 3000 });
    expect(result.current.formError).toBe("unavailable");
  });

  it("is expired without a request id and sends no request", async () => {
    for (const requestId of [null, ""]) {
      const { result, server, unmount } = renderConsent({}, requestId);
      expect(result.current.status).toBe("expired");
      await waitFor(() => expect(server.paths()).toEqual([SESSION]));
      expect(result.current.status).toBe("expired");
      unmount();
    }
  });
});

describe("useOauthConsent organization", () => {
  it("defaults to the active organization of the session", async () => {
    const { result } = renderConsent({}, REQUEST_ID, "o2");
    await ready(result);
    await waitFor(() => expect(result.current.selectedOrganizationId).toBe("o2"));
  });

  it("defaults to the first organization when the active one is not listed", async () => {
    const { result, server } = renderConsent({}, REQUEST_ID, "o9");
    await ready(result);
    await waitFor(() => expect(server.paths()).toContain(SESSION));
    expect(result.current.selectedOrganizationId).toBe("o1");
  });

  it("changes the choice and ignores an unknown choice", async () => {
    const { result } = renderConsent({});
    await ready(result);
    act(() => result.current.selectOrganization("o2"));
    expect(result.current.selectedOrganizationId).toBe("o2");
    act(() => result.current.selectOrganization("o9"));
    expect(result.current.selectedOrganizationId).toBe("o1");
  });

  it("selects nothing and does not approve without organizations (E3)", async () => {
    const { result, server, navigate } = renderConsent({
      [LOAD]: () => jsonResponse(200, { ...request, organizations: [] }),
      [DECIDE]: () => jsonResponse(200, { redirect_to: REDIRECT }),
    });
    await ready(result);
    expect(result.current.selectedOrganizationId).toBeUndefined();
    act(() => result.current.approve());
    expect(result.current.submitting).toBe(false);
    expect(sent(server, DECIDE)).toBe(0);
    expect(navigate).not.toHaveBeenCalled();
  });
});

describe("useOauthConsent decision", () => {
  it("approves with the selected organization and navigates to redirect_to", async () => {
    const { result, server, navigate } = renderConsent({
      [DECIDE]: () => jsonResponse(200, { redirect_to: REDIRECT }),
    });
    await ready(result);
    act(() => result.current.selectOrganization("o2"));
    act(() => result.current.approve());
    expect(result.current.submitting).toBe(true);
    await waitFor(() => expect(result.current.status).toBe("done"));
    expect(navigate).toHaveBeenCalledExactlyOnceWith(REDIRECT);
    expect(await bodyOf(server.requests.find((entry) => entry.method === "POST"))).toEqual({
      approve: true,
      organization_id: "o2",
    });
    expect(result.current.submitting).toBe(false);
  });

  it("denies without an organization and navigates", async () => {
    const denied = "https://client.example.com/cb?error=access_denied";
    const { result, server, navigate } = renderConsent({
      [DECIDE]: () => jsonResponse(200, { redirect_to: denied }),
    });
    await ready(result);
    act(() => result.current.deny());
    await waitFor(() => expect(result.current.status).toBe("done"));
    expect(navigate).toHaveBeenCalledExactlyOnceWith(denied);
    expect(await bodyOf(server.requests.find((entry) => entry.method === "POST"))).toEqual({ approve: false });
  });

  it("shows the expired state and does not navigate when the decision answers 410 (E1)", async () => {
    const { result, navigate } = renderConsent({ [DECIDE]: () => errorResponse(410, "oauth_request_expired") });
    await ready(result);
    act(() => result.current.approve());
    await waitFor(() => expect(result.current.status).toBe("expired"));
    expect(result.current.submitting).toBe(false);
    expect(navigate).not.toHaveBeenCalled();
  });

  it("ignores a second decision while one is running (E2)", async () => {
    const pending = deferred();
    const { result, server, navigate } = renderConsent({ [DECIDE]: () => pending.promise });
    await ready(result);
    act(() => {
      result.current.approve();
      result.current.deny();
    });
    act(() => result.current.deny());
    expect(result.current.submitting).toBe(true);
    await act(async () => pending.resolve(jsonResponse(200, { redirect_to: REDIRECT })));
    await waitFor(() => expect(result.current.status).toBe("done"));
    expect(sent(server, DECIDE)).toBe(1);
    expect(navigate).toHaveBeenCalledTimes(1);
  });

  it("shows the code of another decision failure and allows a new attempt", async () => {
    const answers = [errorResponse(403, "forbidden"), jsonResponse(200, { redirect_to: REDIRECT })];
    const { result, navigate } = renderConsent({ [DECIDE]: () => answers.shift() ?? errorResponse(500, "internal") });
    await ready(result);
    act(() => result.current.approve());
    await waitFor(() => expect(result.current.formError).toBe("forbidden"));
    expect(result.current.status).toBe("ready");
    expect(result.current.needsPassword).toBe(false);
    expect(result.current.submitting).toBe(false);
    act(() => result.current.approve());
    expect(result.current.formError).toBeUndefined();
    await waitFor(() => expect(result.current.status).toBe("done"));
    expect(navigate).toHaveBeenCalledExactlyOnceWith(REDIRECT);
  });

  it("uses the field code of a validation failure", async () => {
    const { result } = renderConsent({
      [DECIDE]: () =>
        errorResponse(422, "validation_failed", [
          { field: "organization_id", code: "organization_required", message: "x" },
        ]),
    });
    await ready(result);
    act(() => result.current.deny());
    await waitFor(() => expect(result.current.formError).toBe("organization_required"));
  });
});

describe("useOauthConsent redirect check (R6)", () => {
  it.each([
    "javascript:alert(1)",
    "data:text/html,hello",
    "ftp://client.example.com/cb",
    "/relative/cb",
    "not a url",
  ])("shows invalid_redirect and does not navigate to %s", async (redirect) => {
    const { result, navigate } = renderConsent({ [DECIDE]: () => jsonResponse(200, { redirect_to: redirect }) });
    await ready(result);
    act(() => result.current.approve());
    await waitFor(() => expect(result.current.formError).toBe("invalid_redirect"));
    expect(result.current.status).toBe("ready");
    expect(result.current.submitting).toBe(false);
    expect(navigate).not.toHaveBeenCalled();
  });

  it("navigates to an http redirect", async () => {
    const plain = "http://localhost:8123/cb?code=abc";
    const { result, navigate } = renderConsent({ [DECIDE]: () => jsonResponse(200, { redirect_to: plain }) });
    await ready(result);
    act(() => result.current.approve());
    await waitFor(() => expect(result.current.status).toBe("done"));
    expect(navigate).toHaveBeenCalledExactlyOnceWith(plain);
  });
});

describe("useOauthConsent reauthentication", () => {
  it("asks for the password, reauthenticates and retries the decision", async () => {
    const answers = [errorResponse(403, "reauth_required"), jsonResponse(200, { redirect_to: REDIRECT })];
    const { result, server, navigate } = renderConsent({
      [DECIDE]: () => answers.shift() ?? errorResponse(500, "internal"),
      [REAUTH]: () => new Response(null, { status: 204 }),
    });
    await ready(result);
    act(() => result.current.approve());
    await waitFor(() => expect(result.current.needsPassword).toBe(true));
    expect(result.current.formError).toBeUndefined();
    expect(result.current.status).toBe("ready");
    expect(navigate).not.toHaveBeenCalled();
    act(() => result.current.setPassword("correct horse battery"));
    expect(result.current.password).toBe("correct horse battery");
    act(() => result.current.approve());
    expect(result.current.password).toBe("");
    await waitFor(() => expect(result.current.status).toBe("done"));
    expect(navigate).toHaveBeenCalledExactlyOnceWith(REDIRECT);
    expect(result.current.needsPassword).toBe(false);
    expect(server.paths().filter((path) => path.startsWith("POST"))).toEqual([DECIDE, REAUTH, DECIDE]);
    const reauth = server.requests.find((entry) => new URL(entry.url).pathname === "/api/v1/account/reauth");
    expect(await bodyOf(reauth)).toEqual({ password: "correct horse battery" });
    const decisions = server.requests.filter((entry) => entry.url.endsWith("/decision"));
    expect(await bodyOf(decisions[1])).toEqual({ approve: true, organization_id: "o1" });
  });

  it("keeps the password field and shows the code when reauthentication fails", async () => {
    const { result, server, navigate } = renderConsent({
      [DECIDE]: () => errorResponse(403, "reauth_required"),
      [REAUTH]: () =>
        errorResponse(422, "validation_failed", [
          { field: "current_password", code: "current_password_invalid", message: "x" },
        ]),
    });
    await ready(result);
    act(() => result.current.deny());
    await waitFor(() => expect(result.current.needsPassword).toBe(true));
    act(() => result.current.setPassword("wrong password"));
    act(() => result.current.deny());
    expect(result.current.password).toBe("");
    await waitFor(() => expect(result.current.formError).toBe("current_password_invalid"));
    expect(result.current.needsPassword).toBe(true);
    expect(result.current.submitting).toBe(false);
    expect(result.current.password).toBe("");
    expect(sent(server, DECIDE)).toBe(1);
    expect(navigate).not.toHaveBeenCalled();
  });

  it("shows the error code of a reauthentication failure without fields", async () => {
    const { result } = renderConsent({
      [DECIDE]: () => errorResponse(403, "reauth_required"),
      [REAUTH]: () => errorResponse(429, "rate_limited"),
    });
    await ready(result);
    act(() => result.current.approve());
    await waitFor(() => expect(result.current.needsPassword).toBe(true));
    act(() => result.current.approve());
    await waitFor(() => expect(result.current.formError).toBe("rate_limited"));
    expect(result.current.needsPassword).toBe(true);
  });

  it("asks again when the retried decision still needs reauthentication", async () => {
    const { result, server } = renderConsent({
      [DECIDE]: () => errorResponse(403, "reauth_required"),
      [REAUTH]: () => new Response(null, { status: 204 }),
    });
    await ready(result);
    act(() => result.current.approve());
    await waitFor(() => expect(result.current.needsPassword).toBe(true));
    act(() => result.current.approve());
    await waitFor(() => expect(sent(server, DECIDE)).toBe(2));
    await waitFor(() => expect(result.current.submitting).toBe(false));
    expect(result.current.needsPassword).toBe(true);
    expect(result.current.formError).toBeUndefined();
  });

  it("reports an unavailable reauthentication when the network fails", async () => {
    const { result } = renderConsent({
      [DECIDE]: () => errorResponse(403, "reauth_required"),
      [REAUTH]: () => Promise.reject(new TypeError("failed to fetch")),
    });
    await ready(result);
    act(() => result.current.approve());
    await waitFor(() => expect(result.current.needsPassword).toBe(true));
    act(() => result.current.approve());
    await waitFor(() => expect(result.current.formError).toBe("unavailable"));
  });
});
