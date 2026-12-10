import type { Client, MethodResponse } from "openapi-fetch";
import { describe, expectTypeOf, it } from "vitest";
import { ApiError, createApiClient, unwrap, type components, type paths } from "../src/index";

type MembersData = MethodResponse<Client<paths>, "get", "/api/v1/members">;

describe("generated types", () => {
  it("types member roles as the contract union", () => {
    expectTypeOf<MembersData["members"][number]["role"]>().toEqualTypeOf<
      "owner" | "admin" | "member" | "bookkeeper" | "readonly"
    >();
  });

  it("types locales as the contract union", () => {
    expectTypeOf<components["schemas"]["Locale"]>().toEqualTypeOf<"nl" | "en">();
    expectTypeOf<components["schemas"]["AccountUser"]["locale"]>().toEqualTypeOf<"nl" | "en">();
    expectTypeOf<components["schemas"]["AccountOrganization"]["default_locale"]>().toEqualTypeOf<"nl" | "en">();
  });

  it("requires every register field", () => {
    type RegisterBody = paths["/api/v1/auth/register"]["post"]["requestBody"]["content"]["application/json"];

    expectTypeOf<RegisterBody>().toEqualTypeOf<{
      email: string;
      password: string;
      display_name: string;
      organization_name: string;
    }>();
  });

  it("rejects unknown paths", () => {
    const client = createApiClient({ baseUrl: "https://api.test" });

    // @ts-expect-error
    void client.GET("/api/v1/unknown");
  });

  it("unwraps to the generated response type", () => {
    const client = createApiClient({ baseUrl: "https://api.test" });
    const loadMembers = async () => unwrap(await client.GET("/api/v1/members"));

    expectTypeOf(loadMembers).returns.resolves.toEqualTypeOf<MembersData>();
  });

  it("types ApiError fields with the contract FieldErrorBody", () => {
    expectTypeOf<ApiError["fields"]>().toEqualTypeOf<components["schemas"]["FieldErrorBody"][]>();
  });
});
