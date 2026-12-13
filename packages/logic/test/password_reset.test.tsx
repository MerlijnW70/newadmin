import { act, cleanup, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { PASSWORD_LIMITS, usePasswordResetConfirm, usePasswordResetRequest } from "../src/index";
import { bodyOf, errorResponse, fakeServer, renderWithApi, type FakeServer } from "./helpers";

afterEach(cleanup);

type Respond = (request: Request) => Response | Promise<Response>;

const REQUEST = "POST /api/v1/auth/password-reset";
const CONFIRM = "POST /api/v1/auth/password-reset/confirm";
const TOKEN = "reset-token-1";
const EMAIL = "owner@example.com";

function newPassword(): string {
  return crypto.randomUUID();
}

function noContent(status: number): Response {
  return new Response(null, { status });
}

function sent(server: FakeServer, path: string): number {
  return server.paths().filter((entry) => entry === path).length;
}

function renderRequest(respond: Respond = () => noContent(202)) {
  const server = fakeServer({ [REQUEST]: respond });
  return { ...renderWithApi(() => usePasswordResetRequest(), server), server };
}

function renderConfirm(
  respond: Respond = () => noContent(204),
  { token }: { token: string | undefined } = { token: TOKEN },
) {
  const navigate = vi.fn<(url: string) => void>();
  const server = fakeServer({ [CONFIRM]: respond });
  return { ...renderWithApi(() => usePasswordResetConfirm(token, { navigate }), server), server, navigate };
}

describe("usePasswordResetRequest (R4)", () => {
  it("starts empty and not sent", () => {
    const { result } = renderRequest();
    expect(result.current).toMatchObject({ email: "", fieldErrors: {}, formError: undefined, sent: false });
    expect(result.current.submitting).toBe(false);
  });

  it("checks the email before sending anything", () => {
    const { result, server } = renderRequest();
    act(() => result.current.submit());
    expect(result.current.fieldErrors).toEqual({ email: ["required"] });
    act(() => result.current.setEmail("owner"));
    expect(result.current.fieldErrors).toEqual({});
    act(() => result.current.submit());
    expect(result.current.fieldErrors).toEqual({ email: ["invalid_email"] });
    expect(server.requests).toHaveLength(0);
  });

  it("posts the email and shows the sent state after a 202", async () => {
    let finish: (response: Response) => void = () => undefined;
    const { result, server } = renderRequest(() => new Promise<Response>((done) => (finish = done)));
    act(() => result.current.setEmail(EMAIL));
    act(() => result.current.submit());
    await waitFor(() => expect(result.current.submitting).toBe(true));
    expect(result.current.fieldErrors).toEqual({});
    await waitFor(() => expect(sent(server, REQUEST)).toBe(1));
    expect(await bodyOf(server.requests[0])).toEqual({ email: EMAIL });
    expect(server.requests[0]?.headers.get("x-csrf-token")).toBe("token");
    await act(async () => finish(noContent(202)));
    await waitFor(() => expect(result.current.sent).toBe(true));
    expect(result.current.formError).toBeUndefined();
  });

  it.each([
    [404, "not_found"],
    [422, "validation_failed"],
  ])("shows the same sent state for %i %s (E4)", async (status, code) => {
    const { result } = renderRequest(() => errorResponse(status, code));
    act(() => result.current.setEmail(EMAIL));
    act(() => result.current.submit());
    await waitFor(() => expect(result.current.sent).toBe(true));
    expect(result.current.formError).toBeUndefined();
  });

  it.each([
    [429, "rate_limited", "rate_limited"],
    [503, "unavailable", "unavailable"],
    [500, "internal", "unavailable"],
    [403, "forbidden", "forbidden"],
  ])("shows a form error and not sent for %i %s (E4)", async (status, code, expected) => {
    const { result } = renderRequest(() => errorResponse(status, code));
    act(() => result.current.setEmail(EMAIL));
    act(() => result.current.submit());
    await waitFor(() => expect(result.current.formError).toBe(expected));
    expect(result.current.sent).toBe(false);
    expect(result.current.submitting).toBe(false);
  });

  it("shows unavailable on a network failure and clears it when typing", async () => {
    const { result } = renderRequest(() => Promise.reject(new TypeError("offline")));
    act(() => result.current.setEmail(EMAIL));
    act(() => result.current.submit());
    await waitFor(() => expect(result.current.formError).toBe("unavailable"));
    expect(result.current.sent).toBe(false);
    act(() => result.current.setEmail("other@example.com"));
    expect(result.current.formError).toBeUndefined();
    expect(result.current.email).toBe("other@example.com");
  });

  it("clears the previous error when submitting again", async () => {
    let attempt = 0;
    const { result } = renderRequest(() => {
      attempt += 1;
      return attempt === 1 ? Promise.reject(new TypeError("offline")) : new Promise<Response>(() => undefined);
    });
    act(() => result.current.setEmail(EMAIL));
    act(() => result.current.submit());
    await waitFor(() => expect(result.current.formError).toBe("unavailable"));
    act(() => result.current.submit());
    expect(result.current.formError).toBeUndefined();
  });
});

function fill(result: { current: ReturnType<typeof usePasswordResetConfirm> }, password: string, repeat: string) {
  act(() => result.current.setPassword(password));
  act(() => result.current.setRepeat(repeat));
}

describe("usePasswordResetConfirm client checks (R5)", () => {
  it("starts ready with empty values", () => {
    const { result } = renderConfirm();
    expect(result.current).toMatchObject({
      status: "ready",
      values: { password: "", repeat: "" },
      fieldErrors: {},
      formError: undefined,
      submitting: false,
    });
  });

  it("requires both fields", () => {
    const { result, server } = renderConfirm();
    act(() => result.current.submit());
    expect(result.current.fieldErrors).toEqual({ password: ["required"], repeat: ["required"] });
    expect(server.requests).toHaveLength(0);
  });

  it("reports a mismatch on the repeat field and clears only the repeat", () => {
    const { result, server } = renderConfirm();
    const password = newPassword();
    fill(result, password, `${password}x`);
    act(() => result.current.submit());
    expect(result.current.fieldErrors).toEqual({ repeat: ["password_mismatch"] });
    expect(result.current.values).toEqual({ password, repeat: "" });
    expect(server.requests).toHaveLength(0);
  });

  it.each([
    ["one below the minimum", PASSWORD_LIMITS.min - 1],
    ["one above the maximum", PASSWORD_LIMITS.max + 1],
  ])("applies the password length rule to a password %s", (_name, length) => {
    const { result, server } = renderConfirm();
    const password = "a".repeat(length);
    fill(result, password, password);
    act(() => result.current.submit());
    expect(result.current.fieldErrors).toEqual({ password: ["password_length"] });
    expect(server.requests).toHaveLength(0);
  });

  it.each([PASSWORD_LIMITS.min, PASSWORD_LIMITS.max])("sends a password of %i characters", async (length) => {
    const { result, server } = renderConfirm();
    const password = "a".repeat(length);
    fill(result, password, password);
    act(() => result.current.submit());
    expect(result.current.fieldErrors).toEqual({});
    await waitFor(() => expect(sent(server, CONFIRM)).toBe(1));
  });

  it("clears only the edited field error and the form error", () => {
    const { result } = renderConfirm();
    act(() => result.current.submit());
    act(() => result.current.setPassword("a"));
    expect(result.current.fieldErrors).toEqual({ repeat: ["required"] });
    expect(result.current.values).toEqual({ password: "a", repeat: "" });
    act(() => result.current.setRepeat("b"));
    expect(result.current.fieldErrors).toEqual({});
    expect(result.current.values).toEqual({ password: "a", repeat: "b" });
  });

  it("shows invalid and sends nothing without a token (E3)", () => {
    const { result, server } = renderConfirm(undefined, { token: undefined });
    expect(result.current.status).toBe("invalid");
    const password = newPassword();
    fill(result, password, password);
    act(() => result.current.submit());
    expect(server.requests).toHaveLength(0);
  });

  it("navigates to the home page to sign in", () => {
    const { result, navigate } = renderConfirm();
    result.current.signIn();
    expect(navigate).toHaveBeenCalledExactlyOnceWith("/");
  });
});

describe("usePasswordResetConfirm outcomes (R5)", () => {
  it("posts the token and new password, clears the values and shows done after 204", async () => {
    let finish: (response: Response) => void = () => undefined;
    const { result, server } = renderConfirm(() => new Promise<Response>((done) => (finish = done)));
    const password = newPassword();
    fill(result, password, password);
    act(() => result.current.submit());
    expect(result.current.values).toEqual({ password, repeat: password });
    await waitFor(() => expect(result.current.submitting).toBe(true));
    await waitFor(() => expect(sent(server, CONFIRM)).toBe(1));
    expect(await bodyOf(server.requests[0])).toEqual({ token: TOKEN, new_password: password });
    await act(async () => finish(noContent(204)));
    await waitFor(() => expect(result.current.status).toBe("done"));
    expect(result.current.values).toEqual({ password: "", repeat: "" });
    expect(result.current.submitting).toBe(false);
  });

  it("shows invalid for a used link (E1)", async () => {
    const { result } = renderConfirm(() => errorResponse(400, "token_invalid"));
    const password = newPassword();
    fill(result, password, password);
    act(() => result.current.submit());
    await waitFor(() => expect(result.current.status).toBe("invalid"));
    expect(result.current.formError).toBeUndefined();
  });

  it("maps 422 field errors onto the password field", async () => {
    const fields = [{ field: "new_password", code: "password_breached", message: "breached" }];
    const { result } = renderConfirm(() => errorResponse(422, "validation_failed", fields));
    const password = newPassword();
    fill(result, password, password);
    act(() => result.current.submit());
    await waitFor(() => expect(result.current.fieldErrors).toEqual({ password: ["password_breached"] }));
    expect(result.current.formError).toBeUndefined();
    expect(result.current.status).toBe("ready");
    expect(result.current.values).toEqual({ password, repeat: password });
  });

  it("shows an unknown 422 field as the form error", async () => {
    const fields = [{ field: "other", code: "invalid_length", message: "length" }];
    const { result } = renderConfirm(() => errorResponse(422, "validation_failed", fields));
    const password = newPassword();
    fill(result, password, password);
    act(() => result.current.submit());
    await waitFor(() => expect(result.current.formError).toBe("invalid_length"));
    expect(result.current.fieldErrors).toEqual({});
  });

  it.each([
    ["429", () => errorResponse(429, "rate_limited"), "rate_limited"],
    ["503", () => errorResponse(503, "unavailable"), "unavailable"],
    ["400 with another code", () => errorResponse(400, "invalid_body"), "invalid_body"],
    ["400 with a code the client does not know", () => errorResponse(400, "made_up_code"), "unavailable"],
    ["a network failure", () => Promise.reject(new TypeError("offline")), "unavailable"],
  ])("maps %s to its form error", async (_name, respond: Respond, expected) => {
    const { result, server } = renderConfirm(respond);
    const password = newPassword();
    fill(result, password, password);
    act(() => result.current.submit());
    await waitFor(() => expect(sent(server, CONFIRM)).toBe(1));
    await waitFor(() => expect(result.current.submitting).toBe(false));
    expect(result.current.formError).toBe(expected);
    expect(result.current.status).toBe("ready");
  });

  it("clears the form error when submitting again", async () => {
    let attempt = 0;
    const { result } = renderConfirm(() => {
      attempt += 1;
      return attempt === 1 ? errorResponse(429, "rate_limited") : new Promise<Response>(() => undefined);
    });
    const password = newPassword();
    fill(result, password, password);
    act(() => result.current.submit());
    await waitFor(() => expect(result.current.formError).toBe("rate_limited"));
    act(() => result.current.submit());
    expect(result.current.formError).toBeUndefined();
  });
});
