import { act, cleanup, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { resolveLocale, useLocale, useLogout, useSession, useSwitchOrganization } from "../src/index";
import { account, errorResponse, fakeServer, jsonResponse, renderWithApi, sessionResponse } from "./helpers";

afterEach(cleanup);

const SESSION = "GET /api/v1/auth/session";

describe("resolveLocale", () => {
  it("prefers the user's saved locale over every other source (E2)", () => {
    expect(resolveLocale({ user: "nl", organization: "en", browser: "en", fallback: "en" })).toBe("nl");
    expect(resolveLocale({ user: "en", organization: "nl", browser: "nl", fallback: "nl" })).toBe("en");
  });

  it("uses the organization default when the user has no saved locale (E2)", () => {
    expect(resolveLocale({ organization: "en", browser: "nl", fallback: "nl" })).toBe("en");
    expect(resolveLocale({ user: undefined, organization: "nl", browser: "en", fallback: "en" })).toBe("nl");
  });

  it("falls back to the browser locale and then the default", () => {
    expect(resolveLocale({ browser: "en", fallback: "nl" })).toBe("en");
    expect(resolveLocale({ organization: undefined, browser: "nl", fallback: "en" })).toBe("nl");
    expect(resolveLocale({ fallback: "nl" })).toBe("nl");
    expect(resolveLocale({ browser: undefined, fallback: "en" })).toBe("en");
  });
});

describe("useLocale", () => {
  it("uses the browser locale, then the default, while signed out", async () => {
    const server = fakeServer({ [SESSION]: () => errorResponse(401, "unauthorized") });
    const browser = renderWithApi(() => useLocale("en", "nl"), server);
    await waitFor(() => expect(server.paths()).toEqual([SESSION]));
    expect(browser.result.current).toBe("en");
    cleanup();
    const none = renderWithApi(() => useLocale(undefined, "nl"), fakeServer({ [SESSION]: () => errorResponse(401, "unauthorized") }));
    expect(none.result.current).toBe("nl");
  });

  it("shows the saved locale of the user over an English browser and the browser locale after sign-out (E2)", async () => {
    const server = fakeServer({
      [SESSION]: () => sessionResponse(),
      "POST /api/v1/auth/logout": () => new Response(null, { status: 204 }),
    });
    const { result } = renderWithApi(() => ({ locale: useLocale("en", "en"), logout: useLogout() }), server);
    expect(result.current.locale).toBe("en");
    await waitFor(() => expect(result.current.locale).toBe("nl"));
    act(() => result.current.logout.logout());
    await waitFor(() => expect(result.current.locale).toBe("en"));
  });

  it("switches to the organization default when the user has no saved locale (E2)", async () => {
    const { locale: _saved, ...user } = account.user;
    const organizations = [account.organizations[0], { ...account.organizations[1], default_locale: "en" }];
    const unsaved = { user, organizations };
    const server = fakeServer({
      [SESSION]: () => jsonResponse(200, { account: unsaved, active_organization_id: "o1" }),
      "POST /api/v1/auth/switch-organization": () =>
        jsonResponse(200, { account: unsaved, active_organization_id: "o2", csrf_token: "fresh" }),
    });
    const { result } = renderWithApi(() => ({ locale: useLocale("en", "en"), switchTo: useSwitchOrganization() }), server);
    await waitFor(() => expect(result.current.locale).toBe("nl"));
    act(() => result.current.switchTo.mutate("o2"));
    await waitFor(() => expect(result.current.locale).toBe("en"));
  });

  it("uses the browser locale when the active organization is unknown and nothing is saved", async () => {
    const { locale: _saved, ...user } = account.user;
    const server = fakeServer({
      [SESSION]: () => jsonResponse(200, { account: { ...account, user }, active_organization_id: null }),
    });
    const { result } = renderWithApi(() => ({ locale: useLocale("en", "nl"), session: useSession() }), server);
    await waitFor(() => expect(result.current.session.status).toBe("authenticated"));
    expect(result.current.locale).toBe("en");
  });

  it("follows a session change without a reload", async () => {
    const english = { ...account, user: { ...account.user, locale: "en" as const } };
    const server = fakeServer({
      [SESSION]: () => sessionResponse("o1"),
      "POST /api/v1/auth/switch-organization": () =>
        jsonResponse(200, { account: english, active_organization_id: "o2", csrf_token: "fresh" }),
    });
    const { result } = renderWithApi(() => ({ locale: useLocale("nl", "nl"), switchTo: useSwitchOrganization() }), server);
    await waitFor(() => expect(server.paths()).toEqual([SESSION]));
    await waitFor(() => expect(result.current.locale).toBe("nl"));
    act(() => result.current.switchTo.mutate("o2"));
    await waitFor(() => expect(result.current.locale).toBe("en"));
  });
});
