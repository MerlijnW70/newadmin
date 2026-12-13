import { createApiClient } from "@app/api-client";
import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiProvider, useResendVerification, useSession, useVerifyEmail } from "../src/index";
import {
  BASE_URL,
  account,
  bodyOf,
  createTestQueryClient,
  errorResponse,
  fakeServer,
  jsonResponse,
  type FakeServer,
} from "./helpers";

afterEach(cleanup);

type Respond = (request: Request) => Response | Promise<Response>;

const SESSION = "GET /api/v1/auth/session";
const VERIFY = "POST /api/v1/auth/verify-email";
const RESEND = "POST /api/v1/account/verify-email/resend";
const TOKEN = "verify-token-1";

function session(verified: boolean): Response {
  return jsonResponse(200, { account, active_organization_id: "o1", email_verified: verified });
}

function noContent(status: number): Response {
  return new Response(null, { status });
}

function sent(server: FakeServer, path: string): number {
  return server.paths().filter((entry) => entry === path).length;
}

function renderStrict<Result>(hook: () => Result, routes: Record<string, Respond>) {
  const server = fakeServer(routes);
  const queryClient = createTestQueryClient();
  const client = createApiClient({ baseUrl: BASE_URL, fetch: server.fetch, getCsrfToken: () => "token" });
  const wrapper = ({ children }: { children: ReactNode }) => (
    <ApiProvider client={client} queryClient={queryClient}>
      {children}
    </ApiProvider>
  );
  return { ...renderHook(hook, { wrapper, reactStrictMode: true }), server, queryClient };
}

function renderVerify(token: string | undefined, routes: Record<string, Respond>) {
  const navigate = vi.fn<(url: string) => void>();
  const rendered = renderStrict(() => ({ view: useVerifyEmail(token, { navigate }), session: useSession() }), routes);
  return { ...rendered, navigate };
}

describe("useVerifyEmail (R3)", () => {
  it("is verifying until the response arrives and posts the token once under double effects", async () => {
    let finish: (response: Response) => void = () => undefined;
    const { result, server } = renderVerify(TOKEN, {
      [SESSION]: () => session(false),
      [VERIFY]: () => new Promise<Response>((done) => (finish = done)),
    });
    expect(result.current.view.status).toBe("verifying");
    await waitFor(() => expect(sent(server, VERIFY)).toBe(1));
    expect(await bodyOf(server.requests.find((request) => request.method === "POST"))).toEqual({ token: TOKEN });
    await act(async () => finish(noContent(204)));
    await waitFor(() => expect(result.current.view.status).toBe("verified"));
    expect(sent(server, VERIFY)).toBe(1);
  });

  it("refreshes the signed-in session after verifying (E2)", async () => {
    let verified = false;
    let finish: (response: Response) => void = () => undefined;
    const { result, server } = renderVerify(TOKEN, {
      [SESSION]: () => session(verified),
      [VERIFY]: () => new Promise<Response>((done) => (finish = done)),
    });
    await waitFor(() => expect(result.current.session).toMatchObject({ emailVerified: false }));
    await waitFor(() => expect(sent(server, VERIFY)).toBe(1));
    verified = true;
    await act(async () => finish(noContent(204)));
    await waitFor(() => expect(result.current.view.status).toBe("verified"));
    await waitFor(() => expect(result.current.session).toMatchObject({ emailVerified: true }));
    expect(sent(server, SESSION)).toBe(2);
  });

  it("does not fetch the session again when nobody is signed in", async () => {
    let finish: (response: Response) => void = () => undefined;
    const { result, server } = renderVerify(TOKEN, {
      [SESSION]: () => errorResponse(401, "unauthorized"),
      [VERIFY]: () => new Promise<Response>((done) => (finish = done)),
    });
    await waitFor(() => expect(result.current.session.status).toBe("anonymous"));
    await waitFor(() => expect(sent(server, VERIFY)).toBe(1));
    await act(async () => finish(noContent(204)));
    await waitFor(() => expect(result.current.view.status).toBe("verified"));
    await act(async () => new Promise((done) => setTimeout(done, 20)));
    expect(sent(server, SESSION)).toBe(1);
  });

  it("shows invalid for a used or unknown token (E1)", async () => {
    let finish: (response: Response) => void = () => undefined;
    const { result, server } = renderVerify(TOKEN, {
      [SESSION]: () => session(false),
      [VERIFY]: () => new Promise<Response>((done) => (finish = done)),
    });
    await waitFor(() => expect(result.current.session.status).toBe("authenticated"));
    await waitFor(() => expect(sent(server, VERIFY)).toBe(1));
    await act(async () => finish(errorResponse(400, "token_invalid")));
    await waitFor(() => expect(result.current.view.status).toBe("invalid"));
    await act(async () => new Promise((done) => setTimeout(done, 20)));
    expect(sent(server, VERIFY)).toBe(1);
    expect(sent(server, SESSION)).toBe(1);
  });

  it("shows invalid without calling the API when there is no token (E3)", async () => {
    const { result, server } = renderVerify(undefined, { [SESSION]: () => session(false) });
    expect(result.current.view.status).toBe("invalid");
    await waitFor(() => expect(result.current.session.status).toBe("authenticated"));
    expect(server.paths()).toEqual([SESSION]);
  });

  it.each([
    ["another 400 code", () => errorResponse(400, "validation_failed")],
    ["token_invalid with another status", () => errorResponse(410, "token_invalid")],
    ["a server error", () => errorResponse(503, "unavailable")],
    ["a network failure", () => Promise.reject(new TypeError("offline"))],
  ])("shows error for %s", async (_name, respond: Respond) => {
    const { result } = renderVerify(TOKEN, { [SESSION]: () => session(false), [VERIFY]: respond });
    await waitFor(() => expect(result.current.view.status).toBe("error"));
  });

  it("continues to the home page through the injected navigate", () => {
    const { result, navigate } = renderVerify(undefined, { [SESSION]: () => session(true) });
    result.current.view.continueToApp();
    expect(navigate).toHaveBeenCalledExactlyOnceWith("/");
  });
});

function renderResend(routes: Record<string, Respond>) {
  return renderStrict(() => ({ view: useResendVerification(), session: useSession() }), {
    [SESSION]: () => session(false),
    ...routes,
  });
}

describe("useResendVerification (R6)", () => {
  it("starts idle", () => {
    const { result } = renderResend({});
    expect(result.current.view).toMatchObject({ sent: false, formError: undefined, submitting: false });
  });

  it("is submitting while the request runs and sent after a 202", async () => {
    let finish: (response: Response) => void = () => undefined;
    const { result, server } = renderResend({ [RESEND]: () => new Promise<Response>((done) => (finish = done)) });
    act(() => result.current.view.resend());
    await waitFor(() => expect(result.current.view.submitting).toBe(true));
    expect(result.current.view.sent).toBe(false);
    await act(async () => finish(noContent(202)));
    await waitFor(() => expect(result.current.view.sent).toBe(true));
    expect(result.current.view.submitting).toBe(false);
    expect(result.current.view.formError).toBeUndefined();
    const request = server.requests.find((entry) => entry.method === "POST");
    expect(request?.headers.get("x-csrf-token")).toBe("token");
  });

  it("refreshes the session on 409 email_already_verified", async () => {
    let verified = false;
    const { result, server } = renderResend({
      [SESSION]: () => session(verified),
      [RESEND]: () => {
        verified = true;
        return errorResponse(409, "email_already_verified");
      },
    });
    await waitFor(() => expect(result.current.session).toMatchObject({ emailVerified: false }));
    act(() => result.current.view.resend());
    await waitFor(() => expect(result.current.session).toMatchObject({ emailVerified: true }));
    expect(result.current.view.formError).toBeUndefined();
    expect(result.current.view.sent).toBe(false);
    expect(sent(server, SESSION)).toBe(2);
  });

  it.each([
    [429, "rate_limited", "rate_limited"],
    [503, "unavailable", "unavailable"],
    [409, "conflict", "conflict"],
  ])("maps %i %s to its form error", async (status, code, expected) => {
    const { result, server } = renderResend({ [RESEND]: () => errorResponse(status, code) });
    act(() => result.current.view.resend());
    await waitFor(() => expect(sent(server, RESEND)).toBe(1));
    await waitFor(() => expect(result.current.view.submitting).toBe(false));
    expect(result.current.view.formError).toBe(expected);
    expect(result.current.view.sent).toBe(false);
    expect(sent(server, SESSION)).toBe(1);
  });

  it("clears the previous error when resending", async () => {
    let attempt = 0;
    const { result } = renderResend({
      [RESEND]: () => {
        attempt += 1;
        return attempt === 1 ? errorResponse(429, "rate_limited") : new Promise<Response>(() => undefined);
      },
    });
    act(() => result.current.view.resend());
    await waitFor(() => expect(result.current.view.formError).toBe("rate_limited"));
    act(() => result.current.view.resend());
    expect(result.current.view.formError).toBeUndefined();
  });
});
