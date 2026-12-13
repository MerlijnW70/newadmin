import { act, cleanup, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  DISPLAY_NAME_LIMITS,
  ORGANIZATION_NAME_LIMITS,
  PASSWORD_LIMITS,
  SESSION_KEY,
  useRegisterForm,
  type RegisterFormView,
} from "../src/index";
import { account, bodyOf, errorResponse, fakeServer, issuedResponse, renderWithApi } from "./helpers";

afterEach(cleanup);

const REGISTER = "POST /api/v1/auth/register";
const SMILE = "\u{1F600}";
const { min: MIN, max: MAX } = PASSWORD_LIMITS;
const NAME_MAX = DISPLAY_NAME_LIMITS.max;
const ORG_MAX = ORGANIZATION_NAME_LIMITS.max;

type Values = RegisterFormView["values"];

const valid: Values = {
  email: "owner@example.test",
  password: "correct horse battery",
  displayName: "Owner",
  organizationName: "First",
};

function renderRegister(respond: () => Response | Promise<Response>, onSuccess?: () => void) {
  const server = fakeServer({ [REGISTER]: respond });
  const options = onSuccess === undefined ? {} : { onSuccess };
  return { server, ...renderWithApi(() => useRegisterForm(options), server) };
}

function fill(view: RegisterFormView, values: Values) {
  act(() => {
    view.setEmail(values.email);
    view.setPassword(values.password);
    view.setDisplayName(values.displayName);
    view.setOrganizationName(values.organizationName);
  });
}

function checkLocally(values: Values) {
  const { result, server } = renderRegister(() => issuedResponse(201));
  fill(result.current, { ...values, displayName: "" });
  act(() => result.current.submit());
  expect(server.requests).toHaveLength(0);
  const { displayName, ...rest } = result.current.fieldErrors;
  expect(displayName).toEqual(["required"]);
  return rest;
}

describe("useRegisterForm checks", () => {
  it("rejects a password one below the minimum without sending", () => {
    const { result, server } = renderRegister(() => issuedResponse(201));
    fill(result.current, { ...valid, password: "a".repeat(MIN - 1) });
    act(() => result.current.submit());
    expect(result.current.fieldErrors).toStrictEqual({ password: ["password_length"] });
    expect(server.requests).toHaveLength(0);
  });

  it("requires every field", () => {
    const { result, server } = renderRegister(() => issuedResponse(201));
    expect(result.current.values).toEqual({ email: "", password: "", displayName: "", organizationName: "" });
    act(() => result.current.submit());
    expect(result.current.fieldErrors).toStrictEqual({
      email: ["required"],
      password: ["required"],
      displayName: ["required"],
      organizationName: ["required"],
    });
    expect(server.requests).toHaveLength(0);
  });

  it("rejects an email without @", () => {
    expect(checkLocally({ ...valid, email: "owner.example.test" })).toStrictEqual({ email: ["invalid_email"] });
  });

  it("counts password length in code points", () => {
    expect(checkLocally({ ...valid, password: "a".repeat(MIN - 2) + SMILE })).toStrictEqual({ password: ["password_length"] });
    expect(checkLocally({ ...valid, password: "a".repeat(MIN - 1) + SMILE })).toStrictEqual({});
    expect(checkLocally({ ...valid, password: "a".repeat(MAX - 1) + SMILE })).toStrictEqual({});
    expect(checkLocally({ ...valid, password: "a".repeat(MAX) + SMILE })).toStrictEqual({ password: ["password_length"] });
    expect(checkLocally({ ...valid, password: "a".repeat(MIN) })).toStrictEqual({});
    expect(checkLocally({ ...valid, password: "a".repeat(MAX) })).toStrictEqual({});
    expect(checkLocally({ ...valid, password: "a".repeat(MAX + 1) })).toStrictEqual({ password: ["password_length"] });
  });

  it("limits the trimmed display name to its maximum in code points", () => {
    const { result, server } = renderRegister(() => issuedResponse(201));
    fill(result.current, { ...valid, displayName: "a".repeat(NAME_MAX + 1) });
    act(() => result.current.submit());
    expect(result.current.fieldErrors).toStrictEqual({ displayName: ["invalid_length"] });
    expect(server.requests).toHaveLength(0);
    act(() => result.current.setDisplayName(`  ${"a".repeat(NAME_MAX - 1)}${SMILE}  `));
    act(() => result.current.setOrganizationName(""));
    act(() => result.current.submit());
    expect(result.current.fieldErrors).toStrictEqual({ organizationName: ["required"] });
  });

  it("limits the trimmed organization name to its maximum in code points", () => {
    expect(checkLocally({ ...valid, organizationName: `  ${"a".repeat(ORG_MAX)}  ` })).toStrictEqual({});
    expect(checkLocally({ ...valid, organizationName: "a".repeat(ORG_MAX - 1) + SMILE })).toStrictEqual({});
    expect(checkLocally({ ...valid, organizationName: "a".repeat(ORG_MAX + 1) })).toStrictEqual({
      organizationName: ["invalid_length"],
    });
  });

  it("needs at least the minimum after trimming", () => {
    const shortest = SMILE.repeat(ORGANIZATION_NAME_LIMITS.min);
    expect(checkLocally({ ...valid, organizationName: shortest })).toStrictEqual({});
    expect(checkLocally({ ...valid, organizationName: "   " })).toStrictEqual({ organizationName: ["invalid_length"] });
  });

  it("clears only the edited field", () => {
    const { result } = renderRegister(() => issuedResponse(201));
    act(() => result.current.submit());
    act(() => result.current.setDisplayName("Owner"));
    expect(result.current.fieldErrors).toStrictEqual({
      email: ["required"],
      password: ["required"],
      organizationName: ["required"],
    });
    act(() => result.current.setOrganizationName("First"));
    expect(result.current.fieldErrors).toStrictEqual({ email: ["required"], password: ["required"] });
    act(() => result.current.setPassword("p"));
    expect(result.current.fieldErrors).toStrictEqual({ email: ["required"] });
    act(() => result.current.setEmail("e"));
    expect(result.current.fieldErrors).toStrictEqual({});
    expect(result.current.values).toEqual({ email: "e", password: "p", displayName: "Owner", organizationName: "First" });
  });
});

describe("useRegisterForm server", () => {
  it("sends the snake_case body, writes the session and calls onSuccess once", async () => {
    const onSuccess = vi.fn();
    const { result, server, queryClient } = renderRegister(() => issuedResponse(201), onSuccess);
    fill(result.current, valid);
    act(() => result.current.submit());
    await waitFor(() => expect(onSuccess).toHaveBeenCalledTimes(1));
    expect(server.paths()).toEqual([REGISTER]);
    const body = await bodyOf(server.requests[0]);
    expect(Object.keys(body as object).sort()).toEqual(["display_name", "email", "organization_name", "password"]);
    expect(body).toEqual({
      email: "owner@example.test",
      password: "correct horse battery",
      display_name: "Owner",
      organization_name: "First",
    });
    expect(queryClient.getQueryData(SESSION_KEY)).toEqual({
      status: "authenticated",
      account,
      activeOrganizationId: "o1",
    });
    expect(result.current.submitting).toBe(false);
    expect(result.current.pending).toBe(false);
  });

  it("shows the pending state on a 202 without writing a session or calling onSuccess", async () => {
    const onSuccess = vi.fn();
    const accepted = () => new Response(null, { status: 202, headers: { "content-length": "0" } });
    const { result, server, queryClient } = renderRegister(accepted, onSuccess);
    expect(result.current.pending).toBe(false);
    fill(result.current, valid);
    act(() => result.current.submit());
    await waitFor(() => expect(result.current.pending).toBe(true));
    await waitFor(() => expect(result.current.submitting).toBe(false));
    expect(server.paths()).toEqual([REGISTER]);
    expect(onSuccess).not.toHaveBeenCalled();
    expect(queryClient.getQueryData(SESSION_KEY)).toBeUndefined();
    expect(result.current.formError).toBeUndefined();
    expect(result.current.fieldErrors).toStrictEqual({});
  });

  it("maps server field names back to the view fields", async () => {
    const { result } = renderRegister(() =>
      errorResponse(422, "validation_failed", [
        { field: "organization_name", code: "invalid_length", message: "m" },
        { field: "display_name", code: "invalid_length", message: "m" },
        { field: "email", code: "invalid_email", message: "m" },
        { field: "password", code: "password_length", message: "m" },
      ]),
    );
    fill(result.current, valid);
    act(() => result.current.submit());
    await waitFor(() => expect(result.current.submitting).toBe(false));
    await waitFor(() =>
      expect(result.current.fieldErrors).toStrictEqual({
        organizationName: ["invalid_length"],
        displayName: ["invalid_length"],
        email: ["invalid_email"],
        password: ["password_length"],
      }),
    );
    expect(result.current.formError).toBeUndefined();
  });

  it("treats a 201 without a body as unavailable and stays out of the pending state", async () => {
    const onSuccess = vi.fn();
    const empty = () => new Response(null, { status: 201, headers: { "content-length": "0" } });
    const { result, queryClient } = renderRegister(empty, onSuccess);
    fill(result.current, valid);
    act(() => result.current.submit());
    await waitFor(() => expect(result.current.formError).toBe("unavailable"));
    expect(result.current.pending).toBe(false);
    expect(onSuccess).not.toHaveBeenCalled();
    expect(queryClient.getQueryData(SESSION_KEY)).toBeUndefined();
  });

  it("maps a 403 signup_disabled to the form error", async () => {
    const { result } = renderRegister(() => errorResponse(403, "signup_disabled"));
    fill(result.current, valid);
    act(() => result.current.submit());
    await waitFor(() => expect(result.current.formError).toBe("signup_disabled"));
    expect(result.current.fieldErrors).toStrictEqual({});
    expect(result.current.pending).toBe(false);
    expect(result.current.submitting).toBe(false);
    expect(result.current.canSubmit).toBe(true);
  });

  it.each(["email_taken", "slug_taken"])("shows a 409 %s as the form error (E1)", async (code) => {
    const { result, queryClient } = renderRegister(() => errorResponse(409, code));
    fill(result.current, { ...valid, email: "taken@example.com" });
    act(() => result.current.submit());
    await waitFor(() => expect(result.current.formError).toBe(code));
    expect(result.current.fieldErrors).toStrictEqual({});
    expect(result.current.pending).toBe(false);
    expect(queryClient.getQueryData(SESSION_KEY)).toBeUndefined();
  });

  it("shows a 422 field error the form does not know as the form error (E1)", async () => {
    const { result } = renderRegister(() =>
      errorResponse(422, "validation_failed", [
        { field: "email", code: "invalid_email", message: "m" },
        { field: "slug", code: "slug_taken", message: "m" },
      ]),
    );
    fill(result.current, valid);
    act(() => result.current.submit());
    await waitFor(() => expect(result.current.formError).toBe("slug_taken"));
    expect(result.current.fieldErrors).toStrictEqual({ email: ["invalid_email"] });
  });

  it("cannot submit while registering", async () => {
    let resolve: (response: Response) => void = () => undefined;
    const { result } = renderRegister(() => new Promise<Response>((done) => (resolve = done)));
    fill(result.current, valid);
    act(() => result.current.submit());
    await waitFor(() => expect(result.current.submitting).toBe(true));
    expect(result.current.canSubmit).toBe(false);
    resolve(errorResponse(503, "unavailable"));
    await waitFor(() => expect(result.current.formError).toBe("unavailable"));
  });
});
