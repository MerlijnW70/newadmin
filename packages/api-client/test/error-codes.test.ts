import { readFile } from "node:fs/promises";
import { describe, expect, expectTypeOf, it } from "vitest";
import { renderErrorCodes, scannedCodes } from "../scripts/error-codes.mjs";
import { ApiError, CLIENT_ERROR_CODES, ERROR_CODES, isApiErrorCode, type ApiErrorCode, type ErrorCode } from "../src/index";

const CHECKED_IN = new URL("../src/generated/error-codes.ts", import.meta.url);

describe("generated error codes", () => {
  it("matches a fresh scan of the backend sources byte for byte", async () => {
    const checkedIn = await readFile(CHECKED_IN, "utf8");
    expect(checkedIn, "run pnpm --filter @app/api-client generate").toBe(renderErrorCodes());
  });

  it("lists the scanned codes sorted and without duplicates", () => {
    const codes = scannedCodes();
    expect(codes).toEqual([...new Set(codes)].sort());
    expect([...ERROR_CODES]).toEqual(codes);
    expect(codes).toContain("invalid_body");
    expect(codes).toContain("invalid_value");
    expect(codes).toContain("invalid_parameter");
    expect(codes).toContain("validation_failed");
  });

  it("renders one quoted code per line and the union type", () => {
    expect(renderErrorCodes(["a_code", "b_code"])).toBe(
      'export const ERROR_CODES = [\n  "a_code",\n  "b_code",\n] as const;\n\nexport type ErrorCode = (typeof ERROR_CODES)[number];\n',
    );
  });
});

describe("typed api error codes", () => {
  it("keeps backend and client codes and narrows any other string", () => {
    expect(new ApiError(400, "invalid_body", "m", "rid", []).code).toBe("invalid_body");
    expect(new ApiError(499, "client_closed", "m", "rid", []).code).toBe("client_closed");
    expect(new ApiError(400, "made_up_code", "m", "rid", []).code).toBe("unknown_error");
    expect(ApiError.from(400, { error: { code: "made_up_code", message: "m", request_id: "rid" } }).code).toBe("unknown_error");
    expect(isApiErrorCode("unknown_error")).toBe(true);
    expect(isApiErrorCode("made_up_code")).toBe(false);
    expect([...CLIENT_ERROR_CODES]).toEqual(["client_closed", "unknown_error"]);
  });

  it("types the code as a backend or client code", () => {
    expectTypeOf<ApiError["code"]>().toEqualTypeOf<ApiErrorCode>();
    expectTypeOf<ApiErrorCode>().toEqualTypeOf<ErrorCode | "client_closed" | "unknown_error">();
    expectTypeOf<"invalid_body">().toExtend<ErrorCode>();
    expectTypeOf<"made_up_code">().not.toExtend<ErrorCode>();
  });
});
