import { unwrap, type components } from "@app/api-client";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { fieldErrorsFrom, formErrorFrom, type ErrorCode, type FieldErrors } from "./form";
import { useApiClient } from "./provider";
import { passwordError } from "./register";
import { SESSION_KEY } from "./session";

type ChangeField = "current" | "password" | "repeat";
type PasswordBody = components["schemas"]["PasswordBody"];

export interface PasswordChangeView {
  values: Record<ChangeField, string>;
  setCurrent(value: string): void;
  setPassword(value: string): void;
  setRepeat(value: string): void;
  fieldErrors: FieldErrors<ChangeField>;
  formError: ErrorCode | undefined;
  submitting: boolean;
  submit(): void;
}

const PASSWORD_MISMATCH = "password_mismatch";

const EMPTY: Record<ChangeField, string> = { current: "", password: "", repeat: "" };
const SERVER_FIELDS: ReadonlyMap<string, ChangeField> = new Map([
  ["current_password", "current"],
  ["new_password", "password"],
]);

export function repeatError(password: string, repeat: string): ErrorCode | undefined {
  if (repeat === "") return "required";
  return repeat === password ? undefined : PASSWORD_MISMATCH;
}

function validate(values: Record<ChangeField, string>): FieldErrors<ChangeField> {
  const errors: FieldErrors<ChangeField> = {};
  if (values.current === "") errors.current = ["required"];
  const password = passwordError(values.password);
  if (password !== undefined) errors.password = [password];
  const repeat = repeatError(values.password, values.repeat);
  if (repeat !== undefined) errors.repeat = [repeat];
  return errors;
}

function knownErrors(errors: FieldErrors<ChangeField | "form">): FieldErrors<ChangeField> {
  const known: FieldErrors<ChangeField> = {};
  if (errors.current !== undefined) known.current = errors.current;
  if (errors.password !== undefined) known.password = errors.password;
  return known;
}

export function usePasswordChange(): PasswordChangeView {
  const client = useApiClient();
  const queryClient = useQueryClient();
  const [values, setValues] = useState(EMPTY);
  const [fieldErrors, setFieldErrors] = useState<FieldErrors<ChangeField>>({});
  const [formError, setFormError] = useState<ErrorCode | undefined>(undefined);
  const mutation = useMutation({
    mutationFn: async (body: PasswordBody) => {
      unwrap(await client.PUT("/api/v1/account/password", { body }));
    },
    onSuccess: async () => {
      setValues(EMPTY);
      await queryClient.invalidateQueries({ queryKey: SESSION_KEY });
    },
    onError: (error) => {
      setFieldErrors(knownErrors(fieldErrorsFrom(error, SERVER_FIELDS)));
      setFormError(formErrorFrom(error, SERVER_FIELDS));
    },
  });
  function setField(field: ChangeField, value: string) {
    setValues((current) => ({ ...current, [field]: value }));
    setFieldErrors((current) => {
      const next = { ...current };
      delete next[field];
      return next;
    });
    setFormError(undefined);
  }
  return {
    values,
    setCurrent: (value) => setField("current", value),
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
      mutation.mutate({ current_password: values.current, new_password: values.password });
    },
  };
}
