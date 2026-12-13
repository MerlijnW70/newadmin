import { unwrap } from "@app/api-client";
import { useState } from "react";
import { emailError, useSessionForm, type ErrorCode, type FieldErrors } from "./form";
import { CHALLENGE_EXPIRED, useMfaStep, type MfaFormView } from "./mfa";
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

export type LoginView = ({ step: "password" } & LoginFormView) | ({ step: "mfa" } & MfaFormView);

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

export function useLoginForm(options: { onSuccess?: () => void } = {}): LoginView {
  const client = useApiClient();
  const [challenge, setChallenge] = useState<string | undefined>(undefined);
  const [notice, setNotice] = useState<ErrorCode | undefined>(undefined);
  const form = useSessionForm<LoginField>({
    initial: INITIAL,
    serverFields: SERVER_FIELDS,
    validate,
    send: async (values) => {
      const body = unwrap(await client.POST("/api/v1/auth/login", { body: values }));
      if (!("challenge" in body)) return body;
      form.setField("password", "");
      setChallenge(body.challenge);
      return null;
    },
    onSuccess: options.onSuccess,
  });
  const mfa = useMfaStep(challenge ?? "", {
    onSuccess: options.onSuccess,
    onExpired() {
      setChallenge(undefined);
      mfa.setCode("");
      setNotice(CHALLENGE_EXPIRED);
    },
  });
  if (challenge !== undefined) return { step: "mfa", ...mfa };
  const formError = notice ?? form.formError;
  return {
    step: "password",
    values: form.values,
    fieldErrors: form.fieldErrors,
    formError,
    emailNotVerified: formError === EMAIL_NOT_VERIFIED,
    submitting: form.submitting,
    canSubmit: form.canSubmit,
    setEmail(value) {
      setNotice(undefined);
      form.setField("email", value);
    },
    setPassword(value) {
      setNotice(undefined);
      form.setField("password", value);
    },
    submit() {
      setNotice(undefined);
      form.submit();
    },
  };
}
