import { ApiError, unwrap, type components } from "@app/api-client";
import { useMutation } from "@tanstack/react-query";
import { useState } from "react";
import { emailError, fieldErrorsFrom, formErrorFrom, type ErrorCode, type FieldErrors } from "./form";
import { useApiClient } from "./provider";
import { repeatError } from "./password_change";
import { passwordError } from "./register";
import { HOME_PATH, isTokenInvalid, type NavigateOptions } from "./verify_email";

type ConfirmField = "password" | "repeat";
type ResetConfirmBody = components["schemas"]["ResetConfirmBody"];

export type ResetConfirmStatus = "ready" | "done" | "invalid";

export interface ResetRequestView {
  email: string;
  setEmail(value: string): void;
  fieldErrors: FieldErrors<"email">;
  formError: ErrorCode | undefined;
  sent: boolean;
  submitting: boolean;
  submit(): void;
}

export interface ResetConfirmView {
  status: ResetConfirmStatus;
  values: Record<ConfirmField, string>;
  setPassword(value: string): void;
  setRepeat(value: string): void;
  fieldErrors: FieldErrors<ConfirmField>;
  formError: ErrorCode | undefined;
  submitting: boolean;
  submit(): void;
  signIn(): void;
}

const NOT_FOUND = 404;
const UNPROCESSABLE = 422;
const EMPTY: Record<ConfirmField, string> = { password: "", repeat: "" };
const SERVER_FIELDS: ReadonlyMap<string, ConfirmField> = new Map([["new_password", "password"]]);

function isUndisclosed(error: Error): boolean {
  return error instanceof ApiError && (error.status === NOT_FOUND || error.status === UNPROCESSABLE);
}

export function usePasswordResetRequest(): ResetRequestView {
  const client = useApiClient();
  const [email, setEmailValue] = useState("");
  const [fieldErrors, setFieldErrors] = useState<FieldErrors<"email">>({});
  const [formError, setFormError] = useState<ErrorCode | undefined>(undefined);
  const [sent, setSent] = useState(false);
  const mutation = useMutation({
    mutationFn: async (value: string) => {
      unwrap(await client.POST("/api/v1/auth/password-reset", { body: { email: value } }));
    },
    onSuccess: () => setSent(true),
    onError: (error) => {
      if (isUndisclosed(error)) setSent(true);
      else setFormError(formErrorFrom(error));
    },
  });
  return {
    email,
    setEmail(value) {
      setEmailValue(value);
      setFieldErrors({});
      setFormError(undefined);
    },
    fieldErrors,
    formError,
    sent,
    submitting: mutation.isPending,
    submit() {
      const code = emailError(email);
      setFieldErrors(code === undefined ? {} : { email: [code] });
      setFormError(undefined);
      if (code === undefined) mutation.mutate(email);
    },
  };
}

function validate(values: Record<ConfirmField, string>): FieldErrors<ConfirmField> {
  const errors: FieldErrors<ConfirmField> = {};
  const password = passwordError(values.password);
  if (password !== undefined) errors.password = [password];
  const repeat = repeatError(values.password, values.repeat);
  if (repeat !== undefined) errors.repeat = [repeat];
  return errors;
}

export function usePasswordResetConfirm(token: string | undefined, options: NavigateOptions): ResetConfirmView {
  const client = useApiClient();
  const [values, setValues] = useState(EMPTY);
  const [fieldErrors, setFieldErrors] = useState<FieldErrors<ConfirmField>>({});
  const [formError, setFormError] = useState<ErrorCode | undefined>(undefined);
  const [outcome, setOutcome] = useState<ResetConfirmStatus>(token === undefined ? "invalid" : "ready");
  const mutation = useMutation({
    mutationFn: async (body: ResetConfirmBody) => {
      unwrap(await client.POST("/api/v1/auth/password-reset/confirm", { body }));
    },
    onSuccess: () => {
      setValues(EMPTY);
      setOutcome("done");
    },
    onError: (error) => {
      if (isTokenInvalid(error)) {
        setOutcome("invalid");
        return;
      }
      const errors = fieldErrorsFrom(error, SERVER_FIELDS);
      setFieldErrors(errors.password === undefined ? {} : { password: errors.password });
      setFormError(formErrorFrom(error, SERVER_FIELDS));
    },
  });
  function setField(field: ConfirmField, value: string) {
    setValues((current) => ({ ...current, [field]: value }));
    setFieldErrors((current) => {
      const next = { ...current };
      delete next[field];
      return next;
    });
    setFormError(undefined);
  }
  return {
    status: outcome,
    values,
    setPassword: (value) => setField("password", value),
    setRepeat: (value) => setField("repeat", value),
    fieldErrors,
    formError,
    submitting: mutation.isPending,
    submit() {
      const errors = validate(values);
      setFieldErrors(errors);
      setFormError(undefined);
      if (Object.keys(errors).length > 0) {
        setValues((current) => ({ ...current, repeat: "" }));
        return;
      }
      if (token === undefined) return;
      mutation.mutate({ token, new_password: values.password });
    },
    signIn: () => options.navigate(HOME_PATH),
  };
}
