import { ApiError, unwrap } from "@app/api-client";
import { emailError, useSessionForm, type ErrorCode, type FieldErrors } from "./form";
import { useApiClient } from "./provider";

type LoginField = "email" | "password";

export const EMAIL_NOT_VERIFIED = "email_not_verified";

export interface LoginFormView {
  values: { email: string; password: string };
  fieldErrors: FieldErrors<LoginField>;
  formError: ErrorCode | undefined;
  emailNotVerified?: boolean;
  submitting: boolean;
  canSubmit: boolean;
  setEmail(value: string): void;
  setPassword(value: string): void;
  submit(): void;
}

const INITIAL: Record<LoginField, string> = { email: "", password: "" };
const SERVER_FIELDS: ReadonlyMap<string, LoginField> = new Map([
  ["email", "email"],
  ["password", "password"],
]);

function validate(values: Record<LoginField, string>): FieldErrors<LoginField> {
  const errors: FieldErrors<LoginField> = {};
  const email = emailError(values.email);
  if (email !== undefined) errors.email = [email];
  if (values.password === "") errors.password = ["required"];
  return errors;
}

export function useLoginForm(options: { onSuccess?: () => void } = {}): LoginFormView {
  const client = useApiClient();
  const form = useSessionForm<LoginField>({
    initial: INITIAL,
    serverFields: SERVER_FIELDS,
    validate,
    send: async (values) => {
      const body = unwrap(await client.POST("/api/v1/auth/login", { body: values }));
      if ("challenge" in body) throw new ApiError(202, "mfa_required", "A second factor is required", undefined, []);
      return body;
    },
    onSuccess: options.onSuccess,
  });
  return {
    values: form.values,
    fieldErrors: form.fieldErrors,
    formError: form.formError,
    emailNotVerified: form.formError === EMAIL_NOT_VERIFIED,
    submitting: form.submitting,
    canSubmit: form.canSubmit,
    setEmail: (value) => form.setField("email", value),
    setPassword: (value) => form.setField("password", value),
    submit: form.submit,
  };
}
