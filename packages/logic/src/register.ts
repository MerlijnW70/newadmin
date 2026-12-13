import { unwrap } from "@app/api-client";
import { useState } from "react";
import { emailError, useSessionForm, type ErrorCode, type FieldErrors } from "./form";
import { DISPLAY_NAME_LIMITS, ORGANIZATION_NAME_LIMITS, passwordError, withinLimits, type LengthLimits } from "./limits";
import { useApiClient } from "./provider";

type RegisterField = "email" | "password" | "displayName" | "organizationName";

export interface RegisterFormView {
  values: { email: string; password: string; displayName: string; organizationName: string };
  fieldErrors: FieldErrors<RegisterField>;
  formError: ErrorCode | undefined;
  submitting: boolean;
  canSubmit: boolean;
  pending: boolean;
  setEmail(value: string): void;
  setPassword(value: string): void;
  setDisplayName(value: string): void;
  setOrganizationName(value: string): void;
  submit(): void;
}

export { passwordError } from "./limits";

const ACCEPTED = 202;
const EMPTY_BODY = "register_response_without_body";

const INITIAL: Record<RegisterField, string> = { email: "", password: "", displayName: "", organizationName: "" };
const FIELDS: readonly RegisterField[] = ["email", "password", "displayName", "organizationName"];
const SERVER_FIELDS: ReadonlyMap<string, RegisterField> = new Map([
  ["email", "email"],
  ["password", "password"],
  ["display_name", "displayName"],
  ["organization_name", "organizationName"],
]);

function nameError(name: string, limits: LengthLimits): ErrorCode | undefined {
  if (name === "") return "required";
  return withinLimits(name.trim(), limits) ? undefined : "invalid_length";
}

function validate(values: Record<RegisterField, string>): FieldErrors<RegisterField> {
  const checks: Record<RegisterField, ErrorCode | undefined> = {
    email: emailError(values.email),
    password: passwordError(values.password),
    displayName: nameError(values.displayName, DISPLAY_NAME_LIMITS),
    organizationName: nameError(values.organizationName, ORGANIZATION_NAME_LIMITS),
  };
  const errors: FieldErrors<RegisterField> = {};
  for (const field of FIELDS) {
    const code = checks[field];
    if (code !== undefined) errors[field] = [code];
  }
  return errors;
}

export function useRegisterForm(options: { onSuccess?: () => void } = {}): RegisterFormView {
  const client = useApiClient();
  const [pending, setPending] = useState(false);
  const form = useSessionForm<RegisterField>({
    initial: INITIAL,
    serverFields: SERVER_FIELDS,
    validate,
    send: async (values) => {
      const result = await client.POST("/api/v1/auth/register", {
        body: {
          email: values.email,
          password: values.password,
          display_name: values.displayName,
          organization_name: values.organizationName,
        },
      });
      if (result.response.status === ACCEPTED) {
        setPending(true);
        return null;
      }
      const body = unwrap(result);
      if (body === undefined) throw new Error(EMPTY_BODY);
      return body;
    },
    onSuccess: options.onSuccess,
  });
  return {
    values: {
      email: form.values.email,
      password: form.values.password,
      displayName: form.values.displayName,
      organizationName: form.values.organizationName,
    },
    fieldErrors: form.fieldErrors,
    formError: form.formError,
    submitting: form.submitting,
    canSubmit: form.canSubmit,
    pending,
    setEmail: (value) => form.setField("email", value),
    setPassword: (value) => form.setField("password", value),
    setDisplayName: (value) => form.setField("displayName", value),
    setOrganizationName: (value) => form.setField("organizationName", value),
    submit: form.submit,
  };
}
