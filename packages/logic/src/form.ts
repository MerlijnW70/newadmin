import { ApiError } from "@app/api-client";
import { useMutation } from "@tanstack/react-query";
import { useState } from "react";
import { useWriteSession, type SessionSource } from "./session";

export type ErrorCode = string;

export type FieldErrors<K extends string> = Partial<Record<K, ErrorCode[]>>;

const FORM_BUCKET = "form";

const UNAUTHORIZED = 401;
const TOO_MANY_REQUESTS = 429;
const FIRST_SERVER_ERROR_STATUS = 500;
const UNAUTHORIZED_CODE = "unauthorized";
const UNKNOWN_ERROR = "unknown_error";
const UNAVAILABLE = "unavailable";
const INVALID_CREDENTIALS = "invalid_credentials";
const NO_FIELDS: ReadonlyMap<string, string> = new Map();

export function fieldErrorsFrom<K extends string>(
  error: unknown,
  fields: ReadonlyMap<string, K>,
): FieldErrors<K | typeof FORM_BUCKET> {
  const errors: FieldErrors<K | typeof FORM_BUCKET> = {};
  if (!(error instanceof ApiError)) return errors;
  for (const { field, code } of error.fields) {
    const key = fields.get(field) ?? FORM_BUCKET;
    errors[key] = [...(errors[key] ?? []), code];
  }
  return errors;
}

export function formErrorFrom(error: unknown, fields: ReadonlyMap<string, string> = NO_FIELDS): ErrorCode | undefined {
  if (!(error instanceof ApiError)) return UNAVAILABLE;
  if (error.status === TOO_MANY_REQUESTS) return "rate_limited";
  if (error.status >= FIRST_SERVER_ERROR_STATUS || error.code === UNKNOWN_ERROR) return UNAVAILABLE;
  if (error.status === UNAUTHORIZED && error.code === UNAUTHORIZED_CODE) return INVALID_CREDENTIALS;
  if (error.fields.length === 0) return error.code;
  return error.fields.find(({ field }) => !fields.has(field))?.code;
}

export function emailError(email: string): ErrorCode | undefined {
  if (email === "") return "required";
  return email.includes("@") ? undefined : "invalid_email";
}

export interface SessionFormOptions<K extends string> {
  initial: Record<K, string>;
  serverFields: ReadonlyMap<string, K>;
  validate(values: Record<K, string>): FieldErrors<K>;
  send(values: Record<K, string>): Promise<SessionSource | null>;
  onSuccess: (() => void) | undefined;
  onError?: (error: Error) => void;
}

export interface SessionForm<K extends string> {
  values: Record<K, string>;
  fieldErrors: FieldErrors<K>;
  formError: ErrorCode | undefined;
  submitting: boolean;
  canSubmit: boolean;
  setField(field: K, value: string): void;
  submit(): void;
}

function withoutField<K extends string>(errors: FieldErrors<K>, field: K): FieldErrors<K> {
  const next = { ...errors };
  delete next[field];
  return next;
}

function knownFieldErrors<K extends string>(errors: FieldErrors<K | typeof FORM_BUCKET>, known: readonly K[]) {
  const result: FieldErrors<K> = {};
  for (const field of known) {
    const codes = errors[field];
    if (codes !== undefined) result[field] = codes;
  }
  return result;
}

export function useSessionForm<K extends string>(options: SessionFormOptions<K>): SessionForm<K> {
  const writeSession = useWriteSession();
  const [values, setValues] = useState(options.initial);
  const [fieldErrors, setFieldErrors] = useState<FieldErrors<K>>({});
  const [formError, setFormError] = useState<ErrorCode | undefined>(undefined);
  const mutation = useMutation({
    mutationFn: options.send,
    onSuccess: (source) => {
      if (source === null) return;
      writeSession(source);
      options.onSuccess?.();
    },
    onError: (error) => {
      const errors = fieldErrorsFrom(error, options.serverFields);
      setFieldErrors(knownFieldErrors(errors, [...options.serverFields.values()]));
      setFormError(formErrorFrom(error, options.serverFields));
      options.onError?.(error);
    },
  });
  const submitting = mutation.isPending;
  return {
    values,
    fieldErrors,
    formError,
    submitting,
    canSubmit: !submitting,
    setField(field, value) {
      setValues((current) => ({ ...current, [field]: value }));
      setFieldErrors((current) => withoutField(current, field));
      setFormError(undefined);
    },
    submit() {
      const errors = options.validate(values);
      setFieldErrors(errors);
      setFormError(undefined);
      if (Object.keys(errors).length > 0) return;
      mutation.mutate(values);
    },
  };
}
