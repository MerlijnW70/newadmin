import { LOCALES, messages, type Locale } from "@app/i18n";
import type { ConsentView } from "@app/logic";
import { cleanup, render, screen, within } from "@testing-library/react";
import { userEvent } from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import styles from "../src/consent/ConsentForm.module.css";
import { ConsentForm } from "../src/index";
import buttonStyles from "../src/primitives/Button.module.css";
import { APP_NAME, descriptionOf } from "./helpers";

afterEach(cleanup);

function consentView(overrides: Partial<ConsentView> = {}): ConsentView {
  return {
    status: "ready",
    clientName: "Example Agent",
    redirectHost: "client.example.com",
    scopes: ["tools:read", "tools:propose"],
    organizations: [
      { id: "o1", name: "First Org", role: "owner", tools: ["list_clients", "propose_invoice"] },
      { id: "o2", name: "Second Org", role: "member", tools: [] },
    ],
    selectedOrganizationId: "o1",
    selectOrganization: vi.fn(),
    needsPassword: false,
    password: "",
    setPassword: vi.fn(),
    formError: undefined,
    submitting: false,
    approve: vi.fn(),
    deny: vi.fn(),
    ...overrides,
  };
}

function renderConsent(view: ConsentView, locale: Locale = "en") {
  return render(<ConsentForm view={view} locale={locale} appName={APP_NAME} />);
}

function announced(text: string): HTMLElement {
  const message = screen.getByText(text);
  const region = message.closest("[aria-live]");
  expect(region?.getAttribute("aria-live")).toBe("polite");
  expect(region?.getAttribute("aria-atomic")).toBe("true");
  return message;
}

function button(locale: Locale, key: "consent.approve" | "consent.deny"): HTMLElement {
  return screen.getByRole("button", { name: messages[locale][key] });
}

describe("ConsentForm states", () => {
  it("shows the splash while loading", () => {
    for (const locale of LOCALES) {
      renderConsent(consentView({ status: "loading" }), locale);
      expect(screen.getByRole("status").textContent).toBe(messages[locale]["shell.loading"]);
      expect(screen.queryByRole("button")).toBeNull();
      cleanup();
    }
  });

  it("shows only the expired texts without buttons", () => {
    for (const locale of LOCALES) {
      renderConsent(consentView({ status: "expired" }), locale);
      expect(screen.queryByRole("heading", { name: APP_NAME })).toBeNull();
      expect(screen.getByRole("heading", { level: 1 }).textContent).toBe(messages[locale]["consent.expired"]);
      expect(screen.getByText(messages[locale]["consent.expired_hint"]).className).toBe(styles.text);
      expect(screen.queryByRole("button")).toBeNull();
      expect(screen.queryByText("Example Agent")).toBeNull();
      cleanup();
    }
  });

  it("shows the redirecting text when done", () => {
    for (const locale of LOCALES) {
      renderConsent(consentView({ status: "done" }), locale);
      expect(screen.getByRole("heading", { level: 1 }).textContent).toBe(messages[locale]["consent.title"]);
      expect(screen.getByRole("status").textContent).toBe(messages[locale]["consent.redirecting"]);
      expect(screen.queryByRole("button")).toBeNull();
      cleanup();
    }
  });

  it("shows the localized error without buttons", () => {
    for (const locale of LOCALES) {
      renderConsent(consentView({ status: "error", formError: "oauth_unavailable" }), locale);
      expect(screen.getByRole("heading", { level: 1 }).textContent).toBe(messages[locale]["consent.title"]);
      announced(messages[locale]["error.oauth_unavailable"]);
      expect(screen.queryByRole("button")).toBeNull();
      cleanup();
    }
  });

  it("keeps the live region empty for an error without a code", () => {
    const { container } = renderConsent(consentView({ status: "error" }));
    expect(container.querySelector('[aria-live="polite"]')?.textContent).toBe("");
  });
});

describe("ConsentForm ready", () => {
  it("shows the request, scopes, organization choice, tools and buttons in the locale", () => {
    for (const locale of LOCALES) {
      const { container } = renderConsent(consentView(), locale);
      const text = messages[locale];
      expect(screen.getByRole("heading", { level: 1 }).textContent).toBe(text["consent.title"]);
      expect([...container.querySelectorAll("dt")].map((term) => term.textContent)).toEqual([
        text["consent.client"],
        text["consent.redirect_host"],
      ]);
      expect([...container.querySelectorAll("dd")].map((value) => value.textContent)).toEqual([
        "Example Agent",
        "client.example.com",
      ]);
      const scopes = screen.getAllByRole("listitem").slice(0, 2);
      expect(scopes.map((item) => item.textContent)).toEqual([
        text["consent.scope.tools_read"],
        text["consent.scope.tools_propose"],
      ]);
      const select = screen.getByLabelText<HTMLSelectElement>(text["consent.organization"]);
      expect(select.tagName).toBe("SELECT");
      expect(select.className).toBe(styles.select);
      expect(select.value).toBe("o1");
      expect([...select.options].map((option) => [option.value, option.textContent])).toEqual([
        ["o1", "First Org"],
        ["o2", "Second Org"],
      ]);
      expect(screen.getByText(text["consent.tools"])).toBeTruthy();
      expect([...container.querySelectorAll("code")].map((code) => code.textContent)).toEqual([
        "list_clients",
        "propose_invoice",
      ]);
      expect(container.querySelector("code")?.className).toBe(styles.code);
      expect(button(locale, "consent.approve").hasAttribute("disabled")).toBe(false);
      expect(button(locale, "consent.deny").hasAttribute("disabled")).toBe(false);
      expect(button(locale, "consent.approve").className).toBe(buttonStyles.button);
      expect(button(locale, "consent.deny").className).toBe(`${buttonStyles.button} ${buttonStyles.secondary}`);
      expect(screen.queryByLabelText(text["field.password"])).toBeNull();
      expect(container.querySelector('[aria-live="polite"]')?.textContent).toBe("");
      cleanup();
    }
  });

  it("renders the client name as text", () => {
    const { container } = renderConsent(consentView({ clientName: "<b>x</b>" }));
    expect(screen.getByText("<b>x</b>").tagName).toBe("DD");
    expect(container.querySelector("b")).toBeNull();
  });

  it("shows the tools of the selected organization or the no-tools text", () => {
    for (const locale of LOCALES) {
      const { container } = renderConsent(consentView({ selectedOrganizationId: "o2" }), locale);
      expect(screen.getByLabelText<HTMLSelectElement>(messages[locale]["consent.organization"]).value).toBe("o2");
      expect(container.querySelector("code")).toBeNull();
      expect(screen.getByText(messages[locale]["consent.no_tools"])).toBeTruthy();
      cleanup();
    }
  });

  it("passes a new organization choice to the view", async () => {
    const view = consentView();
    renderConsent(view);
    await userEvent.setup().selectOptions(screen.getByLabelText("Organization"), "o2");
    expect(view.selectOrganization).toHaveBeenCalledExactlyOnceWith("o2");
  });

  it("shows a single organization as text without a select", () => {
    const only = { id: "o1", name: "First Org", role: "owner" as const, tools: ["list_clients"] };
    const { container } = renderConsent(consentView({ organizations: [only] }), "nl");
    expect(container.querySelector("select")).toBeNull();
    expect(screen.getByText(messages.nl["consent.organization"]).tagName).toBe("P");
    expect(screen.getByText("First Org").className).toBe(styles.text);
    expect(container.querySelector("code")?.textContent).toBe("list_clients");
  });

  it("disables approve and explains when there are no organizations (E3)", () => {
    for (const locale of LOCALES) {
      const view = consentView({ organizations: [], selectedOrganizationId: undefined });
      const { container } = renderConsent(view, locale);
      expect(screen.getByText(messages[locale]["consent.no_organization"])).toBeTruthy();
      expect(container.querySelector("select")).toBeNull();
      expect(screen.queryByText(messages[locale]["consent.tools"])).toBeNull();
      expect(button(locale, "consent.approve").hasAttribute("disabled")).toBe(true);
      expect(button(locale, "consent.deny").hasAttribute("disabled")).toBe(false);
      cleanup();
    }
  });

  it("keeps both busy buttons focusable but inactive while submitting", async () => {
    const view = consentView({ submitting: true });
    renderConsent(view);
    for (const key of ["consent.approve", "consent.deny"] as const) {
      expect(button("en", key).hasAttribute("disabled")).toBe(false);
      expect(button("en", key).getAttribute("aria-disabled")).toBe("true");
      expect(button("en", key).getAttribute("aria-busy")).toBe("true");
    }
    const user = userEvent.setup();
    await user.click(button("en", "consent.approve"));
    await user.click(button("en", "consent.deny"));
    expect(view.approve).not.toHaveBeenCalled();
    expect(view.deny).not.toHaveBeenCalled();
  });

  it("moves focus to the password field when re-authentication is asked", () => {
    const view = consentView();
    const { rerender } = renderConsent(view);
    expect(document.activeElement).toBe(document.body);
    rerender(<ConsentForm view={{ ...view, needsPassword: true }} locale="en" appName={APP_NAME} />);
    expect(document.activeElement).toBe(screen.getByLabelText("Password"));
    button("en", "consent.deny").focus();
    rerender(<ConsentForm view={{ ...view, needsPassword: true, password: "x" }} locale="en" appName={APP_NAME} />);
    expect(document.activeElement).toBe(button("en", "consent.deny"));
  });

  it("sends approve and deny to the view without navigating", async () => {
    const view = consentView();
    renderConsent(view);
    const before = window.location.href;
    const user = userEvent.setup();
    await user.click(button("en", "consent.approve"));
    expect(view.approve).toHaveBeenCalledTimes(1);
    expect(view.deny).not.toHaveBeenCalled();
    await user.click(button("en", "consent.deny"));
    expect(view.deny).toHaveBeenCalledTimes(1);
    expect(view.approve).toHaveBeenCalledTimes(1);
    expect(window.location.href).toBe(before);
  });

  it("asks for the password with the reauth hint", async () => {
    for (const locale of LOCALES) {
      renderConsent(consentView({ needsPassword: true, password: "typed" }), locale);
      const password = screen.getByLabelText<HTMLInputElement>(messages[locale]["field.password"]);
      expect(password.type).toBe("password");
      expect(password.value).toBe("typed");
      expect(password.getAttribute("autocomplete")).toBe("current-password");
      expect(password.hasAttribute("required")).toBe(true);
      expect(descriptionOf(password)).toEqual([messages[locale]["consent.reauth_hint"]]);
      cleanup();
    }
    const view = consentView({ needsPassword: true });
    renderConsent(view);
    await userEvent.setup().type(screen.getByLabelText("Password"), "x{Enter}");
    expect(view.setPassword).toHaveBeenCalledExactlyOnceWith("x");
    expect(view.approve).toHaveBeenCalledTimes(1);
  });

  it("shows the form error in the locale", () => {
    for (const locale of LOCALES) {
      renderConsent(consentView({ formError: "current_password_invalid" }), locale);
      const message = announced(messages[locale]["error.current_password_invalid"]);
      expect(within(message.closest("form") ?? message).getByRole("button").textContent).toBe(
        messages[locale]["consent.approve"],
      );
      cleanup();
    }
  });
});
