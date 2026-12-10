import { messages } from "@app/i18n";
import { cleanup, render, screen, within } from "@testing-library/react";
import { userEvent } from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { SignedIn, Splash, type SignedInProps } from "../src/index";
import buttonStyles from "../src/primitives/Button.module.css";
import signedInStyles from "../src/shell/SignedIn.module.css";
import splashStyles from "../src/shell/Splash.module.css";
import { APP_NAME } from "./helpers";

afterEach(cleanup);

function renderSignedIn(overrides: Partial<SignedInProps> = {}) {
  const onLogout = vi.fn();
  const props: SignedInProps = {
    appName: APP_NAME,
    userName: "Owner Name",
    organizationName: "First Org",
    locale: "en",
    onLogout,
    loggingOut: false,
    ...overrides,
  };
  return { ...render(<SignedIn {...props} />), onLogout };
}

describe("SignedIn", () => {
  it("shows the app, organization and user names in the header", () => {
    renderSignedIn();
    const header = screen.getByRole("banner");
    expect(within(header).getByRole("heading", { level: 1 }).textContent).toBe(APP_NAME);
    const terms = within(header).getAllByRole("term").map((term) => term.textContent);
    const values = within(header).getAllByRole("definition").map((value) => value.textContent);
    expect(terms).toEqual([messages.en["shell.organization"], messages.en["shell.user"]]);
    expect(values).toEqual(["First Org", "Owner Name"]);
  });

  it("leaves out the organization when there is none", () => {
    renderSignedIn({ organizationName: undefined });
    const header = screen.getByRole("banner");
    expect(within(header).getAllByRole("term").map((term) => term.textContent)).toEqual([messages.en["shell.user"]]);
    expect(within(header).getAllByRole("definition").map((value) => value.textContent)).toEqual(["Owner Name"]);
  });

  it("shows the localized signed-in placeholder in a width-limited main area", () => {
    renderSignedIn({ locale: "nl" });
    const main = screen.getByRole("main");
    expect(main.className).toBe(signedInStyles.main);
    expect(main.textContent).toBe(messages.nl["shell.signed_in"]);
    expect(screen.getByRole("button").textContent).toBe(messages.nl["shell.sign_out"]);
    expect(screen.getByText(messages.nl["shell.organization"])).toBeTruthy();
    expect(screen.getByText(messages.nl["shell.user"])).toBeTruthy();
  });

  it("calls onLogout once when sign-out is clicked", async () => {
    const { onLogout } = renderSignedIn();
    const button = screen.getByRole("button", { name: messages.en["shell.sign_out"] });
    expect(button.className).toBe(buttonStyles.button);
    expect(button.hasAttribute("disabled")).toBe(false);
    expect(button.hasAttribute("aria-busy")).toBe(false);
    await userEvent.setup().click(button);
    expect(onLogout).toHaveBeenCalledTimes(1);
  });

  it("makes the sign-out button busy and disabled while logging out", async () => {
    const { onLogout } = renderSignedIn({ loggingOut: true });
    const button = screen.getByRole("button", { name: messages.en["shell.sign_out"] });
    expect(button.getAttribute("aria-busy")).toBe("true");
    expect(button.hasAttribute("disabled")).toBe(true);
    await userEvent.setup().click(button);
    expect(onLogout).not.toHaveBeenCalled();
  });
});

describe("Splash", () => {
  it("is a polite status with the label", () => {
    render(<Splash label="Loading now" />);
    const status = screen.getByRole("status");
    expect(status.getAttribute("aria-live")).toBe("polite");
    expect(status.textContent).toBe("Loading now");
    expect(status.className).toBe(splashStyles.splash);
  });
});
