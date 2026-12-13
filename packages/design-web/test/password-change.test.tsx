import { errorMessage, messages, t } from "@app/i18n";
import { PASSWORD_LIMITS, type LogoutView, type PasswordChangeView } from "@app/logic";
import { cleanup, render, screen, within } from "@testing-library/react";
import { userEvent } from "@testing-library/user-event";
import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import formStyles from "../src/auth/Form.module.css";
import { PasswordChangeForm } from "../src/index";
import { APP_NAME, descriptionOf } from "./helpers";

afterEach(cleanup);

function changeView(overrides: Partial<PasswordChangeView> = {}): PasswordChangeView {
  return {
    values: { current: "", password: "", repeat: "" },
    setCurrent: vi.fn(),
    setPassword: vi.fn(),
    setRepeat: vi.fn(),
    fieldErrors: {},
    formError: undefined,
    submitting: false,
    submit: vi.fn(),
    ...overrides,
  };
}

function logoutView(overrides: Partial<LogoutView> = {}): LogoutView {
  return { logout: vi.fn(), loggingOut: false, formError: undefined, ...overrides };
}

function announced(text: string) {
  const region = screen.getByText(text).closest("[aria-live]");
  expect(region?.getAttribute("aria-live")).toBe("polite");
  expect(region?.getAttribute("aria-atomic")).toBe("true");
  return region;
}

function renderFailing(view: PasswordChangeView) {
  function Stateful() {
    const [fieldErrors, setFieldErrors] = useState<PasswordChangeView["fieldErrors"]>({});
    const current: PasswordChangeView = {
      ...view,
      fieldErrors,
      submit: () => {
        view.submit();
        setFieldErrors({ repeat: ["password_mismatch"], password: ["password_length"] });
      },
    };
    return <PasswordChangeForm view={current} logout={logoutView()} locale="en" appName={APP_NAME} />;
  }
  return render(<Stateful />);
}

function renderChange(view: PasswordChangeView, logout: LogoutView = logoutView(), locale: "en" | "nl" = "en") {
  return render(<PasswordChangeForm view={view} logout={logout} locale={locale} appName={APP_NAME} />);
}

describe("PasswordChangeForm", () => {
  it("renders the notice and the labelled password fields in the locale", () => {
    const { container } = renderChange(
      changeView({ values: { current: "a", password: "b", repeat: "c" } }),
      logoutView(),
      "nl",
    );
    expect(screen.getByRole("heading", { level: 1 }).textContent).toBe(messages.nl["password_change.title"]);
    expect(screen.getByText(messages.nl["password_change.required_notice"]).className).toBe(formStyles.text);
    const fields = [
      [messages.nl["password_change.current_label"], "change-current-password", "current-password", "a"],
      [messages.nl["field.new_password"], "change-new-password", "new-password", "b"],
      [messages.nl["field.repeat_password"], "change-repeat-password", "new-password", "c"],
    ] as const;
    for (const [label, id, autocomplete, value] of fields) {
      const input = screen.getByLabelText<HTMLInputElement>(label);
      expect(input.id).toBe(id);
      expect(input.type).toBe("password");
      expect(input.getAttribute("autocomplete")).toBe(autocomplete);
      expect(input.required).toBe(true);
      expect(input.value).toBe(value);
    }
    expect(descriptionOf(screen.getByLabelText(messages.nl["field.new_password"]))).toEqual([
      t("nl", "field.password.hint", PASSWORD_LIMITS),
    ]);
    const forms = container.querySelectorAll("form");
    expect(forms).toHaveLength(2);
    expect(forms[0]?.noValidate).toBe(true);
    expect(forms[0]?.className).toBe(formStyles.form);
    expect(screen.getByRole("button", { name: messages.nl["reset.confirm.submit"] }).getAttribute("type")).toBe("submit");
    expect(screen.getByRole("button", { name: messages.nl["shell.sign_out"] }).getAttribute("type")).toBe("submit");
    expect([...container.querySelectorAll('[aria-live="polite"]')].map((region) => region.textContent)).toEqual(["", ""]);
  });

  it("shows field errors, the mismatch text and the form error", () => {
    renderChange(
      changeView({
        fieldErrors: {
          current: ["current_password_invalid"],
          password: ["password_length"],
          repeat: ["password_mismatch"],
        },
        formError: "rate_limited",
      }),
    );
    const current = screen.getByLabelText(messages.en["password_change.current_label"]);
    expect(current.getAttribute("aria-invalid")).toBe("true");
    expect(descriptionOf(current)).toEqual([messages.en["error.current_password_invalid"]]);
    expect(descriptionOf(screen.getByLabelText(messages.en["field.new_password"]))).toEqual([
      t("en", "field.password.hint", PASSWORD_LIMITS),
      errorMessage("en", "password_length", PASSWORD_LIMITS),
    ]);
    expect(descriptionOf(screen.getByLabelText(messages.en["field.repeat_password"]))).toEqual([
      messages.en["reset.password_mismatch"],
    ]);
    announced(messages.en["error.rate_limited"]);
  });

  it("moves focus to the first invalid field after a failed submit", async () => {
    const view = changeView();
    renderFailing(view);
    await userEvent.setup().click(screen.getByRole("button", { name: messages.en["reset.confirm.submit"] }));
    expect(view.submit).toHaveBeenCalledTimes(1);
    expect(document.activeElement).toBe(screen.getByLabelText(messages.en["field.new_password"]));
  });

  it("types and submits through the view", async () => {
    const view = changeView();
    const logout = logoutView();
    renderChange(view, logout);
    const user = userEvent.setup();
    await user.type(screen.getByLabelText(messages.en["password_change.current_label"]), "a");
    await user.type(screen.getByLabelText(messages.en["field.new_password"]), "b");
    await user.type(screen.getByLabelText(messages.en["field.repeat_password"]), "c");
    expect(view.setCurrent).toHaveBeenCalledExactlyOnceWith("a");
    expect(view.setPassword).toHaveBeenCalledExactlyOnceWith("b");
    expect(view.setRepeat).toHaveBeenCalledExactlyOnceWith("c");
    await user.click(screen.getByRole("button", { name: messages.en["reset.confirm.submit"] }));
    expect(view.submit).toHaveBeenCalledTimes(1);
    expect(logout.logout).not.toHaveBeenCalled();
  });

  it("keeps sign-out available and shows its error", async () => {
    const view = changeView({ submitting: true });
    const logout = logoutView({ formError: "unavailable" });
    const { container } = renderChange(view, logout);
    expect(screen.getByRole("button", { name: messages.en["reset.confirm.submit"] }).getAttribute("aria-busy")).toBe("true");
    const signOut = screen.getByRole("button", { name: messages.en["shell.sign_out"] });
    const signOutForm = container.querySelectorAll("form")[1];
    if (signOutForm === undefined) throw new Error("no sign-out form");
    expect(announced(messages.en["error.unavailable"])?.closest("form")).toBe(signOutForm);
    expect(within(signOutForm).getByText(messages.en["error.unavailable"])).toBeTruthy();
    await userEvent.setup().click(signOut);
    expect(logout.logout).toHaveBeenCalledTimes(1);
    expect(view.submit).not.toHaveBeenCalled();
  });

  it("makes sign-out busy while logging out", () => {
    renderChange(changeView(), logoutView({ loggingOut: true }));
    const signOut = screen.getByRole("button", { name: messages.en["shell.sign_out"] });
    expect(signOut.getAttribute("aria-busy")).toBe("true");
  });
});
