import { ApiError } from "@app/api-client";
import { act, cleanup, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { SESSION_KEY, fieldErrorsFrom, formErrorFrom, useLoginForm, useSession, type LoginView } from "../src/index";
import { account, bodyOf, errorResponse, fakeServer, issuedResponse, renderWithApi, sessionResponse } from "./helpers";

afterEach(cleanup);

const LOGIN = "POST /api/v1/auth/login";
const SESSION = "GET /api/v1/auth/session";
const LOGIN_FIELDS = new Map([
  ["email", "email"],
  ["password", "password"],
] as const);

function apiError(status: number, code: string, fields: { field: string; code: string }[] = []) {
  return new ApiError(
    status,
    code,
    code,
    "rid",
    fields.map((field) => ({ ...field, message: field.code })),
  );
}

function deferred() {
  let resolve: (response: Response) => void = () => undefined;
  const promise = new Promise<Response>((done) => {
    resolve = done;
  });
  return { promise, resolve };
}

function passwordStep(view: LoginView) {
  if (view.step !== "password") throw new Error("not on the password step");
  return view;
}

function renderLogin(respond: () => Response | Promise<Response>, onSuccess?: () => void) {
  const server = fakeServer({ [LOGIN]: respond });
  const options = onSuccess === undefined ? {} : { onSuccess };
  return { server, ...renderWithApi(() => passwordStep(useLoginForm(options)), server) };
}

function fill(view: { setEmail(value: string): void; setPassword(value: string): void }) {
  act(() => {
    view.setEmail("owner@example.test");
    view.setPassword("correct horse battery");
  });
}

describe("formErrorFrom", () => {
  it("maps statuses to form-level codes", () => {
    expect(formErrorFrom(apiError(401, "unauthorized"))).toBe("invalid_credentials");
    expect(formErrorFrom(apiError(401, "mfa_code_invalid"))).toBe("mfa_code_invalid");
    expect(formErrorFrom(apiError(400, "unauthorized"))).toBe("unauthorized");
    expect(formErrorFrom(apiError(429, "rate_limited"))).toBe("rate_limited");
    expect(formErrorFrom(apiError(429, "ai_budget_exhausted"))).toBe("rate_limited");
    expect(formErrorFrom(apiError(401, "mfa_required"))).toBe("mfa_required");
    expect(formErrorFrom(apiError(409, "email_taken"))).toBe("email_taken");
    expect(formErrorFrom(apiError(404, "not_found"))).toBe("not_found");
    expect(formErrorFrom(apiError(403, "signup_disabled"))).toBe("signup_disabled");
    expect(formErrorFrom(apiError(403, "email_not_verified"))).toBe("email_not_verified");
    expect(formErrorFrom(apiError(403, "unknown_error"))).toBe("unavailable");
    expect(formErrorFrom(apiError(500, "internal"))).toBe("unavailable");
    expect(formErrorFrom(apiError(503, "unavailable"))).toBe("unavailable");
    expect(formErrorFrom(apiError(400, "unknown_error"))).toBe("unavailable");
    expect(formErrorFrom(new TypeError("failed to fetch"))).toBe("unavailable");
    expect(formErrorFrom(apiError(499, "client_closed"))).toBe("client_closed");
    expect(formErrorFrom(apiError(422, "validation_failed"))).toBe("validation_failed");
    expect(formErrorFrom(apiError(499, "unknown_error"))).toBe("unavailable");
    expect(formErrorFrom(apiError(500, "unauthorized"))).toBe("unavailable");
  });

  it("returns nothing only when every field error maps to a known field", () => {
    const mapped = apiError(422, "validation_failed", [
      { field: "email", code: "invalid_email" },
      { field: "password", code: "weak" },
    ]);
    const partly = apiError(422, "validation_failed", [
      { field: "email", code: "invalid_email" },
      { field: "captcha", code: "captcha_failed" },
      { field: "token", code: "token_invalid" },
    ]);
    expect(formErrorFrom(mapped, LOGIN_FIELDS)).toBeUndefined();
    expect(formErrorFrom(mapped)).toBe("invalid_email");
    expect(formErrorFrom(partly, LOGIN_FIELDS)).toBe("captcha_failed");
  });
});

describe("fieldErrorsFrom", () => {
  it("maps known fields and collects unknown ones in the form bucket", () => {
    const error = apiError(422, "validation_failed", [
      { field: "email", code: "invalid_email" },
      { field: "email", code: "taken" },
      { field: "captcha", code: "required" },
      { field: "toString", code: "odd" },
    ]);
    expect(fieldErrorsFrom(error, LOGIN_FIELDS)).toStrictEqual({
      email: ["invalid_email", "taken"],
      form: ["required", "odd"],
    });
  });

  it("returns no field errors for anything but an ApiError", () => {
    expect(fieldErrorsFrom(new TypeError("failed to fetch"), LOGIN_FIELDS)).toStrictEqual({});
  });
});

describe("useLoginForm checks", () => {
  it("sends nothing for empty fields and clears only the edited field", () => {
    const { result, server } = renderLogin(() => issuedResponse());
    expect(result.current.values).toEqual({ email: "", password: "" });
    expect(result.current.fieldErrors).toStrictEqual({});
    expect(result.current.canSubmit).toBe(true);
    act(() => result.current.submit());
    expect(server.requests).toHaveLength(0);
    expect(result.current.fieldErrors).toStrictEqual({ email: ["required"], password: ["required"] });
    expect(result.current.formError).toBeUndefined();
    act(() => result.current.setEmail("o"));
    expect(result.current.values).toEqual({ email: "o", password: "" });
    expect(result.current.fieldErrors).toStrictEqual({ password: ["required"] });
    act(() => result.current.setPassword("p"));
    expect(result.current.values).toEqual({ email: "o", password: "p" });
    expect(result.current.fieldErrors).toStrictEqual({});
  });

  it("rejects an email without @ and sends nothing", () => {
    const { result, server } = renderLogin(() => issuedResponse());
    act(() => {
      result.current.setEmail("owner.example.test");
      result.current.setPassword("secret");
    });
    act(() => result.current.submit());
    expect(result.current.fieldErrors).toStrictEqual({ email: ["invalid_email"] });
    expect(server.requests).toHaveLength(0);
  });
});

describe("useLoginForm server errors", () => {
  it.each([
    ["a 401", () => errorResponse(401, "unauthorized"), "invalid_credentials"],
    ["a 429", () => errorResponse(429, "rate_limited"), "rate_limited"],
    ["a 403 email_not_verified", () => errorResponse(403, "email_not_verified"), "email_not_verified"],
    ["a 503", () => errorResponse(503, "unavailable"), "unavailable"],
    ["a fetch rejection", () => Promise.reject(new TypeError("failed to fetch")), "unavailable"],
  ])("maps %s to a form error and stops submitting", async (_name, respond, code) => {
    const { result, server } = renderLogin(respond);
    fill(result.current);
    act(() => result.current.submit());
    await waitFor(() => expect(result.current.formError).toBe(code));
    expect(result.current.submitting).toBe(false);
    expect(result.current.canSubmit).toBe(true);
    expect(result.current.fieldErrors).toStrictEqual({});
    expect(server.requests).toHaveLength(1);
  });

  it("maps a 403 email_not_verified to its own outcome", async () => {
    const { result, server } = renderLogin(() => errorResponse(403, "email_not_verified"));
    expect(result.current.emailNotVerified).toBe(false);
    fill(result.current);
    act(() => result.current.submit());
    await waitFor(() => expect(result.current.formError).toBe("email_not_verified"));
    expect(result.current.emailNotVerified).toBe(true);
    expect(result.current.submitting).toBe(false);
    expect(result.current.fieldErrors).toStrictEqual({});
    expect(server.requests).toHaveLength(1);
    act(() => result.current.setPassword("another password"));
    expect(result.current.emailNotVerified).toBe(false);
  });

  it("keeps other errors apart from email_not_verified", async () => {
    const { result } = renderLogin(() => errorResponse(401, "unauthorized"));
    fill(result.current);
    act(() => result.current.submit());
    await waitFor(() => expect(result.current.formError).toBe("invalid_credentials"));
    expect(result.current.emailNotVerified).toBe(false);
  });

  it("is submitting and cannot submit while the request is in flight", async () => {
    const pending = deferred();
    const { result } = renderLogin(() => pending.promise);
    fill(result.current);
    act(() => result.current.submit());
    await waitFor(() => expect(result.current.submitting).toBe(true));
    expect(result.current.canSubmit).toBe(false);
    pending.resolve(errorResponse(401, "unauthorized"));
    await waitFor(() => expect(result.current.submitting).toBe(false));
    expect(result.current.canSubmit).toBe(true);
  });

  it("maps validation fields and uses the form bucket as the form error", async () => {
    const { result } = renderLogin(() =>
      errorResponse(422, "validation_failed", [
        { field: "email", code: "invalid_email", message: "m" },
        { field: "captcha", code: "captcha_failed", message: "m" },
      ]),
    );
    fill(result.current);
    act(() => result.current.submit());
    await waitFor(() => expect(result.current.formError).toBe("captcha_failed"));
    expect(result.current.fieldErrors).toStrictEqual({ email: ["invalid_email"] });
  });

  it("clears the form error when a field is edited and resets errors on the next submit", async () => {
    const invalid = () =>
      errorResponse(422, "validation_failed", [
        { field: "password", code: "weak", message: "m" },
        { field: "captcha", code: "captcha_failed", message: "m" },
      ]);
    const responses = [errorResponse(401, "unauthorized"), invalid(), invalid()];
    const pending = deferred();
    const { result } = renderLogin(() => responses.shift() ?? pending.promise);
    fill(result.current);
    act(() => result.current.submit());
    await waitFor(() => expect(result.current.formError).toBe("invalid_credentials"));
    act(() => result.current.setPassword("another password"));
    expect(result.current.formError).toBeUndefined();
    act(() => result.current.submit());
    await waitFor(() => expect(result.current.formError).toBe("captcha_failed"));
    expect(result.current.fieldErrors).toStrictEqual({ password: ["weak"] });
    act(() => result.current.setEmail("other@example.test"));
    expect(result.current.formError).toBeUndefined();
    expect(result.current.fieldErrors).toStrictEqual({ password: ["weak"] });
    act(() => result.current.submit());
    await waitFor(() => expect(result.current.formError).toBe("captcha_failed"));
    act(() => result.current.submit());
    expect(result.current.fieldErrors).toStrictEqual({});
    expect(result.current.formError).toBeUndefined();
    await waitFor(() => expect(result.current.submitting).toBe(true));
  });
});

describe("useLoginForm success", () => {
  it("posts the credentials, writes the session and then calls onSuccess once", async () => {
    let loggedIn = false;
    const server = fakeServer({
      [SESSION]: () => (loggedIn ? sessionResponse() : errorResponse(401, "unauthorized")),
      [LOGIN]: () => {
        loggedIn = true;
        return issuedResponse();
      },
    });
    let sessionAtSuccess: unknown;
    const onSuccess = vi.fn(() => {
      sessionAtSuccess = rendered.queryClient.getQueryData(SESSION_KEY);
    });
    const rendered = renderWithApi(() => ({ session: useSession(), login: passwordStep(useLoginForm({ onSuccess })) }), server);
    const { result } = rendered;
    await waitFor(() => expect(result.current.session).toEqual({ status: "anonymous" }));
    fill(result.current.login);
    act(() => result.current.login.submit());
    await waitFor(() => expect(onSuccess).toHaveBeenCalledTimes(1));
    const authenticated = { status: "authenticated", account, activeOrganizationId: "o1" };
    expect(sessionAtSuccess).toEqual(authenticated);
    await waitFor(() => expect(result.current.session).toEqual(authenticated));
    expect(result.current.login.submitting).toBe(false);
    expect(server.paths()).toEqual([SESSION, LOGIN, SESSION]);
    expect(await bodyOf(server.requests[1])).toEqual({ email: "owner@example.test", password: "correct horse battery" });
    expect(onSuccess).toHaveBeenCalledTimes(1);
  });

  it("writes the session without an onSuccess callback", async () => {
    const { result, queryClient } = renderLogin(() => issuedResponse());
    fill(result.current);
    act(() => result.current.submit());
    await waitFor(() => expect(queryClient.getQueryData(SESSION_KEY)).toEqual({
      status: "authenticated",
      account,
      activeOrganizationId: "o1",
    }));
    expect(result.current.formError).toBeUndefined();
  });
});
