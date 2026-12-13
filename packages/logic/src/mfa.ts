import { ApiError, unwrap } from "@app/api-client";
import { useState } from "react";
import { useSessionForm, type ErrorCode, type FieldErrors } from "./form";
import { useApiClient } from "./provider";

type MfaField = "code";

export interface MfaFormView {
  code: string;
  recovery: boolean;
  fieldErrors: FieldErrors<MfaField>;
  formError: ErrorCode | undefined;
  submitting: boolean;
  canSubmit: boolean;
  setCode(value: string): void;
  toggleRecovery(): void;
  submit(): void;
}

export interface MfaStepOptions {
  onSuccess: (() => void) | undefined;
  onExpired(): void;
}

export const CHALLENGE_EXPIRED = "unauthorized";

const UNAUTHORIZED = 401;
const TOTP_PATTERN = /^\d{6}$/;
const INITIAL: Record<MfaField, string> = { code: "" };
const SERVER_FIELDS: ReadonlyMap<string, MfaField> = new Map([["code", "code"]]);

function isExpired(error: Error): boolean {
  return error instanceof ApiError && error.status === UNAUTHORIZED && error.code === CHALLENGE_EXPIRED;
}

function codeError(code: string, recovery: boolean): ErrorCode | undefined {
  if (code === "") return "required";
  return recovery || TOTP_PATTERN.test(code) ? undefined : "mfa_code_invalid";
}

export function useMfaStep(challenge: string, options: MfaStepOptions): MfaFormView {
  const client = useApiClient();
  const [recovery, setRecovery] = useState(false);
  const form = useSessionForm<MfaField>({
    initial: INITIAL,
    serverFields: SERVER_FIELDS,
    validate: (values) => {
      const error = codeError(values.code.trim(), recovery);
      return error === undefined ? {} : { code: [error] };
    },
    send: async (values) =>
      unwrap(await client.POST("/api/v1/auth/login/mfa", { body: { challenge, code: values.code.trim() } })),
    onSuccess: options.onSuccess,
    onError: (error) => {
      if (isExpired(error)) options.onExpired();
    },
  });
  return {
    code: form.values.code,
    recovery,
    fieldErrors: form.fieldErrors,
    formError: form.formError,
    submitting: form.submitting,
    canSubmit: form.canSubmit,
    setCode: (value) => form.setField("code", value),
    toggleRecovery() {
      setRecovery((current) => !current);
      form.setField("code", "");
    },
    submit: form.submit,
  };
}
