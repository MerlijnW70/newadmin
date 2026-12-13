import { act, cleanup, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { usePasswordChange, useSession } from "../src/index";
import { account, bodyOf, errorResponse, fakeServer, jsonResponse, renderWithApi } from "./helpers";

afterEach(cleanup);

type Respond = (request: Request) => Response | Promise<Response>;

const SESSION = "GET /api/v1/auth/session";
const CHANGE = "PUT /api/v1/account/password";
const CURRENT = "old horse battery staple";

function session(required: boolean): Response {
  return jsonResponse(200, { account, active_organization_id: "o1", password_change_required: required });
}

function renderChange(respond: Respond, sessionRespond: Respond = () => session(true)) {
  const server = fakeServer({ [SESSION]: sessionRespond, [CHANGE]: respond });
  return { server, ...renderWithApi(() => ({ view: usePasswordChange(), session: useSession() }), server) };
}

type Rendered = ReturnType<typeof renderChange>["result"];

function fill(result: Rendered, current: string, password: string, repeat: string) {
  act(() => result.current.view.setCurrent(current));
  act(() => result.current.view.setPassword(password));
  act(() => result.current.view.setRepeat(repeat));
}

describe("usePasswordChange client checks", () => {
  it("starts empty", () => {
    const { result } = renderChange(() => new Response(null, { status: 204 }));
    expect(result.current.view).toMatchObject({
      values: { current: "", password: "", repeat: "" },
      fieldErrors: {},
      formError: undefined,
      submitting: false,
    });
  });

  it("requires every field and sends nothing", () => {
    const { result, server } = renderChange(() => new Response(null, { status: 204 }));
    act(() => result.current.view.submit());
    expect(result.current.view.fieldErrors).toEqual({
      current: ["required"],
      password: ["required"],
      repeat: ["required"],
    });
    expect(server.paths()).not.toContain(CHANGE);
  });

  it("applies the reset checks and clears only the repeat after a client error", () => {
    const { result, server } = renderChange(() => new Response(null, { status: 204 }));
    const password = crypto.randomUUID();
    fill(result, CURRENT, password, `${password}x`);
    act(() => result.current.view.submit());
    expect(result.current.view.fieldErrors).toEqual({ repeat: ["password_mismatch"] });
    expect(result.current.view.values).toEqual({ current: CURRENT, password, repeat: "" });
    fill(result, CURRENT, "short", "short");
    act(() => result.current.view.submit());
    expect(result.current.view.fieldErrors).toEqual({ password: ["password_length"] });
    expect(server.paths()).not.toContain(CHANGE);
  });

  it("clears only the edited field error", () => {
    const { result } = renderChange(() => new Response(null, { status: 204 }));
    act(() => result.current.view.submit());
    act(() => result.current.view.setCurrent("a"));
    expect(result.current.view.fieldErrors).toEqual({ password: ["required"], repeat: ["required"] });
    act(() => result.current.view.setRepeat("b"));
    expect(result.current.view.fieldErrors).toEqual({ password: ["required"] });
    act(() => result.current.view.setPassword("c"));
    expect(result.current.view.fieldErrors).toEqual({});
    expect(result.current.view.values).toEqual({ current: "a", password: "c", repeat: "b" });
  });
});

describe("usePasswordChange outcomes", () => {
  it("puts the passwords, refetches the session and clears the fields (E3)", async () => {
    let changed = false;
    let finish: (response: Response) => void = () => undefined;
    const { result, server } = renderChange(
      () => new Promise<Response>((done) => (finish = done)),
      () => session(!changed),
    );
    await waitFor(() => expect(result.current.session).toMatchObject({ passwordChangeRequired: true }));
    const password = crypto.randomUUID();
    fill(result, CURRENT, password, password);
    act(() => result.current.view.submit());
    await waitFor(() => expect(result.current.view.submitting).toBe(true));
    await waitFor(() => expect(server.paths()).toEqual([SESSION, CHANGE]));
    expect(await bodyOf(server.requests[1])).toEqual({ current_password: CURRENT, new_password: password });
    expect(server.requests[1]?.headers.get("x-csrf-token")).toBe("token");
    changed = true;
    await act(async () => finish(new Response(null, { status: 204 })));
    await waitFor(() => expect(result.current.session).toMatchObject({ passwordChangeRequired: false }));
    expect(server.paths()).toEqual([SESSION, CHANGE, SESSION]);
    expect(result.current.view.values).toEqual({ current: "", password: "", repeat: "" });
    expect(result.current.view.submitting).toBe(false);
  });

  it("maps server field errors and keeps the values", async () => {
    const fields = [
      { field: "current_password", code: "current_password_invalid", message: "m" },
      { field: "new_password", code: "password_breached", message: "m" },
    ];
    const { result } = renderChange(() => errorResponse(422, "validation_failed", fields));
    const password = crypto.randomUUID();
    fill(result, CURRENT, password, password);
    act(() => result.current.view.submit());
    await waitFor(() =>
      expect(result.current.view.fieldErrors).toEqual({
        current: ["current_password_invalid"],
        password: ["password_breached"],
      }),
    );
    expect(result.current.view.formError).toBeUndefined();
    expect(result.current.view.values).toEqual({ current: CURRENT, password, repeat: password });
  });

  it.each([
    ["an unknown field", () => errorResponse(422, "validation_failed", [{ field: "x", code: "invalid_length", message: "m" }]), "invalid_length"],
    ["a 422 without fields", () => errorResponse(422, "password_unchanged"), "password_unchanged"],
    ["a 429", () => errorResponse(429, "rate_limited"), "rate_limited"],
    ["a 503", () => errorResponse(503, "unavailable"), "unavailable"],
    ["a network failure", () => Promise.reject(new TypeError("offline")), "unavailable"],
  ])("shows %s as the form error", async (_name, respond: Respond, expected) => {
    const { result } = renderChange(respond);
    const password = crypto.randomUUID();
    fill(result, CURRENT, password, password);
    act(() => result.current.view.submit());
    await waitFor(() => expect(result.current.view.formError).toBe(expected));
    expect(result.current.view.fieldErrors).toEqual({});
    expect(result.current.view.submitting).toBe(false);
    act(() => result.current.view.setCurrent("other"));
    expect(result.current.view.formError).toBeUndefined();
  });
});
