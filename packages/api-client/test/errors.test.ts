import { describe, expect, it } from "vitest";
import { ApiError } from "../src/errors";

const validDetail = { code: "forbidden", message: "Not allowed", request_id: "req-1" };
const validField = { field: "email", code: "invalid", message: "Invalid email" };

describe("ApiError.from", () => {
  it("builds an error from a contract ErrorResponse", () => {
    const fields = [validField];
    const error = ApiError.from(403, { error: { ...validDetail, fields } });

    expect(error).toBeInstanceOf(Error);
    expect(error).toBeInstanceOf(ApiError);
    expect(error.name).toBe("ApiError");
    expect(error.message).toBe("Not allowed");
    expect(error.status).toBe(403);
    expect(error.code).toBe("forbidden");
    expect(error.requestId).toBe("req-1");
    expect(error.fields).toEqual(fields);
  });

  it("defaults fields to an empty array", () => {
    expect(ApiError.from(403, { error: validDetail }).fields).toEqual([]);
  });

  it.each([
    [500, "not json"],
    [502, { foo: 1 }],
  ])("falls back to unknown_error for status %i", (status, body) => {
    const error = ApiError.from(status, body);

    expect(error).toBeInstanceOf(ApiError);
    expect(error.status).toBe(status);
    expect(error.code).toBe("unknown_error");
    expect(error.message).toBe(`request failed with status ${status}`);
    expect(error.requestId).toBeUndefined();
    expect(error.fields).toEqual([]);
  });

  it.each([
    ["null", null],
    ["undefined", undefined],
    ["a null error", { error: null }],
    ["a string error", { error: "boom" }],
    ["a numeric code", { error: { ...validDetail, code: 1 } }],
    ["a numeric message", { error: { ...validDetail, message: 1 } }],
    ["a missing request id", { error: { code: "forbidden", message: "Not allowed" } }],
    ["non-array fields", { error: { ...validDetail, fields: "email" } }],
    ["a null field", { error: { ...validDetail, fields: [null] } }],
    ["a field without a name", { error: { ...validDetail, fields: [{ ...validField, field: 1 }] } }],
    ["a field without a code", { error: { ...validDetail, fields: [{ ...validField, code: 1 }] } }],
    ["a field without a message", { error: { ...validDetail, fields: [{ ...validField, message: 1 }] } }],
    ["one invalid field among valid ones", { error: { ...validDetail, fields: [validField, { field: "x" }] } }],
  ])("falls back to unknown_error for %s", (_label, body) => {
    const error = ApiError.from(400, body);

    expect(error.code).toBe("unknown_error");
    expect(error.status).toBe(400);
  });
});
