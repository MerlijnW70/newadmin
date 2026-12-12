import type { Locale } from "@app/i18n";
import type { LoginFormView, RegisterFormView } from "@app/logic";
import { render } from "@testing-library/react";
import { useState } from "react";
import { vi } from "vitest";
import { LoginForm, RegisterForm } from "../src/index";

export const APP_NAME = "Test App";

export function loginView(overrides: Partial<LoginFormView> = {}): LoginFormView {
  return {
    values: { email: "", password: "" },
    fieldErrors: {},
    formError: undefined,
    submitting: false,
    canSubmit: true,
    setEmail: vi.fn(),
    setPassword: vi.fn(),
    submit: vi.fn(),
    ...overrides,
  };
}

export function registerView(overrides: Partial<RegisterFormView> = {}): RegisterFormView {
  return {
    values: { email: "", password: "", displayName: "", organizationName: "" },
    fieldErrors: {},
    formError: undefined,
    submitting: false,
    canSubmit: true,
    pending: false,
    setEmail: vi.fn(),
    setPassword: vi.fn(),
    setDisplayName: vi.fn(),
    setOrganizationName: vi.fn(),
    submit: vi.fn(),
    ...overrides,
  };
}

export function renderLogin(view: LoginFormView, locale: Locale = "en") {
  const onSwitchToRegister = vi.fn();
  const onForgotPassword = vi.fn();
  const result = render(
    <LoginForm
      view={view}
      locale={locale}
      appName={APP_NAME}
      onSwitchToRegister={onSwitchToRegister}
      onForgotPassword={onForgotPassword}
    />,
  );
  return { ...result, onSwitchToRegister, onForgotPassword };
}

export function renderRegister(view: RegisterFormView, locale: Locale = "en") {
  const onSwitchToLogin = vi.fn();
  const result = render(
    <RegisterForm view={view} locale={locale} appName={APP_NAME} onSwitchToLogin={onSwitchToLogin} />,
  );
  return { ...result, onSwitchToLogin };
}

export function renderControlledLogin(view: LoginFormView) {
  function Controlled() {
    const [values, setValues] = useState(view.values);
    const controlled: LoginFormView = {
      ...view,
      values,
      setEmail: (email) => {
        view.setEmail(email);
        setValues((current) => ({ ...current, email }));
      },
      setPassword: (password) => {
        view.setPassword(password);
        setValues((current) => ({ ...current, password }));
      },
    };
    return <LoginForm view={controlled} locale="en" appName={APP_NAME} onSwitchToRegister={vi.fn()} onForgotPassword={vi.fn()} />;
  }
  return render(<Controlled />);
}

export function inputOf(container: HTMLElement, id: string): HTMLInputElement {
  const input = container.querySelector(`#${id}`);
  if (!(input instanceof HTMLInputElement)) throw new Error(`no input #${id}`);
  return input;
}

export function descriptionOf(input: HTMLElement): string[] {
  const ids = input.getAttribute("aria-describedby")?.split(" ") ?? [];
  return ids.map((id) => document.getElementById(id)?.textContent ?? `missing #${id}`);
}
