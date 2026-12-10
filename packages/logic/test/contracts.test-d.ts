import type { components } from "@app/api-client";
import { describe, expectTypeOf, it } from "vitest";
import type { ErrorCode, FieldErrors, LoginFormView, RegisterFormView, SessionState } from "../src/index";

describe("view contracts", () => {
  it("limits login field errors to email and password", () => {
    expectTypeOf<keyof LoginFormView["fieldErrors"]>().toEqualTypeOf<"email" | "password">();
    expectTypeOf<LoginFormView["fieldErrors"]>().toEqualTypeOf<FieldErrors<"email" | "password">>();
    expectTypeOf<FieldErrors<"email">>().toEqualTypeOf<{ email?: ErrorCode[] }>();
    expectTypeOf<ErrorCode>().toEqualTypeOf<string>();
  });

  it("limits register field errors to its four fields", () => {
    expectTypeOf<keyof RegisterFormView["fieldErrors"]>().toEqualTypeOf<
      "email" | "password" | "displayName" | "organizationName"
    >();
  });

  it("exposes the account of an authenticated session", () => {
    type Authenticated = Extract<SessionState, { status: "authenticated" }>;
    expectTypeOf<Authenticated["account"]["user"]["email"]>().toEqualTypeOf<string>();
    expectTypeOf<Authenticated["account"]>().toEqualTypeOf<components["schemas"]["Account"]>();
    expectTypeOf<Authenticated["account"]["organizations"][number]["role"]>().toEqualTypeOf<
      "owner" | "admin" | "member" | "bookkeeper" | "readonly"
    >();
  });

  it("only accepts strings in setters", () => {
    const view = {} as LoginFormView;
    expectTypeOf(view.setEmail).parameter(0).toEqualTypeOf<string>();
    // @ts-expect-error
    view.setEmail(1);
  });
});
