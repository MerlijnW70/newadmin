import { ApiError, createApiClient, type components } from "@app/api-client";
import { useQueryClient } from "@tanstack/react-query";
import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, expectTypeOf, it } from "vitest";
import { ApiProvider, SESSION_KEY, useApiClient, useLogout, useSession, useSwitchOrganization } from "../src/index";
import {
  BASE_URL,
  account,
  bodyOf,
  errorResponse,
  fakeServer,
  jsonResponse,
  renderWithApi,
  sessionResponse,
} from "./helpers";
import { useWriteSession } from "../src/session";

afterEach(cleanup);

const SESSION = "GET /api/v1/auth/session";

describe("ApiProvider", () => {
  it("throws outside the provider", () => {
    expect(() => renderHook(() => useApiClient())).toThrow(new Error("useApiClient must be used inside ApiProvider"));
  });

  it("provides the client and the given query client", () => {
    const server = fakeServer({});
    const { result, queryClient } = renderWithApi(() => ({ api: useApiClient(), query: useQueryClient() }), server);
    expect(result.current.query).toBe(queryClient);
    expect(typeof result.current.api.GET).toBe("function");
  });

  it("creates a query client with the retry and focus defaults when none is given", () => {
    const client = createApiClient({ baseUrl: BASE_URL, fetch: fakeServer({}).fetch });
    const wrapper = ({ children }: { children: ReactNode }) => <ApiProvider client={client}>{children}</ApiProvider>;
    const { result, rerender } = renderHook(() => ({ api: useApiClient(), query: useQueryClient() }), { wrapper });
    const first = result.current.query;
    rerender();
    expect(result.current.query).toBe(first);
    expect(result.current.api).toBe(client);
    const { retry, refetchOnWindowFocus } = first.getDefaultOptions().queries ?? {};
    expect(refetchOnWindowFocus).toBe(true);
    if (typeof retry !== "function") throw new Error("retry must be a function");
    const apiError = (status: number) => new ApiError(status, "code", "message", undefined, []);
    expect(retry(0, apiError(401))).toBe(false);
    expect(retry(0, apiError(499))).toBe(false);
    expect(retry(0, apiError(500))).toBe(true);
    expect(retry(1, apiError(503))).toBe(true);
    expect(retry(2, apiError(503))).toBe(false);
    expect(retry(0, new TypeError("failed to fetch"))).toBe(true);
    expect(retry(1, new TypeError("failed to fetch"))).toBe(true);
    expect(retry(2, new TypeError("failed to fetch"))).toBe(false);
  });

  it("does not retry a 401 session with the default query client", async () => {
    const server = fakeServer({ [SESSION]: () => errorResponse(401, "unauthorized") });
    const client = createApiClient({ baseUrl: BASE_URL, fetch: server.fetch });
    const wrapper = ({ children }: { children: ReactNode }) => <ApiProvider client={client}>{children}</ApiProvider>;
    const { result } = renderHook(() => useSession(), { wrapper });
    await waitFor(() => expect(result.current).toEqual({ status: "anonymous" }));
    expect(server.requests).toHaveLength(1);
  });
});

describe("useSession", () => {
  it("is loading and then authenticated on a 200", async () => {
    const server = fakeServer({ [SESSION]: () => sessionResponse() });
    const { result } = renderWithApi(() => useSession(), server);
    expect(result.current).toEqual({ status: "loading" });
    await waitFor(() => expect(result.current.status).toBe("authenticated"));
    const state = result.current;
    if (state.status !== "authenticated") throw new Error("expected authenticated");
    expectTypeOf(state.account.organizations[0]?.role).toEqualTypeOf<
      components["schemas"]["MembershipRole"] | undefined
    >();
    expectTypeOf<components["schemas"]["MembershipRole"]>().toEqualTypeOf<
      "owner" | "admin" | "member" | "bookkeeper" | "readonly"
    >();
    expect(state).toEqual({ status: "authenticated", account, activeOrganizationId: "o1" });
    expect(server.paths()).toEqual([SESSION]);
  });

  it("maps a missing active organization to null", async () => {
    const server = fakeServer({ [SESSION]: () => jsonResponse(200, { account }) });
    const { result } = renderWithApi(() => useSession(), server);
    await waitFor(() => expect(result.current).toEqual({ status: "authenticated", account, activeOrganizationId: null }));
  });

  it("maps a 401 to anonymous with exactly one request", async () => {
    const server = fakeServer({ [SESSION]: () => errorResponse(401, "unauthorized") });
    const { result } = renderWithApi(() => useSession(), server);
    await waitFor(() => expect(result.current).toEqual({ status: "anonymous" }));
    expect(server.requests).toHaveLength(1);
  });

  it("maps a 500 to an error state carrying the ApiError", async () => {
    const server = fakeServer({ [SESSION]: () => errorResponse(500, "internal") });
    const { result } = renderWithApi(() => useSession(), server);
    await waitFor(() => expect(result.current.status).toBe("error"));
    const state = result.current;
    if (state.status !== "error") throw new Error("expected error");
    expect(state.error).toBeInstanceOf(ApiError);
    expect(state.error.status).toBe(500);
    expect(state.error.code).toBe("internal");
  });

  it("maps a 403 to an error state", async () => {
    const server = fakeServer({ [SESSION]: () => errorResponse(403, "forbidden") });
    const { result } = renderWithApi(() => useSession(), server);
    await waitFor(() => expect(result.current.status).toBe("error"));
    const state = result.current;
    if (state.status !== "error") throw new Error("expected error");
    expect(state.error.code).toBe("forbidden");
  });

  it("maps a network failure to an ApiError without a status", async () => {
    const server = fakeServer({ [SESSION]: () => Promise.reject(new TypeError("failed to fetch")) });
    const { result } = renderWithApi(() => useSession(), server);
    await waitFor(() => expect(result.current.status).toBe("error"));
    const state = result.current;
    if (state.status !== "error") throw new Error("expected error");
    expect(state.error).toBeInstanceOf(ApiError);
    expect(state.error.status).toBe(0);
    expect(state.error.code).toBe("unknown_error");
  });
});

describe("useLogout", () => {
  function renderLoggedIn(logout: () => Response) {
    const server = fakeServer({ [SESSION]: () => sessionResponse(), "POST /api/v1/auth/logout": logout });
    const rendered = renderWithApi(() => ({ session: useSession(), logout: useLogout() }), server);
    rendered.queryClient.setQueryData(["members"], { members: [] });
    rendered.queryClient.setQueryData(["session", "extra"], "extra");
    return { server, ...rendered };
  }

  it("sets the session to anonymous without refetching and removes other queries", async () => {
    const { server, result, queryClient } = renderLoggedIn(() => new Response(null, { status: 204 }));
    await waitFor(() => expect(result.current.session.status).toBe("authenticated"));
    act(() => result.current.logout.mutate());
    await waitFor(() => expect(result.current.logout.isSuccess).toBe(true));
    expect(result.current.session).toEqual({ status: "anonymous" });
    expect(queryClient.getQueryData(["members"])).toBeUndefined();
    expect(queryClient.getQueryData(["session", "extra"])).toBeUndefined();
    expect(queryClient.getQueryCache().findAll().map((query) => query.queryKey)).toEqual([SESSION_KEY]);
    expect(server.paths()).toEqual([SESSION, "POST /api/v1/auth/logout"]);
  });

  it("keeps the session and other queries when logout fails", async () => {
    const { result, queryClient } = renderLoggedIn(() => errorResponse(500, "internal"));
    await waitFor(() => expect(result.current.session.status).toBe("authenticated"));
    act(() => result.current.logout.mutate());
    await waitFor(() => expect(result.current.logout.isError).toBe(true));
    expect(result.current.session.status).toBe("authenticated");
    expect(queryClient.getQueryData(["members"])).toEqual({ members: [] });
  });
});

describe("useSwitchOrganization", () => {
  it("posts the organization id and sets the session from the response", async () => {
    const server = fakeServer({
      [SESSION]: () => sessionResponse("o1"),
      "POST /api/v1/auth/switch-organization": () =>
        jsonResponse(200, { account, active_organization_id: "o2", csrf_token: "fresh" }),
    });
    const { result } = renderWithApi(() => ({ session: useSession(), switchTo: useSwitchOrganization() }), server);
    await waitFor(() => expect(result.current.session.status).toBe("authenticated"));
    act(() => result.current.switchTo.mutate("o2"));
    await waitFor(() => expect(result.current.switchTo.isSuccess).toBe(true));
    expect(result.current.session).toEqual({ status: "authenticated", account, activeOrganizationId: "o2" });
    expect(server.paths()).toEqual([SESSION, "POST /api/v1/auth/switch-organization"]);
    expect(await bodyOf(server.requests[1])).toEqual({ organization_id: "o2" });
  });

  it("keeps the session when switching fails", async () => {
    const server = fakeServer({
      [SESSION]: () => sessionResponse("o1"),
      "POST /api/v1/auth/switch-organization": () => errorResponse(403, "forbidden"),
    });
    const { result } = renderWithApi(() => ({ session: useSession(), switchTo: useSwitchOrganization() }), server);
    await waitFor(() => expect(result.current.session.status).toBe("authenticated"));
    act(() => result.current.switchTo.mutate("o2"));
    await waitFor(() => expect(result.current.switchTo.isError).toBe(true));
    expect(result.current.session).toEqual({ status: "authenticated", account, activeOrganizationId: "o1" });
  });
});

describe("session verified flag (R6b)", () => {
  it.each([true, false])("reads email_verified %s from the session", async (verified) => {
    const server = fakeServer({
      [SESSION]: () => jsonResponse(200, { account, active_organization_id: "o1", email_verified: verified }),
    });
    const { result } = renderWithApi(() => useSession(), server);
    await waitFor(() =>
      expect(result.current).toEqual({
        status: "authenticated",
        account,
        activeOrganizationId: "o1",
        emailVerified: verified,
      }),
    );
  });

  it("writes a login or register response at once and then refetches the session for the flag", async () => {
    let finish: (response: Response) => void = () => undefined;
    let calls = 0;
    const server = fakeServer({
      [SESSION]: () => {
        calls += 1;
        if (calls === 1) return errorResponse(401, "unauthorized");
        return new Promise<Response>((done) => (finish = done));
      },
    });
    const { result } = renderWithApi(() => ({ session: useSession(), write: useWriteSession() }), server);
    await waitFor(() => expect(result.current.session).toEqual({ status: "anonymous" }));
    act(() => result.current.write({ account, active_organization_id: "o2" }));
    await waitFor(() =>
      expect(result.current.session).toEqual({ status: "authenticated", account, activeOrganizationId: "o2" }),
    );
    expect(result.current.session).toHaveProperty("emailVerified", undefined);
    await waitFor(() => expect(server.paths()).toEqual([SESSION, SESSION]));
    await act(async () => finish(jsonResponse(200, { account, active_organization_id: "o2", email_verified: false })));
    await waitFor(() => expect(result.current.session).toMatchObject({ emailVerified: false }));
  });

  it("does not refetch the session after switching organization", async () => {
    const server = fakeServer({
      [SESSION]: () => jsonResponse(200, { account, active_organization_id: "o1", email_verified: true }),
      "POST /api/v1/auth/switch-organization": () =>
        jsonResponse(200, { account, active_organization_id: "o2", csrf_token: "fresh" }),
    });
    const { result } = renderWithApi(() => ({ session: useSession(), switchTo: useSwitchOrganization() }), server);
    await waitFor(() => expect(result.current.session.status).toBe("authenticated"));
    act(() => result.current.switchTo.mutate("o2"));
    await waitFor(() => expect(result.current.switchTo.isSuccess).toBe(true));
    await act(async () => new Promise((done) => setTimeout(done, 20)));
    expect(server.paths()).toEqual([SESSION, "POST /api/v1/auth/switch-organization"]);
    expect(result.current.session).toMatchObject({ activeOrganizationId: "o2" });
  });
});
