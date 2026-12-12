import { messages } from "@app/i18n";
import { cleanup, screen } from "@testing-library/react";
import { userEvent } from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import formStyles from "../src/auth/Form.module.css";
import { APP_NAME, descriptionOf, loginView, renderControlledLogin, renderLogin } from "./helpers";

afterEach(cleanup);

describe("LoginForm", () => {
  it("renders the layout, labelled fields and actions in the locale", () => {
    const { container } = renderLogin(loginView(), "nl");
    expect(screen.getByRole("heading", { level: 1 }).textContent).toBe(APP_NAME);
    expect(screen.getByRole("heading", { level: 2 }).textContent).toBe(messages.nl["auth.login.title"]);
    const email = screen.getByLabelText(messages.nl["field.email"]);
    const password = screen.getByLabelText(messages.nl["field.password"]);
    expect(email.getAttribute("type")).toBe("email");
    expect(email.getAttribute("autocomplete")).toBe("email");
    expect(email.hasAttribute("required")).toBe(true);
    expect(password.getAttribute("type")).toBe("password");
    expect(password.getAttribute("autocomplete")).toBe("current-password");
    expect(password.hasAttribute("required")).toBe(true);
    const submit = screen.getByRole("button", { name: messages.nl["auth.login.submit"] });
    expect(submit.getAttribute("type")).toBe("submit");
    expect(submit.hasAttribute("disabled")).toBe(false);
    expect(submit.hasAttribute("aria-busy")).toBe(false);
    const form = container.querySelector("form");
    expect(form?.noValidate).toBe(true);
    expect(form?.className).toBe(formStyles.form);
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("shows the current values of the view", () => {
    renderLogin(loginView({ values: { email: "owner@example.test", password: "secret" } }));
    expect(screen.getByLabelText<HTMLInputElement>("Email address").value).toBe("owner@example.test");
    expect(screen.getByLabelText<HTMLInputElement>("Password").value).toBe("secret");
  });

  it("marks an invalid email and describes it with the localized message", () => {
    renderLogin(loginView({ fieldErrors: { email: ["invalid_email"] } }));
    const email = screen.getByLabelText("Email address");
    const password = screen.getByLabelText("Password");
    expect(email.getAttribute("aria-invalid")).toBe("true");
    expect(descriptionOf(email)).toEqual([messages.en["error.invalid_email"]]);
    expect(password.hasAttribute("aria-invalid")).toBe(false);
    expect(password.hasAttribute("aria-describedby")).toBe(false);
  });

  it("describes password errors with localized messages", () => {
    renderLogin(loginView({ fieldErrors: { password: ["required"] } }), "nl");
    const password = screen.getByLabelText(messages.nl["field.password"]);
    expect(password.getAttribute("aria-invalid")).toBe("true");
    expect(descriptionOf(password)).toEqual([messages.nl["error.required"]]);
    expect(screen.getByLabelText(messages.nl["field.email"]).hasAttribute("aria-invalid")).toBe(false);
  });

  it("passes typed text to the view", async () => {
    const view = loginView();
    renderControlledLogin(view);
    const user = userEvent.setup();
    await user.type(screen.getByLabelText("Email address"), "owner@example.test");
    expect(view.setEmail).toHaveBeenLastCalledWith("owner@example.test");
    await user.type(screen.getByLabelText("Password"), "secret");
    expect(view.setPassword).toHaveBeenLastCalledWith("secret");
    expect(view.setEmail).toHaveBeenCalledTimes("owner@example.test".length);
  });

  it("submits once on Enter without navigating", async () => {
    const view = loginView();
    const { container } = renderLogin(view);
    const submitted = vi.fn<(event: Event) => void>();
    container.querySelector("form")?.addEventListener("submit", submitted);
    const before = window.location.href;
    const user = userEvent.setup();
    await user.type(screen.getByLabelText("Password"), "x{Enter}");
    expect(view.submit).toHaveBeenCalledTimes(1);
    expect(submitted).toHaveBeenCalledTimes(1);
    expect(submitted.mock.calls[0]?.[0].defaultPrevented).toBe(true);
    expect(window.location.href).toBe(before);
  });

  it("disables the busy submit button while submitting", () => {
    renderLogin(loginView({ submitting: true, canSubmit: false }));
    const submit = screen.getByRole("button", { name: "Sign in" });
    expect(submit.hasAttribute("disabled")).toBe(true);
    expect(submit.getAttribute("aria-busy")).toBe("true");
  });

  it("disables the submit button when the view cannot submit", () => {
    renderLogin(loginView({ canSubmit: false }));
    const submit = screen.getByRole("button", { name: "Sign in" });
    expect(submit.hasAttribute("disabled")).toBe(true);
    expect(submit.hasAttribute("aria-busy")).toBe(false);
  });

  it("marks the button busy from submitting alone", () => {
    renderLogin(loginView({ submitting: true }));
    const submit = screen.getByRole("button", { name: "Sign in" });
    expect(submit.hasAttribute("disabled")).toBe(true);
    expect(submit.getAttribute("aria-busy")).toBe("true");
  });

  it("announces the localized form error in both locales", () => {
    renderLogin(loginView({ formError: "rate_limited" }), "nl");
    expect(screen.getByRole("alert").textContent).toBe(messages.nl["error.rate_limited"]);
    cleanup();
    renderLogin(loginView({ formError: "rate_limited" }), "en");
    expect(screen.getByRole("alert").textContent).toBe(messages.en["error.rate_limited"]);
  });

  it("announces unknown form errors with the fallback text", () => {
    renderLogin(loginView({ formError: "teapot" }));
    expect(screen.getByRole("alert").textContent).toBe(messages.en["error.unknown_error"]);
  });

  it("switches to register from a link-style button", async () => {
    const view = loginView();
    const { onSwitchToRegister } = renderLogin(view);
    const button = screen.getByRole("button", { name: messages.en["auth.login.switch_to_register"] });
    expect(button.getAttribute("type")).toBe("button");
    expect(button.className).toBe(formStyles.switch);
    expect(button.closest("footer")).not.toBeNull();
    await userEvent.setup().click(button);
    expect(onSwitchToRegister).toHaveBeenCalledTimes(1);
    expect(view.submit).not.toHaveBeenCalled();
  });

  it("opens the reset request from a forgot-password link button inside the form (R4)", async () => {
    const view = loginView();
    const { onForgotPassword, onSwitchToRegister, container } = renderLogin(view, "nl");
    const button = screen.getByRole("button", { name: messages.nl["auth.login.forgot_password"] });
    expect(button.getAttribute("type")).toBe("button");
    expect(button.className).toBe(formStyles.switch);
    expect(button.closest("form")).toBe(container.querySelector("form"));
    await userEvent.setup().click(button);
    expect(onForgotPassword).toHaveBeenCalledTimes(1);
    expect(onSwitchToRegister).not.toHaveBeenCalled();
    expect(view.submit).not.toHaveBeenCalled();
  });

  it("shows the forgot-password link in English", () => {
    renderLogin(loginView());
    expect(screen.getByRole("button", { name: messages.en["auth.login.forgot_password"] })).toBeTruthy();
  });
});
