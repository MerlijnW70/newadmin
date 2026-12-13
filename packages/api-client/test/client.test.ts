import { readFile } from "node:fs/promises";
import { afterEach, describe, expect, it, vi } from "vitest";
import { CSRF_HEADER, createApiClient, requiresCsrf } from "../src/client";
import { ApiError, unwrap } from "../src/errors";

const BASE_URL = "https://api.test";

function fakeFetch(respond: () => Response) {
  const requests: Request[] = [];
  const fetch = async (request: Request): Promise<Response> => {
    requests.push(request);
    return respond();
  };
  return { fetch, requests };
}

function jsonResponse(status: number, body: unknown): Response {
  return new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
}

function onlyRequest(requests: Request[]): Request {
  expect(requests).toHaveLength(1);
  const [request] = requests;
  if (request === undefined) throw new Error("no request was sent");
  return request;
}

function thrownBy(action: () => unknown): unknown {
  try {
    action();
  } catch (error) {
    return error;
  }
  throw new Error("expected the action to throw");
}

const membersBody = {
  members: [
    {
      user_id: "u1",
      email: "owner@example.test",
      display_name: "Owner",
      role: "owner",
      joined_at: "2026-01-01T00:00:00Z",
    },
  ],
};

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("createApiClient", () => {
  it("sends GET requests with credentials and without a CSRF header even when a token exists", async () => {
    const { fetch, requests } = fakeFetch(() => jsonResponse(200, membersBody));
    const getCsrfToken = vi.fn(() => "t1");
    const client = createApiClient({ baseUrl: BASE_URL, fetch, getCsrfToken });

    const data = unwrap(await client.GET("/api/v1/members"));

    const request = onlyRequest(requests);
    expect(request.method).toBe("GET");
    expect(request.url).toBe(`${BASE_URL}/api/v1/members`);
    expect(request.credentials).toBe("same-origin");
    expect(request.headers.get(CSRF_HEADER)).toBeNull();
    expect(getCsrfToken).not.toHaveBeenCalled();
    expect(data).toEqual(membersBody);
  });

  it("sends the CSRF token and JSON body on PATCH", async () => {
    const { fetch, requests } = fakeFetch(() => jsonResponse(200, { id: "o1", name: "Renamed" }));
    const client = createApiClient({ baseUrl: BASE_URL, fetch, getCsrfToken: () => "t1" });

    await client.PATCH("/api/v1/organization", { body: { name: "Renamed" } });

    const request = onlyRequest(requests);
    expect(request.method).toBe("PATCH");
    expect(request.credentials).toBe("same-origin");
    expect(request.headers.get(CSRF_HEADER)).toBe("t1");
    expect(request.headers.get("content-type")).toBe("application/json");
    expect(await request.json()).toEqual({ name: "Renamed" });
  });

  it("omits the CSRF header on PATCH when no token is available", async () => {
    const { fetch, requests } = fakeFetch(() => jsonResponse(200, { id: "o1", name: "Renamed" }));
    const client = createApiClient({ baseUrl: BASE_URL, fetch, getCsrfToken: () => undefined });

    await client.PATCH("/api/v1/organization", { body: { name: "Renamed" } });

    const request = onlyRequest(requests);
    expect(request.credentials).toBe("same-origin");
    expect(request.headers.has(CSRF_HEADER)).toBe(false);
  });

  it("reads the token from document.cookie by default", async () => {
    vi.stubGlobal("document", { cookie: "csrf=fallback; __Host-csrf=c1" });
    const { fetch, requests } = fakeFetch(() => new Response(null, { status: 204 }));
    const client = createApiClient({ baseUrl: BASE_URL, fetch });

    await client.POST("/api/v1/auth/logout");

    expect(onlyRequest(requests).headers.get(CSRF_HEADER)).toBe("c1");
  });

  it("sends no CSRF header by default when there is no document", async () => {
    const { fetch, requests } = fakeFetch(() => new Response(null, { status: 204 }));
    const client = createApiClient({ baseUrl: BASE_URL, fetch });

    await client.POST("/api/v1/auth/logout");

    expect(onlyRequest(requests).headers.has(CSRF_HEADER)).toBe(false);
  });

  it("adds the CSRF header on DELETE", async () => {
    const { fetch, requests } = fakeFetch(() => new Response(null, { status: 204 }));
    const client = createApiClient({ baseUrl: BASE_URL, fetch, getCsrfToken: () => "t2" });

    await client.DELETE("/api/v1/members/{user_id}", { params: { path: { user_id: "u1" } } });

    const request = onlyRequest(requests);
    expect(request.url).toBe(`${BASE_URL}/api/v1/members/u1`);
    expect(request.headers.get(CSRF_HEADER)).toBe("t2");
  });
});

describe("requiresCsrf", () => {
  it.each(["GET", "HEAD", "OPTIONS"])("exempts %s", (method) => {
    expect(requiresCsrf(method)).toBe(false);
  });

  it.each(["POST", "PUT", "PATCH", "DELETE"])("requires it for %s", (method) => {
    expect(requiresCsrf(method)).toBe(true);
  });
});

describe("CSRF_HEADER", () => {
  it("matches the csrf_header security scheme of the contract", async () => {
    const contract = JSON.parse(await readFile(new URL("../../../contract/openapi.json", import.meta.url), "utf8"));

    expect(CSRF_HEADER).toBe(contract.components.securitySchemes.csrf_header.name);
  });
});

describe("unwrap", () => {
  it("throws an ApiError built from a 422 ErrorResponse", async () => {
    const fields = [
      { field: "name", code: "too_short", message: "Name is too short" },
      { field: "name", code: "invalid", message: "Name is invalid" },
    ];
    const body = {
      error: { code: "validation_failed", message: "Validation failed", request_id: "req-422", fields },
    };
    const { fetch } = fakeFetch(() => jsonResponse(422, body));
    const client = createApiClient({ baseUrl: BASE_URL, fetch, getCsrfToken: () => "t1" });

    const result = await client.PATCH("/api/v1/organization", { body: { name: "" } });
    const error = thrownBy(() => unwrap(result));

    expect(error).toBeInstanceOf(ApiError);
    expect(error).toMatchObject({
      status: 422,
      code: "validation_failed",
      message: "Validation failed",
      requestId: "req-422",
      fields,
    });
  });

  it("returns undefined for a 204 logout", async () => {
    const { fetch } = fakeFetch(() => new Response(null, { status: 204 }));
    const client = createApiClient({ baseUrl: BASE_URL, fetch, getCsrfToken: () => "t1" });

    expect(unwrap(await client.POST("/api/v1/auth/logout"))).toBeUndefined();
  });

  it("throws an unknown_error ApiError for an empty error response", async () => {
    const { fetch } = fakeFetch(() => new Response(null, { status: 401 }));
    const client = createApiClient({ baseUrl: BASE_URL, fetch, getCsrfToken: () => "t1" });

    const result = await client.POST("/api/v1/auth/logout");
    expect(thrownBy(() => unwrap(result))).toMatchObject({ status: 401, code: "unknown_error" });
  });
});
