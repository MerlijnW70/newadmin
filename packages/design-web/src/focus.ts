import { useEffect, useRef, type ChangeEvent, type FormEvent, type RefObject } from "react";

const INVALID_FIELD = '[aria-invalid="true"]';

export interface InvalidFocusForm {
  ref: RefObject<HTMLFormElement | null>;
  onSubmit(event: FormEvent<HTMLFormElement>): void;
  onChange(event: ChangeEvent<HTMLFormElement>): void;
}

export function focusFirstInvalid(form: HTMLFormElement): boolean {
  const field = form.querySelector<HTMLElement>(INVALID_FIELD);
  field?.focus();
  return field !== null;
}

export function useInvalidFocus(fieldErrors: object, submit: () => void): InvalidFocusForm {
  const ref = useRef<HTMLFormElement>(null);
  const armed = useRef(false);
  useEffect(() => {
    if (armed.current && ref.current !== null && focusFirstInvalid(ref.current)) armed.current = false;
  }, [fieldErrors]);
  return {
    ref,
    onSubmit(event) {
      event.preventDefault();
      armed.current = true;
      submit();
    },
    onChange() {
      armed.current = false;
    },
  };
}
