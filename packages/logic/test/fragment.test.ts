import { describe, expect, it, vi } from "vitest";
import { takeFragmentToken, type FragmentHistory } from "../src/index";

function fakeHistory(state: unknown = { page: 1 }) {
  const replaceState = vi.fn<FragmentHistory["replaceState"]>();
  return { state, replaceState };
}

describe("takeFragmentToken (R1)", () => {
  it("reads the token from the fragment and clears the hash at once", () => {
    const history = fakeHistory();
    const location = { pathname: "/verify-email", search: "", hash: "#token=abc.DEF-123" };
    expect(takeFragmentToken(location, history)).toBe("abc.DEF-123");
    expect(history.replaceState).toHaveBeenCalledExactlyOnceWith({ page: 1 }, "", "/verify-email");
  });

  it("keeps the path and the query", () => {
    const history = fakeHistory(null);
    const location = { pathname: "/reset-password", search: "?lang=nl&x=1", hash: "#other=1&token=t0k3n" };
    expect(takeFragmentToken(location, history)).toBe("t0k3n");
    expect(history.replaceState).toHaveBeenCalledExactlyOnceWith(null, "", "/reset-password?lang=nl&x=1");
  });

  it("returns undefined for a missing token and still clears the hash", () => {
    const history = fakeHistory();
    expect(takeFragmentToken({ pathname: "/verify-email", search: "", hash: "" }, history)).toBeUndefined();
    expect(takeFragmentToken({ pathname: "/verify-email", search: "", hash: "#other=1" }, history)).toBeUndefined();
    expect(history.replaceState).toHaveBeenCalledTimes(2);
    expect(history.replaceState).toHaveBeenLastCalledWith({ page: 1 }, "", "/verify-email");
  });

  it("returns undefined for an empty token", () => {
    const history = fakeHistory();
    const location = { pathname: "/reset-password", search: "?a=b", hash: "#token=" };
    expect(takeFragmentToken(location, history)).toBeUndefined();
    expect(history.replaceState).toHaveBeenCalledExactlyOnceWith({ page: 1 }, "", "/reset-password?a=b");
  });

  it("does not read a token from the query", () => {
    const history = fakeHistory();
    const location = { pathname: "/verify-email", search: "?token=query", hash: "" };
    expect(takeFragmentToken(location, history)).toBeUndefined();
  });
});
