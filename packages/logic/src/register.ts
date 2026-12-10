import { unwrap } from "@app/api-client";
import { emailError, useSessionForm, type ErrorCode, type FieldErrors } from "./form";
import { useApiClient } from "./provider";

type RegisterField = "email" | "password" | "displayName" | "organizationName";

export interface RegisterFormView {
  values: { email: string; password: string; displayName: string; organizationName: string };
  fieldErrors: FieldErrors<RegisterField>;
  formError: ErrorCode | undefined;
  submitting: boolean;
  canSubmit: boolean;
  setEmail(value: string): void;
  setPassword(value: string): void;
  setDisplayName(value: string): void;
  setOrganizationName(value: string): void;
  submit(): void;
}

const MIN_PASSWORD_CHARS = 12;
const MAX_PASSWORD_CHARS = 128;
const MAX_ORGANIZATION_NAME_CHARS = 120;

const INITIAL: Record<RegisterField, string> = { email: "", password: "", displayName: "", organizationName: "" };
const FIELDS: readonly RegisterField[] = ["email", "password", "displayName", "organizationName"];
const SERVER_FIELDS: ReadonlyMap<string, RegisterField> = new Map([
  ["email", "email"],
  ["password", "password"],
  ["display_name", "displayName"],
  ["organization_name", "organizationName"],
]);

function codePoints(value: string): number {
  return [...value].length;
}

function passwordError(password: string): ErrorCode | undefined {
  if (password === "") return "required";
  const length = codePoints(password);
  return length < MIN_PASSWORD_CHARS || length > MAX_PASSWORD_CHARS ? "invalid_length" : undefined;
}

function organizationNameError(name: string): ErrorCode | undefined {
  if (name === "") return "required";
  return codePoints(name.trim()) > MAX_ORGANIZATION_NAME_CHARS ? "invalid_length" : undefined;
}

function validate(values: Record<RegisterField, string>): FieldErrors<RegisterField> {
  const checks: Record<RegisterField, ErrorCode | undefined> = {
    email: emailError(values.email),
    password: passwordError(values.password),
    displayName: values.displayName === "" ? "required" : undefined,
    organizationName: organizationNameError(values.organizationName),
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
  const form = useSessionForm<RegisterField>({
    initial: INITIAL,
    serverFields: SERVER_FIELDS,
    validate,
    send: async (values) =>
      unwrap(
        await client.POST("/api/v1/auth/register", {
          body: {
            email: values.email,
            password: values.password,
            display_name: values.displayName,
            organization_name: values.organizationName,
          },
        }),
      ),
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
    setEmail: (value) => form.setField("email", value),
    setPassword: (value) => form.setField("password", value),
    setDisplayName: (value) => form.setField("displayName", value),
    setOrganizationName: (value) => form.setField("organizationName", value),
    submit: form.submit,
  };
}
