import { errorMessage, messages, t } from "@app/i18n";
import { PASSWORD_LIMITS, type RegisterFormView } from "@app/logic";
import { cleanup, render, screen } from "@testing-library/react";
import { userEvent } from "@testing-library/user-event";
import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import formStyles from "../src/auth/Form.module.css";
import { RegisterForm } from "../src/index";
import { APP_NAME, descriptionOf, registerView, renderRegister } from "./helpers";

afterEach(cleanup);

function renderFailing(view: RegisterFormView, fieldErrors: RegisterFormView["fieldErrors"]) {
  function Stateful() {
    const [errors, setErrors] = useState<RegisterFormView["fieldErrors"]>({});
    const current: RegisterFormView = {
      ...view,
      fieldErrors: errors,
      submit: () => {
        view.submit();
        setErrors({ ...fieldErrors });
      },
    };
    return <RegisterForm view={current} locale="en" appName={APP_NAME} onSwitchToLogin={vi.fn()} />;
  }
  return render(<Stateful />);
}

const FIELDS = [
  { label: messages.en["field.email"], type: "email", autoComplete: "email" },
  { label: messages.en["field.password"], type: "password", autoComplete: "new-password" },
  { label: messages.en["field.display_name"], type: "text", autoComplete: "name" },
  { label: messages.en["field.organization_name"], type: "text", autoComplete: "organization" },
];

describe("RegisterForm", () => {
  it("renders four labelled inputs with their autocomplete values", () => {
    const { container } = renderRegister(registerView());
    expect(screen.queryByRole("heading", { name: APP_NAME })).toBeNull();
    expect(screen.getByRole("heading", { level: 1 }).textContent).toBe(messages.en["auth.register.title"]);
    expect(container.querySelectorAll("input")).toHaveLength(FIELDS.length);
    for (const field of FIELDS) {
      const input = screen.getByLabelText(field.label);
      expect(input.getAttribute("type")).toBe(field.type);
      expect(input.getAttribute("autocomplete")).toBe(field.autoComplete);
      expect(input.hasAttribute("required")).toBe(true);
      expect(input.hasAttribute("aria-invalid")).toBe(false);
    }
    const form = container.querySelector("form");
    expect(form?.noValidate).toBe(true);
    expect(form?.className).toBe(formStyles.form);
    expect(container.querySelector('[aria-live="polite"]')?.textContent).toBe("");
    const email = screen.getByLabelText(messages.en["field.email"]);
    expect([email.getAttribute("autocapitalize"), email.getAttribute("autocorrect")]).toEqual(["none", "off"]);
    expect(email.getAttribute("spellcheck")).toBe("false");
  });

  it("describes the password with the localized hint", () => {
    renderRegister(registerView(), "nl");
    const password = screen.getByLabelText(messages.nl["field.password"]);
    expect(descriptionOf(password)).toEqual([t("nl", "field.password.hint", PASSWORD_LIMITS)]);
    expect(screen.getByLabelText(messages.nl["field.email"]).hasAttribute("aria-describedby")).toBe(false);
  });

  it("shows the current values of the view", () => {
    renderRegister(
      registerView({
        values: { email: "a@b.test", password: "pw", displayName: "Owner", organizationName: "First" },
      }),
    );
    const values = FIELDS.map((field) => screen.getByLabelText<HTMLInputElement>(field.label).value);
    expect(values).toEqual(["a@b.test", "pw", "Owner", "First"]);
  });

  it("marks a short password invalid and describes it with the localized message", () => {
    renderRegister(registerView({ fieldErrors: { password: ["password_length"] } }));
    const password = screen.getByLabelText("Password");
    expect(password.getAttribute("aria-invalid")).toBe("true");
    expect(descriptionOf(password)).toEqual([
      t("en", "field.password.hint", PASSWORD_LIMITS),
      errorMessage("en", "password_length", PASSWORD_LIMITS),
    ]);
    expect(screen.getByLabelText("Email address").hasAttribute("aria-invalid")).toBe(false);
  });

  it("maps the errors of every field", () => {
    renderRegister(
      registerView({
        fieldErrors: {
          email: ["email_taken"],
          displayName: ["required"],
          organizationName: ["invalid_length"],
        },
      }),
      "nl",
    );
    expect(descriptionOf(screen.getByLabelText(messages.nl["field.email"]))).toEqual([
      messages.nl["error.email_taken"],
    ]);
    expect(descriptionOf(screen.getByLabelText(messages.nl["field.display_name"]))).toEqual([
      messages.nl["error.required"],
    ]);
    expect(descriptionOf(screen.getByLabelText(messages.nl["field.organization_name"]))).toEqual([
      messages.nl["error.invalid_length"],
    ]);
    expect(screen.getByLabelText(messages.nl["field.password"]).hasAttribute("aria-invalid")).toBe(false);
  });

  it("passes typed text to the matching setter", async () => {
    const view = registerView();
    renderRegister(view);
    const user = userEvent.setup();
    await user.type(screen.getByLabelText("Email address"), "a");
    await user.type(screen.getByLabelText("Password"), "b");
    await user.type(screen.getByLabelText("Your name"), "c");
    await user.type(screen.getByLabelText("Organization name"), "d");
    expect(view.setEmail).toHaveBeenCalledExactlyOnceWith("a");
    expect(view.setPassword).toHaveBeenCalledExactlyOnceWith("b");
    expect(view.setDisplayName).toHaveBeenCalledExactlyOnceWith("c");
    expect(view.setOrganizationName).toHaveBeenCalledExactlyOnceWith("d");
  });

  it("submits once on Enter without navigating", async () => {
    const view = registerView();
    const { container } = renderRegister(view);
    const submitted = vi.fn<(event: Event) => void>();
    container.querySelector("form")?.addEventListener("submit", submitted);
    await userEvent.setup().type(screen.getByLabelText("Organization name"), "x{Enter}");
    expect(view.submit).toHaveBeenCalledTimes(1);
    expect(submitted.mock.calls[0]?.[0].defaultPrevented).toBe(true);
  });

  it("keeps the busy submit button focusable while submitting", () => {
    renderRegister(registerView({ submitting: true, canSubmit: false }));
    const submit = screen.getByRole("button", { name: messages.en["auth.register.submit"] });
    expect(submit.getAttribute("type")).toBe("submit");
    expect(submit.hasAttribute("disabled")).toBe(false);
    expect(submit.getAttribute("aria-disabled")).toBe("true");
    expect(submit.getAttribute("aria-busy")).toBe("true");
  });

  it("marks the submit button inactive when the view cannot submit", () => {
    renderRegister(registerView({ canSubmit: false }));
    const submit = screen.getByRole("button", { name: messages.en["auth.register.submit"] });
    expect(submit.hasAttribute("disabled")).toBe(false);
    expect(submit.getAttribute("aria-disabled")).toBe("true");
    expect(submit.hasAttribute("aria-busy")).toBe(false);
  });

  it("enables the submit button when the view can submit", () => {
    renderRegister(registerView());
    const submit = screen.getByRole("button", { name: messages.en["auth.register.submit"] });
    expect(submit.hasAttribute("disabled")).toBe(false);
    expect(submit.hasAttribute("aria-disabled")).toBe(false);
  });

  it("moves focus to the first invalid field in DOM order after a failed submit", async () => {
    const view = registerView();
    renderFailing(view, { organizationName: ["required"], password: ["password_length"] });
    await userEvent.setup().click(screen.getByRole("button", { name: messages.en["auth.register.submit"] }));
    expect(view.submit).toHaveBeenCalledTimes(1);
    expect(document.activeElement).toBe(screen.getByLabelText(messages.en["field.password"]));
  });

  it("announces the localized form error", () => {
    renderRegister(registerView({ formError: "signup_disabled" }), "nl");
    const region = screen.getByText(messages.nl["error.signup_disabled"]).closest("[aria-live]");
    expect(region?.getAttribute("aria-live")).toBe("polite");
    expect(region?.getAttribute("aria-atomic")).toBe("true");
  });

  it("switches to login from a link-style button", async () => {
    const view = registerView();
    const { onSwitchToLogin } = renderRegister(view);
    const button = screen.getByRole("button", { name: messages.en["auth.register.switch_to_login"] });
    expect(button.getAttribute("type")).toBe("button");
    expect(button.className).toBe(formStyles.switch);
    expect(button.closest("footer")).not.toBeNull();
    await userEvent.setup().click(button);
    expect(onSwitchToLogin).toHaveBeenCalledTimes(1);
    expect(view.submit).not.toHaveBeenCalled();
  });

  it("shows the neutral check-your-email state instead of the form when pending", async () => {
    const view = registerView({ pending: true });
    const { container, onSwitchToLogin } = renderRegister(view);
    expect(screen.getByRole("heading", { level: 1 }).textContent).toBe(messages.en["auth.register.pending.title"]);
    const status = screen.getByRole("status");
    expect(status.textContent).toBe(
      "If this address can be used, we've sent you an email. Open it to continue.",
    );
    expect(status.className).toBe(formStyles.text);
    expect(container.querySelector("form")).toBeNull();
    expect(screen.queryByRole("button", { name: messages.en["auth.register.switch_to_login"] })).toBeNull();
    const back = screen.getByRole("button", { name: messages.en["auth.back_to_login"] });
    expect(back.getAttribute("type")).toBe("button");
    expect(back.className).toBe(formStyles.switch);
    expect(back.closest("footer")).not.toBeNull();
    await userEvent.setup().click(back);
    expect(onSwitchToLogin).toHaveBeenCalledTimes(1);
  });

  it("shows the pending state in Dutch", () => {
    renderRegister(registerView({ pending: true }), "nl");
    expect(screen.getByRole("heading", { level: 1 }).textContent).toBe("Controleer je e-mail");
    expect(screen.getByRole("status").textContent).toBe(
      "Als dit adres gebruikt kan worden, hebben we je een e-mail gestuurd. Open die om verder te gaan.",
    );
    expect(screen.getByRole("button", { name: messages.nl["auth.back_to_login"] })).not.toBeNull();
  });
});
