import type { ResetConfirmView, ResetRequestView } from "@app/logic";
import { act, cleanup, render, screen } from "@testing-library/react";
import { userEvent } from "@testing-library/user-event";
import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { focusFirstInvalid, ResetConfirmForm, ResetRequestForm, TextField, useInvalidFocus } from "../src/index";
import { APP_NAME } from "./helpers";

afterEach(cleanup);

type Errors = Partial<Record<"first" | "second", string[]>>;

function renderHarness(onSubmitErrors: Errors | undefined) {
  const harness: { setErrors: (errors: Errors) => void; submit: () => void } = { setErrors: () => undefined, submit: vi.fn() };
  function Form() {
    const [errors, setErrors] = useState<Errors>({});
    harness.setErrors = setErrors;
    const form = useInvalidFocus(errors, () => {
      harness.submit();
      if (onSubmitErrors !== undefined) setErrors({ ...onSubmitErrors });
    });
    return (
      <form noValidate {...form}>
        <TextField id="first" label="First" type="text" value="" onChange={() => undefined} autoComplete="off" errors={errors.first ?? []} />
        <TextField id="second" label="Second" type="text" value="" onChange={() => undefined} autoComplete="off" errors={errors.second ?? []} />
        <button type="submit">Send</button>
      </form>
    );
  }
  render(<Form />);
  return harness;
}

describe("focusFirstInvalid", () => {
  it("focuses the first invalid field in DOM order and reports whether it found one", () => {
    const { container } = render(
      <form>
        <input aria-label="valid" />
        <input aria-label="later" aria-invalid="false" />
        <input aria-label="second" aria-invalid="true" />
        <input aria-label="third" aria-invalid="true" />
      </form>,
    );
    const form = container.querySelector("form");
    if (form === null) throw new Error("no form");
    expect(focusFirstInvalid(form)).toBe(true);
    expect(document.activeElement).toBe(screen.getByLabelText("second"));
  });

  it("leaves focus alone without an invalid field", () => {
    const { container } = render(
      <form>
        <input aria-label="valid" />
      </form>,
    );
    const form = container.querySelector("form");
    if (form === null) throw new Error("no form");
    expect(focusFirstInvalid(form)).toBe(false);
    expect(document.activeElement).toBe(document.body);
  });
});

describe("useInvalidFocus", () => {
  it("moves focus to the first invalid field after a failed submit", async () => {
    const harness = renderHarness({ second: ["required"], first: ["required"] });
    await userEvent.setup().click(screen.getByRole("button", { name: "Send" }));
    expect(harness.submit).toHaveBeenCalledTimes(1);
    expect(document.activeElement).toBe(screen.getByLabelText("First"));
  });

  it("prevents the native submit", async () => {
    renderHarness({});
    const form = document.querySelector("form");
    const submitted = vi.fn<(event: Event) => void>();
    form?.addEventListener("submit", submitted);
    await userEvent.setup().click(screen.getByRole("button", { name: "Send" }));
    expect(submitted.mock.calls[0]?.[0].defaultPrevented).toBe(true);
  });

  it("focuses server field errors that arrive after the submit", async () => {
    const harness = renderHarness({});
    const send = screen.getByRole("button", { name: "Send" });
    await userEvent.setup().click(send);
    expect(document.activeElement).toBe(send);
    act(() => harness.setErrors({ second: ["taken"] }));
    expect(document.activeElement).toBe(screen.getByLabelText("Second"));
  });

  it("does not move focus for errors without a submit", () => {
    const harness = renderHarness(undefined);
    act(() => harness.setErrors({ first: ["required"] }));
    expect(document.activeElement).toBe(document.body);
  });

  it("moves focus only once per submit", async () => {
    const harness = renderHarness({ first: ["required"] });
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "Send" }));
    expect(document.activeElement).toBe(screen.getByLabelText("First"));
    screen.getByRole<HTMLButtonElement>("button", { name: "Send" }).focus();
    act(() => harness.setErrors({ second: ["required"] }));
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Send" }));
  });

  it("stops waiting for errors once the user edits a field", async () => {
    const harness = renderHarness({});
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "Send" }));
    await user.type(screen.getByLabelText("Second"), "x");
    act(() => harness.setErrors({ first: ["taken"] }));
    expect(document.activeElement).toBe(screen.getByLabelText("Second"));
  });
});

describe("reset forms", () => {
  it("focus the invalid email of the reset request after a failed submit", async () => {
    function Stateful() {
      const [fieldErrors, setFieldErrors] = useState<ResetRequestView["fieldErrors"]>({});
      const view: ResetRequestView = {
        email: "",
        setEmail: vi.fn(),
        fieldErrors,
        formError: undefined,
        sent: false,
        submitting: false,
        submit: () => setFieldErrors({ email: ["required"] }),
      };
      return <ResetRequestForm view={view} locale="en" appName={APP_NAME} onBackToLogin={vi.fn()} />;
    }
    render(<Stateful />);
    await userEvent.setup().click(screen.getByRole("button", { name: "Send reset link" }));
    expect(document.activeElement).toBe(screen.getByLabelText("Email address"));
  });

  it("focus the first invalid password of the reset confirm after a failed submit", async () => {
    function Stateful() {
      const [fieldErrors, setFieldErrors] = useState<ResetConfirmView["fieldErrors"]>({});
      const view: ResetConfirmView = {
        status: "ready",
        values: { password: "", repeat: "" },
        setPassword: vi.fn(),
        setRepeat: vi.fn(),
        fieldErrors,
        formError: undefined,
        submitting: false,
        submit: () => setFieldErrors({ repeat: ["password_mismatch"] }),
        signIn: vi.fn(),
      };
      return <ResetConfirmForm view={view} locale="en" appName={APP_NAME} onRequestNewLink={vi.fn()} />;
    }
    render(<Stateful />);
    await userEvent.setup().click(screen.getByRole("button", { name: "Save new password" }));
    expect(document.activeElement).toBe(screen.getByLabelText("Repeat new password"));
  });
});
