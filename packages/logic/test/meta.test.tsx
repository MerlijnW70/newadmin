import { cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, expectTypeOf, it } from "vitest";
import { useAppMeta, type AppMeta } from "../src/index";
import { errorResponse, fakeServer, jsonResponse, renderWithApi } from "./helpers";

afterEach(cleanup);

const META = "GET /api/v1/meta";

describe("useAppMeta", () => {
  it("is empty while loading and then returns the name, version and business time zone", async () => {
    const server = fakeServer({ [META]: () => jsonResponse(200, { name: "X", slug: "x", version: "1", business_time_zone: "Europe/Amsterdam" }) });
    const { result } = renderWithApi(() => useAppMeta(), server);
    expect(result.current).toEqual({ name: undefined, version: undefined, businessTimeZone: undefined });
    await waitFor(() => expect(result.current).toEqual({ name: "X", version: "1", businessTimeZone: "Europe/Amsterdam" }));
    expect(Object.keys(result.current).sort()).toEqual(["businessTimeZone", "name", "version"]);
    expect(server.paths()).toEqual([META]);
  });

  it("makes no second request on a re-render and never goes stale", async () => {
    const server = fakeServer({ [META]: () => jsonResponse(200, { name: "X", slug: "x", version: "1", business_time_zone: "Europe/Amsterdam" }) });
    const { result, rerender, queryClient } = renderWithApi(() => useAppMeta(), server);
    await waitFor(() => expect(result.current.name).toBe("X"));
    rerender();
    expect(result.current).toEqual({ name: "X", version: "1", businessTimeZone: "Europe/Amsterdam" });
    expect(queryClient.getQueryCache().getAll()[0]?.isStale()).toBe(false);
    await queryClient.refetchQueries({ stale: true });
    expect(server.requests).toHaveLength(1);
  });

  it("gives undefined fields on a server error without throwing", async () => {
    const server = fakeServer({ [META]: () => errorResponse(500, "internal") });
    const { result, queryClient } = renderWithApi(() => useAppMeta(), server);
    await waitFor(() => expect(queryClient.getQueryCache().getAll()[0]?.state.status).toBe("error"));
    expect(result.current).toEqual({ name: undefined, version: undefined, businessTimeZone: undefined });
    expect(server.paths()[0]).toBe(META);
  });

  it("throws outside the provider", () => {
    expect(() => renderHook(() => useAppMeta())).toThrow("useApiClient must be used inside ApiProvider");
  });

  it("types the fields from the generated schema", () => {
    expectTypeOf<AppMeta>().toEqualTypeOf<{
      name: string | undefined;
      version: string | undefined;
      businessTimeZone: string | undefined;
    }>();
    expectTypeOf(useAppMeta).returns.toEqualTypeOf<AppMeta>();
  });
});
