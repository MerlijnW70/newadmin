import { messages } from "@app/i18n";
import type { ResendVerificationView } from "@app/logic";
import { cleanup, render, screen, within } from "@testing-library/react";
import { userEvent } from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { SignedIn, Splash, type SignedInProps } from "../src/index";
import buttonStyles from "../src/primitives/Button.module.css";
import signedInStyles from "../src/shell/SignedIn.module.css";
import splashStyles from "../src/shell/Splash.module.css";
import noticeStyles from "../src/shell/VerifyNotice.module.css";
import { APP_NAME } from "./helpers";

function resendView(): ResendVerificationView {
  return { sent: false, formError: undefined, submitting: false, resend: vi.fn() };
}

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
    logoutError: undefined,
    emailVerified: true,
    resendVerification: resendView(),
    ...overrides,
  };
  return {
    ...render(
      <SignedIn {...props}>
        <p>screen content</p>
      </SignedIn>,
    ),
    onLogout,
  };
}

describe("SignedIn verify notice (R6)", () => {
  it("shows the notice outside the main area only when the email is unverified", () => {
    renderSignedIn({ emailVerified: false, locale: "nl" });
    const notice = screen.getByRole("region", { name: messages.nl["verify.title"] });
    expect(notice.className).toBe(noticeStyles.notice);
    expect(within(notice).getByText(messages.nl["verify.notice"])).toBeTruthy();
    expect(within(notice).getByRole("button").textContent).toBe(messages.nl["verify.notice.resend"]);
    expect(screen.getByRole("main").textContent).toBe("screen content");
    expect(notice.previousElementSibling).toBe(screen.getByRole("banner"));
  });

  it.each([true, undefined])("hides the notice when email_verified is %s", (emailVerified) => {
    renderSignedIn({ emailVerified });
    expect(screen.queryByRole("region")).toBeNull();
    expect(screen.queryByText(messages.en["verify.notice"])).toBeNull();
    expect(screen.getAllByRole("button").map((button) => button.textContent)).toEqual([messages.en["shell.sign_out"]]);
  });

  it("passes the resend view to the notice", async () => {
    const resendVerification = resendView();
    renderSignedIn({ emailVerified: false, resendVerification });
    await userEvent.setup().click(screen.getByRole("button", { name: messages.en["verify.notice.resend"] }));
    expect(resendVerification.resend).toHaveBeenCalledTimes(1);
  });
});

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

  it("renders its children in a width-limited main area", () => {
    renderSignedIn({ locale: "nl" });
    const main = screen.getByRole("main");
    expect(main.className).toBe(signedInStyles.main);
    expect(main.innerHTML).toBe("<p>screen content</p>");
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

  it("keeps the busy sign-out button focusable while logging out", async () => {
    const { onLogout } = renderSignedIn({ loggingOut: true });
    const button = screen.getByRole("button", { name: messages.en["shell.sign_out"] });
    expect(button.getAttribute("aria-busy")).toBe("true");
    expect(button.getAttribute("aria-disabled")).toBe("true");
    expect(button.hasAttribute("disabled")).toBe(false);
    await userEvent.setup().click(button);
    expect(onLogout).not.toHaveBeenCalled();
  });
});

describe("SignedIn sign-out error", () => {
  it("announces a failed sign-out politely in the sign-out form", () => {
    renderSignedIn({ logoutError: "unavailable", locale: "nl" });
    const message = screen.getByText(messages.nl["error.unavailable"]);
    expect(message.closest("[aria-live]")?.getAttribute("aria-live")).toBe("polite");
    expect(message.closest("form")?.className).toBe(signedInStyles.signOut);
  });

  it("shows the generic text for a code without a text", () => {
    renderSignedIn({ logoutError: "no_such_code" });
    const message = screen.getByText(messages.en["error.unknown_error"]);
    expect(message.closest("[aria-live]")?.getAttribute("aria-atomic")).toBe("true");
  });

  it("keeps an empty live region without a sign-out error", () => {
    const { container } = renderSignedIn();
    expect(container.querySelector('[aria-live="polite"]')?.textContent).toBe("");
    expect(screen.queryByRole("alert")).toBeNull();
  });
});

describe("SignedIn without children", () => {
  it("leaves the main area empty", () => {
    render(
      <SignedIn
        appName={APP_NAME}
        userName="Owner Name"
        organizationName={undefined}
        locale="en"
        onLogout={vi.fn()}
        loggingOut={false}
        logoutError={undefined}
        emailVerified
        resendVerification={resendView()}
      />,
    );
    expect(screen.getByRole("main").textContent).toBe("");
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
