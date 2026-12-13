import { ERROR_CODES, type ErrorCode } from "./generated/error-codes";
import type { components } from "./generated/schema";

type ErrorResponse = components["schemas"]["ErrorResponse"];
type FieldErrorBody = components["schemas"]["FieldErrorBody"];

export const CLIENT_ERROR_CODES = ["client_closed", "unknown_error"] as const;

export type ApiErrorCode = ErrorCode | (typeof CLIENT_ERROR_CODES)[number];

const UNKNOWN_ERROR = "unknown_error";
const KNOWN_CODES: ReadonlySet<string> = new Set([...ERROR_CODES, ...CLIENT_ERROR_CODES]);

export function isApiErrorCode(code: string): code is ApiErrorCode {
  return KNOWN_CODES.has(code);
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null;
}

function isFieldErrorBody(value: unknown): value is FieldErrorBody {
  return (
    isRecord(value) &&
    typeof value["field"] === "string" &&
    typeof value["code"] === "string" &&
    typeof value["message"] === "string"
  );
}

function isErrorResponse(body: unknown): body is ErrorResponse {
  if (!isRecord(body)) return false;
  const detail = body["error"];
  if (!isRecord(detail)) return false;
  const fields = detail["fields"];
  return (
    typeof detail["code"] === "string" &&
    typeof detail["message"] === "string" &&
    typeof detail["request_id"] === "string" &&
    (fields === undefined || (Array.isArray(fields) && fields.every(isFieldErrorBody)))
  );
}

export class ApiError extends Error {
  readonly status: number;
  readonly code: ApiErrorCode;
  readonly requestId: string | undefined;
  readonly fields: FieldErrorBody[];

  constructor(status: number, code: string, message: string, requestId: string | undefined, fields: FieldErrorBody[]) {
    super(message);
    this.name = "ApiError";
    this.status = status;
    this.code = isApiErrorCode(code) ? code : UNKNOWN_ERROR;
    this.requestId = requestId;
    this.fields = fields;
  }

  static from(status: number, body: unknown): ApiError {
    if (!isErrorResponse(body)) {
      return new ApiError(status, UNKNOWN_ERROR, `request failed with status ${status}`, undefined, []);
    }
    const { code, message, request_id, fields = [] } = body.error;
    return new ApiError(status, code, message, request_id, fields);
  }
}

export type ApiResult<Data> = { data: Data; response: Response } | { error: unknown; response: Response };

export function unwrap<Data>(result: ApiResult<Data>): Data {
  if ("data" in result) return result.data;
  throw ApiError.from(result.response.status, result.error);
}
