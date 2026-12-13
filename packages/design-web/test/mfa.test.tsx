import { messages } from "@app/i18n";
import type { MfaFormView } from "@app/logic";
import { cleanup, render, screen } from "@testing-library/react";
import { userEvent } from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import formStyles from "../src/auth/Form.module.css";
import { MfaForm } from "../src/index";
import { APP_NAME, descriptionOf } from "./helpers";

afterEach(cleanup);

function mfaView(overrides: Partial<MfaFormView> = {}): MfaFormView {
  return {
    code: "",
    recovery: false,
    fieldErrors: {},
    formError: undefined,
    submitting: false,
    canSubmit: true,
    setCode: vi.fn(),
    toggleRecovery: vi.fn(),
    submit: vi.fn(),
    ...overrides,
  };
}

function renderMfa(view: MfaFormView, locale: "en" | "nl" = "en") {
  return render(<MfaForm view={view} locale={locale} appName={APP_NAME} />);
}

describe("MfaForm", () => {
  it("renders the TOTP field with its label, one-time-code and numeric input mode", () => {
    const { container } = renderMfa(mfaView({ code: "123" }), "nl");
    expect(screen.getByRole("heading", { level: 1 }).textContent).toBe(APP_NAME);
    expect(screen.getByRole("heading", { level: 2 }).textContent).toBe(messages.nl["mfa.title"]);
    const code = screen.getByLabelText<HTMLInputElement>(messages.nl["mfa.code_label"]);
    expect(code.id).toBe("mfa-code");
    expect(code.value).toBe("123");
    expect(code.getAttribute("type")).toBe("text");
    expect(code.getAttribute("autocomplete")).toBe("one-time-code");
    expect(code.getAttribute("inputmode")).toBe("numeric");
    expect(code.hasAttribute("required")).toBe(true);
    const form = container.querySelector("form");
    expect(form?.noValidate).toBe(true);
    expect(form?.className).toBe(formStyles.form);
    const toggle = screen.getByRole("button", { name: messages.nl["mfa.use_recovery"] });
    expect(toggle.getAttribute("type")).toBe("button");
    expect(toggle.className).toBe(formStyles.switch);
    const submit = screen.getByRole("button", { name: messages.nl["mfa.submit"] });
    expect(submit.getAttribute("type")).toBe("submit");
    expect(submit.hasAttribute("disabled")).toBe(false);
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("renders the recovery field after the switch", () => {
    renderMfa(mfaView({ recovery: true, code: "abcd" }));
    const recovery = screen.getByLabelText<HTMLInputElement>(messages.en["mfa.recovery_label"]);
    expect(recovery.id).toBe("mfa-recovery");
    expect(recovery.value).toBe("abcd");
    expect(recovery.getAttribute("type")).toBe("text");
    expect(recovery.getAttribute("autocomplete")).toBe("off");
    expect(recovery.hasAttribute("inputmode")).toBe(false);
    expect(recovery.hasAttribute("required")).toBe(true);
    expect(screen.queryByLabelText(messages.en["mfa.code_label"])).toBeNull();
    expect(screen.getByRole("button", { name: messages.en["mfa.code_label"] }).getAttribute("type")).toBe("button");
  });

  it("shows the field error and the form error in the locale", () => {
    renderMfa(mfaView({ fieldErrors: { code: ["mfa_code_invalid"] }, formError: "rate_limited" }), "nl");
    const code = screen.getByLabelText(messages.nl["mfa.code_label"]);
    expect(code.getAttribute("aria-invalid")).toBe("true");
    expect(descriptionOf(code)).toEqual([messages.nl["error.mfa_code_invalid"]]);
    expect(screen.getByRole("alert").textContent).toBe(messages.nl["error.rate_limited"]);
  });

  it("shows the generic text for an unknown code", () => {
    renderMfa(mfaView({ formError: "no_such_code" }));
    expect(screen.getByRole("alert").textContent).toBe(messages.en["error.unknown_error"]);
  });

  it("types, switches and submits through the view", async () => {
    const view = mfaView();
    renderMfa(view);
    const user = userEvent.setup();
    await user.type(screen.getByLabelText(messages.en["mfa.code_label"]), "1");
    expect(view.setCode).toHaveBeenCalledExactlyOnceWith("1");
    await user.click(screen.getByRole("button", { name: messages.en["mfa.use_recovery"] }));
    expect(view.toggleRecovery).toHaveBeenCalledTimes(1);
    expect(view.submit).not.toHaveBeenCalled();
    await user.click(screen.getByRole("button", { name: messages.en["mfa.submit"] }));
    expect(view.submit).toHaveBeenCalledTimes(1);
  });

  it("is busy while submitting and disabled when it cannot submit", () => {
    renderMfa(mfaView({ submitting: true }));
    const busy = screen.getByRole("button", { name: messages.en["mfa.submit"] });
    expect(busy.getAttribute("aria-busy")).toBe("true");
    cleanup();
    renderMfa(mfaView({ canSubmit: false }));
    const blocked = screen.getByRole("button", { name: messages.en["mfa.submit"] });
    expect(blocked.hasAttribute("disabled")).toBe(true);
    expect(blocked.hasAttribute("aria-busy")).toBe(false);
  });
});
