import { errorMessage, LOCALES, messages, t, type Locale } from "@app/i18n";
import {
  PASSWORD_LIMITS,
  type ResendVerificationView,
  type ResetConfirmView,
  type ResetRequestView,
  type VerifyEmailView,
} from "@app/logic";
import { cleanup, render, screen } from "@testing-library/react";
import { userEvent } from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import formStyles from "../src/auth/Form.module.css";
import { ResetConfirmForm, ResetRequestForm, VerifyEmailResult, VerifyNotice } from "../src/index";
import noticeStyles from "../src/shell/VerifyNotice.module.css";
import { APP_NAME, descriptionOf } from "./helpers";

afterEach(cleanup);

function requestView(overrides: Partial<ResetRequestView> = {}): ResetRequestView {
  return {
    email: "",
    setEmail: vi.fn(),
    fieldErrors: {},
    formError: undefined,
    sent: false,
    submitting: false,
    submit: vi.fn(),
    ...overrides,
  };
}

function confirmView(overrides: Partial<ResetConfirmView> = {}): ResetConfirmView {
  return {
    status: "ready",
    values: { password: "", repeat: "" },
    setPassword: vi.fn(),
    setRepeat: vi.fn(),
    fieldErrors: {},
    formError: undefined,
    submitting: false,
    submit: vi.fn(),
    signIn: vi.fn(),
    ...overrides,
  };
}

function resendView(overrides: Partial<ResendVerificationView> = {}): ResendVerificationView {
  return { sent: false, formError: undefined, submitting: false, resend: vi.fn(), ...overrides };
}

function renderRequest(view: ResetRequestView, locale: Locale = "en") {
  const onBackToLogin = vi.fn();
  render(<ResetRequestForm view={view} locale={locale} appName={APP_NAME} onBackToLogin={onBackToLogin} />);
  return { onBackToLogin };
}

function renderConfirm(view: ResetConfirmView, locale: Locale = "en") {
  const onRequestNewLink = vi.fn();
  render(<ResetConfirmForm view={view} locale={locale} appName={APP_NAME} onRequestNewLink={onRequestNewLink} />);
  return { onRequestNewLink };
}

function title(): string | null {
  expect(screen.queryByRole("heading", { name: APP_NAME })).toBeNull();
  return screen.getByRole("heading", { level: 1 }).textContent;
}

function announced(text: string) {
  const message = screen.getByText(text);
  const region = message.closest("[aria-live]");
  expect(region?.getAttribute("aria-live")).toBe("polite");
  expect(region?.getAttribute("aria-atomic")).toBe("true");
}

function silent() {
  expect(document.querySelector('[aria-live="polite"]')?.textContent).toBe("");
}

describe("ResetRequestForm (R4)", () => {
  it.each(LOCALES)("shows the email form in %s", async (locale) => {
    const view = requestView({ email: "owner@example.com" });
    renderRequest(view, locale);
    expect(title()).toBe(messages[locale]["reset.request.title"]);
    const email = screen.getByLabelText<HTMLInputElement>(messages[locale]["field.email"]);
    expect(email.value).toBe("owner@example.com");
    expect(email.getAttribute("type")).toBe("email");
    expect(email.getAttribute("autocomplete")).toBe("email");
    const submit = screen.getByRole("button", { name: messages[locale]["reset.request.submit"] });
    expect(submit.hasAttribute("disabled")).toBe(false);
    expect(screen.getByRole("button", { name: messages[locale]["auth.back_to_login"] }).className).toBe(
      formStyles.switch,
    );
    silent();
    await userEvent.setup().click(submit);
    expect(view.submit).toHaveBeenCalledTimes(1);
  });

  it.each(LOCALES)("shows the same sent state in %s", (locale) => {
    renderRequest(requestView({ sent: true }), locale);
    const status = screen.getByRole("status");
    expect(status.textContent).toBe(messages[locale]["reset.request.sent"]);
    expect(status.className).toBe(formStyles.text);
    expect(screen.queryByRole("textbox")).toBeNull();
    expect(screen.getByRole("button").textContent).toBe(messages[locale]["auth.back_to_login"]);
  });

  it("passes typed text, shows field and form errors and goes back to sign in", async () => {
    const view = requestView({ fieldErrors: { email: ["invalid_email"] }, formError: "unavailable" });
    const { onBackToLogin } = renderRequest(view, "nl");
    const email = screen.getByLabelText(messages.nl["field.email"]);
    expect(descriptionOf(email)).toEqual([messages.nl["error.invalid_email"]]);
    announced(messages.nl["error.unavailable"]);
    const user = userEvent.setup();
    await user.type(email, "a");
    expect(view.setEmail).toHaveBeenCalledWith("a");
    await user.click(screen.getByRole("button", { name: messages.nl["auth.back_to_login"] }));
    expect(onBackToLogin).toHaveBeenCalledTimes(1);
    expect(view.submit).not.toHaveBeenCalled();
  });

  it("keeps the busy submit button focusable while submitting", () => {
    renderRequest(requestView({ submitting: true }));
    const submit = screen.getByRole("button", { name: messages.en["reset.request.submit"] });
    expect(submit.hasAttribute("disabled")).toBe(false);
    expect(submit.getAttribute("aria-disabled")).toBe("true");
    expect(submit.getAttribute("aria-busy")).toBe("true");
  });
});

describe("ResetConfirmForm (R5)", () => {
  it.each(LOCALES)("shows the two password fields in %s", async (locale) => {
    const view = confirmView({ values: { password: "first", repeat: "second" } });
    renderConfirm(view, locale);
    expect(title()).toBe(messages[locale]["reset.confirm.title"]);
    const password = screen.getByLabelText<HTMLInputElement>(messages[locale]["field.new_password"]);
    const repeat = screen.getByLabelText<HTMLInputElement>(messages[locale]["field.repeat_password"]);
    expect([password.value, repeat.value]).toEqual(["first", "second"]);
    for (const input of [password, repeat]) {
      expect(input.getAttribute("type")).toBe("password");
      expect(input.getAttribute("autocomplete")).toBe("new-password");
    }
    expect(descriptionOf(password)).toEqual([t(locale, "field.password.hint", PASSWORD_LIMITS)]);
    expect(descriptionOf(password).join()).not.toContain("{");
    const submit = screen.getByRole("button", { name: messages[locale]["reset.confirm.submit"] });
    expect(submit.hasAttribute("disabled")).toBe(false);
    await userEvent.setup().click(submit);
    expect(view.submit).toHaveBeenCalledTimes(1);
  });

  it.each(LOCALES)("describes the client and server errors in %s", (locale) => {
    const fieldErrors = { password: ["password_length"], repeat: ["password_mismatch", "required"] };
    renderConfirm(confirmView({ fieldErrors, formError: "rate_limited" }), locale);
    const password = screen.getByLabelText(messages[locale]["field.new_password"]);
    const repeat = screen.getByLabelText(messages[locale]["field.repeat_password"]);
    expect(descriptionOf(password)).toEqual([
      t(locale, "field.password.hint", PASSWORD_LIMITS),
      errorMessage(locale, "password_length", PASSWORD_LIMITS),
    ]);
    expect(descriptionOf(repeat)).toEqual([
      messages[locale]["reset.password_mismatch"],
      messages[locale]["error.required"],
    ]);
    announced(messages[locale]["error.rate_limited"]);
  });

  it("passes typed text to the view", async () => {
    const view = confirmView();
    renderConfirm(view);
    const user = userEvent.setup();
    await user.type(screen.getByLabelText(messages.en["field.new_password"]), "a");
    await user.type(screen.getByLabelText(messages.en["field.repeat_password"]), "b");
    expect(view.setPassword).toHaveBeenCalledExactlyOnceWith("a");
    expect(view.setRepeat).toHaveBeenCalledExactlyOnceWith("b");
  });

  it("keeps the busy submit button focusable while submitting", () => {
    renderConfirm(confirmView({ submitting: true }));
    const submit = screen.getByRole("button", { name: messages.en["reset.confirm.submit"] });
    expect(submit.hasAttribute("disabled")).toBe(false);
    expect(submit.getAttribute("aria-disabled")).toBe("true");
    expect(submit.getAttribute("aria-busy")).toBe("true");
  });

  it.each(LOCALES)("shows the done state with a sign-in button in %s", async (locale) => {
    const view = confirmView({ status: "done" });
    const { onRequestNewLink } = renderConfirm(view, locale);
    const status = screen.getByRole("status");
    expect(status.textContent).toBe(messages[locale]["reset.confirm.done"]);
    expect(status.className).toBe(formStyles.text);
    expect(screen.queryByLabelText(messages[locale]["field.new_password"])).toBeNull();
    await userEvent.setup().click(screen.getByRole("button", { name: messages[locale]["auth.login.submit"] }));
    expect(view.signIn).toHaveBeenCalledTimes(1);
    expect(onRequestNewLink).not.toHaveBeenCalled();
    expect(view.submit).not.toHaveBeenCalled();
  });

  it.each(LOCALES)("shows the invalid state with a request-new-link button in %s", async (locale) => {
    const view = confirmView({ status: "invalid" });
    const { onRequestNewLink } = renderConfirm(view, locale);
    expect(title()).toBe(messages[locale]["reset.confirm.title"]);
    const alert = screen.getByRole("alert");
    expect(alert.textContent).toBe(messages[locale]["reset.confirm.invalid"]);
    expect(alert.className).toBe(formStyles.text);
    const button = screen.getByRole("button", { name: messages[locale]["reset.request_new_link"] });
    expect(button.hasAttribute("disabled")).toBe(false);
    expect(button.hasAttribute("aria-busy")).toBe(false);
    await userEvent.setup().click(button);
    expect(onRequestNewLink).toHaveBeenCalledTimes(1);
    expect(view.signIn).not.toHaveBeenCalled();
  });
});

describe("VerifyEmailResult (R3)", () => {
  const cases = [
    ["verifying", "verify.verifying", "status"],
    ["verified", "verify.verified", "status"],
    ["invalid", "verify.invalid", "alert"],
    ["error", "error.unavailable", "alert"],
  ] as const;

  it.each(LOCALES.flatMap((locale) => cases.map((entry) => [locale, ...entry] as const)))(
    "shows %s %s",
    (locale, status, key, role) => {
      const view: VerifyEmailView = { status, continueToApp: vi.fn() };
      render(<VerifyEmailResult view={view} locale={locale} appName={APP_NAME} />);
        expect(title()).toBe(messages[locale]["verify.title"]);
      const text = screen.getByRole(role);
      expect(text.textContent).toBe(messages[locale][key]);
      expect(text.className).toBe(formStyles.text);
      expect(screen.getByRole("button").textContent).toBe(messages[locale]["verify.continue"]);
    },
  );

  it("continues through the view and is busy while verifying", async () => {
    const view: VerifyEmailView = { status: "verified", continueToApp: vi.fn() };
    render(<VerifyEmailResult view={view} locale="en" appName={APP_NAME} />);
    const button = screen.getByRole("button", { name: messages.en["verify.continue"] });
    expect(button.hasAttribute("aria-busy")).toBe(false);
    await userEvent.setup().click(button);
    expect(view.continueToApp).toHaveBeenCalledTimes(1);
    cleanup();
    render(<VerifyEmailResult view={{ ...view, status: "verifying" }} locale="en" appName={APP_NAME} />);
    const busy = screen.getByRole("button", { name: messages.en["verify.continue"] });
    expect(busy.getAttribute("aria-busy")).toBe("true");
    expect(busy.getAttribute("aria-disabled")).toBe("true");
    expect(busy.hasAttribute("disabled")).toBe(false);
  });
});

describe("VerifyNotice (R6)", () => {
  it.each(LOCALES)("shows the notice and the resend button in %s", async (locale) => {
    const view = resendView();
    render(<VerifyNotice view={view} locale={locale} />);
    const notice = screen.getByRole("region", { name: messages[locale]["verify.title"] });
    expect(notice.className).toBe(noticeStyles.notice);
    expect(screen.getByText(messages[locale]["verify.notice"]).className).toBe(noticeStyles.text);
    expect(screen.queryByRole("status")).toBeNull();
    silent();
    const button = screen.getByRole("button", { name: messages[locale]["verify.notice.resend"] });
    expect(button.hasAttribute("disabled")).toBe(false);
    expect(button.hasAttribute("aria-disabled")).toBe(false);
    expect(button.closest("form")?.className).toBe(noticeStyles.form);
    await userEvent.setup().click(button);
    expect(view.resend).toHaveBeenCalledTimes(1);
  });

  it.each(LOCALES)("shows the sent state with a focusable inactive button in %s", async (locale) => {
    const view = resendView({ sent: true });
    render(<VerifyNotice view={view} locale={locale} />);
    const status = screen.getByRole("status");
    expect(status.textContent).toBe(messages[locale]["verify.notice.sent"]);
    expect(status.className).toBe(noticeStyles.text);
    const button = screen.getByRole("button", { name: messages[locale]["verify.notice.resend"] });
    expect(button.hasAttribute("disabled")).toBe(false);
    expect(button.getAttribute("aria-disabled")).toBe("true");
    expect(button.hasAttribute("aria-busy")).toBe(false);
    const user = userEvent.setup();
    await user.click(button);
    expect(button).toBe(document.activeElement);
    await user.keyboard("{Enter}");
    expect(view.resend).not.toHaveBeenCalled();
  });

  it.each(LOCALES)("shows the form error in %s", (locale) => {
    render(<VerifyNotice view={resendView({ formError: "rate_limited" })} locale={locale} />);
    announced(messages[locale]["error.rate_limited"]);
  });

  it("keeps the busy button focusable while submitting", () => {
    render(<VerifyNotice view={resendView({ submitting: true })} locale="en" />);
    const button = screen.getByRole("button", { name: messages.en["verify.notice.resend"] });
    expect(button.hasAttribute("disabled")).toBe(false);
    expect(button.getAttribute("aria-disabled")).toBe("true");
    expect(button.getAttribute("aria-busy")).toBe("true");
  });
});
