import { act, cleanup, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { SESSION_KEY, useLoginForm, type LoginView } from "../src/index";
import { account, bodyOf, errorResponse, fakeServer, issuedResponse, jsonResponse, renderWithApi } from "./helpers";

afterEach(cleanup);

type Respond = (request: Request) => Response | Promise<Response>;

const LOGIN = "POST /api/v1/auth/login";
const MFA = "POST /api/v1/auth/login/mfa";
const EMAIL = "owner@example.com";
const PASSWORD = "correct horse battery";

function challenge(value = "challenge-1"): Response {
  return jsonResponse(202, { challenge: value });
}

function passwordStep(view: LoginView) {
  if (view.step !== "password") throw new Error("not on the password step");
  return view;
}

function mfaStep(view: LoginView) {
  if (view.step !== "mfa") throw new Error("not on the mfa step");
  return view;
}

function renderFlow(mfa: Respond, login: Respond = () => challenge()) {
  const onSuccess = vi.fn();
  const server = fakeServer({ [LOGIN]: login, [MFA]: mfa });
  return { server, onSuccess, ...renderWithApi(() => useLoginForm({ onSuccess }), server) };
}

async function signInWithPassword(result: { current: LoginView }) {
  act(() => {
    const view = passwordStep(result.current);
    view.setEmail(EMAIL);
    view.setPassword(PASSWORD);
  });
  act(() => passwordStep(result.current).submit());
  await waitFor(() => expect(result.current.step).toBe("mfa"));
}

function enter(result: { current: LoginView }, code: string) {
  act(() => mfaStep(result.current).setCode(code));
  act(() => mfaStep(result.current).submit());
}

describe("two-step sign-in (E2)", () => {
  it("moves to the code step on a 202 without writing a session", async () => {
    const { result, server, queryClient, onSuccess } = renderFlow(() => issuedResponse());
    await signInWithPassword(result);
    expect(mfaStep(result.current)).toMatchObject({
      code: "",
      recovery: false,
      fieldErrors: {},
      formError: undefined,
      submitting: false,
      canSubmit: true,
    });
    expect(server.paths()).toEqual([LOGIN]);
    expect(onSuccess).not.toHaveBeenCalled();
    expect(queryClient.getQueryData(SESSION_KEY)).toBeUndefined();
  });

  it("checks the TOTP code before sending", async () => {
    const { result, server } = renderFlow(() => issuedResponse());
    await signInWithPassword(result);
    act(() => mfaStep(result.current).submit());
    expect(mfaStep(result.current).fieldErrors).toEqual({ code: ["required"] });
    enter(result, "12345");
    expect(mfaStep(result.current).fieldErrors).toEqual({ code: ["mfa_code_invalid"] });
    enter(result, "12a456");
    expect(mfaStep(result.current).fieldErrors).toEqual({ code: ["mfa_code_invalid"] });
    enter(result, "1234567");
    expect(mfaStep(result.current).fieldErrors).toEqual({ code: ["mfa_code_invalid"] });
    expect(server.paths()).toEqual([LOGIN]);
  });

  it("signs in with the right code and keeps the challenge, never the password", async () => {
    let finish: (response: Response) => void = () => undefined;
    const { result, server, queryClient, onSuccess } = renderFlow(
      () => new Promise<Response>((done) => (finish = done)),
      () => challenge("challenge-7"),
    );
    await signInWithPassword(result);
    enter(result, " 123456 ");
    await waitFor(() => expect(mfaStep(result.current).submitting).toBe(true));
    expect(mfaStep(result.current).canSubmit).toBe(false);
    await waitFor(() => expect(server.paths()).toEqual([LOGIN, MFA]));
    expect(await bodyOf(server.requests[1])).toEqual({ challenge: "challenge-7", code: "123456" });
    await act(async () => finish(issuedResponse()));
    await waitFor(() => expect(onSuccess).toHaveBeenCalledTimes(1));
    expect(queryClient.getQueryData(SESSION_KEY)).toMatchObject({ status: "authenticated", account });
  });

  it("shows a wrong code and stays on the step", async () => {
    const { result, onSuccess } = renderFlow(() => errorResponse(401, "mfa_code_invalid"));
    await signInWithPassword(result);
    enter(result, "123456");
    await waitFor(() => expect(mfaStep(result.current).formError).toBe("mfa_code_invalid"));
    expect(mfaStep(result.current).submitting).toBe(false);
    expect(onSuccess).not.toHaveBeenCalled();
    act(() => mfaStep(result.current).setCode("654321"));
    expect(mfaStep(result.current).formError).toBeUndefined();
  });

  it("shows the limit and stays on the step", async () => {
    const { result } = renderFlow(() => errorResponse(429, "rate_limited"));
    await signInWithPassword(result);
    enter(result, "123456");
    await waitFor(() => expect(mfaStep(result.current).formError).toBe("rate_limited"));
  });

  it("stays on the step for an unauthorized code that is not a 401", async () => {
    const { result } = renderFlow(() => errorResponse(403, "unauthorized"));
    await signInWithPassword(result);
    enter(result, "123456");
    await waitFor(() => expect(mfaStep(result.current).formError).toBe("unauthorized"));
  });

  it("posts a recovery code through the switch", async () => {
    const { result, server } = renderFlow(() => issuedResponse());
    await signInWithPassword(result);
    act(() => mfaStep(result.current).setCode("12"));
    act(() => mfaStep(result.current).toggleRecovery());
    expect(mfaStep(result.current)).toMatchObject({ recovery: true, code: "" });
    act(() => mfaStep(result.current).submit());
    expect(mfaStep(result.current).fieldErrors).toEqual({ code: ["required"] });
    enter(result, "abcd-efgh-ijkl");
    await waitFor(() => expect(server.paths()).toEqual([LOGIN, MFA]));
    expect(await bodyOf(server.requests[1])).toEqual({ challenge: "challenge-1", code: "abcd-efgh-ijkl" });
  });

  it("switches back to the TOTP code", async () => {
    const { result } = renderFlow(() => issuedResponse());
    await signInWithPassword(result);
    act(() => mfaStep(result.current).toggleRecovery());
    act(() => mfaStep(result.current).setCode("abc"));
    act(() => mfaStep(result.current).toggleRecovery());
    expect(mfaStep(result.current)).toMatchObject({ recovery: false, code: "" });
  });

  it("returns to the password step with its message when the challenge expired", async () => {
    const logins = [challenge("first"), challenge("second")];
    const { result, server } = renderFlow(
      () => errorResponse(401, "unauthorized"),
      () => logins.shift() ?? challenge(),
    );
    await signInWithPassword(result);
    enter(result, "123456");
    await waitFor(() => expect(result.current.step).toBe("password"));
    const password = passwordStep(result.current);
    expect(password.formError).toBe("unauthorized");
    expect(password.values).toEqual({ email: EMAIL, password: "" });
    expect(password.emailNotVerified).toBe(false);
    act(() => passwordStep(result.current).setEmail(EMAIL));
    expect(passwordStep(result.current).formError).toBeUndefined();
    await signInWithPassword(result);
    expect(mfaStep(result.current).code).toBe("");
    enter(result, "123456");
    await waitFor(() => expect(server.paths()).toEqual([LOGIN, MFA, LOGIN, MFA]));
    expect(await bodyOf(server.requests[3])).toMatchObject({ challenge: "second" });
  });

  it("clears the expired message when the password is edited or the form is sent again", async () => {
    const { result } = renderFlow(() => errorResponse(401, "unauthorized"));
    await signInWithPassword(result);
    enter(result, "123456");
    await waitFor(() => expect(passwordStep(result.current).formError).toBe("unauthorized"));
    act(() => passwordStep(result.current).setPassword(PASSWORD));
    expect(passwordStep(result.current).formError).toBeUndefined();
    await signInWithPassword(result);
    enter(result, "123456");
    await waitFor(() => expect(passwordStep(result.current).formError).toBe("unauthorized"));
    act(() => passwordStep(result.current).submit());
    expect(passwordStep(result.current).formError).toBeUndefined();
  });

  it("keeps a wrong password on the password step", async () => {
    const { result } = renderFlow(() => issuedResponse(), () => errorResponse(401, "unauthorized"));
    act(() => {
      const view = passwordStep(result.current);
      view.setEmail(EMAIL);
      view.setPassword(PASSWORD);
    });
    act(() => passwordStep(result.current).submit());
    await waitFor(() => expect(passwordStep(result.current).formError).toBe("invalid_credentials"));
    expect(passwordStep(result.current).values.password).toBe(PASSWORD);
  });
});
