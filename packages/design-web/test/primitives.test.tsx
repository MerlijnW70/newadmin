import { cleanup, render, screen } from "@testing-library/react";
import { userEvent } from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import layoutStyles from "../src/auth/AuthLayout.module.css";
import { AuthLayout, Button, FormError, TextField } from "../src/index";
import buttonStyles from "../src/primitives/Button.module.css";
import errorStyles from "../src/primitives/FormError.module.css";
import fieldStyles from "../src/primitives/TextField.module.css";
import { descriptionOf } from "./helpers";

afterEach(cleanup);

function field(props: Partial<Parameters<typeof TextField>[0]> = {}) {
  const onChange = vi.fn();
  const result = render(
    <TextField id="f" label="Field" type="text" value="v" onChange={onChange} autoComplete="name" {...props} />,
  );
  return { ...result, onChange, input: screen.getByLabelText<HTMLInputElement>("Field") };
}

describe("TextField", () => {
  it("renders a labelled input without description when valid", () => {
    const { input, container } = field();
    expect(container.querySelector("label")?.htmlFor).toBe("f");
    expect(input.id).toBe("f");
    expect(input.type).toBe("text");
    expect(input.value).toBe("v");
    expect(input.getAttribute("autocomplete")).toBe("name");
    expect(input.required).toBe(false);
    expect(input.hasAttribute("aria-invalid")).toBe(false);
    expect(input.hasAttribute("aria-describedby")).toBe(false);
    expect(container.querySelectorAll("p")).toHaveLength(0);
  });

  it("applies its module classes", () => {
    const { input, container } = field({ hint: "Hint", errors: ["Bad"] });
    expect(container.firstElementChild?.className).toBe(fieldStyles.field);
    expect(container.querySelector("label")?.className).toBe(fieldStyles.label);
    expect(input.className).toBe(fieldStyles.input);
    expect(document.getElementById("f-hint")?.className).toBe(fieldStyles.hint);
    expect(document.getElementById("f-error-0")?.className).toBe(fieldStyles.error);
    expect(new Set([fieldStyles.field, fieldStyles.label, fieldStyles.input, fieldStyles.hint, fieldStyles.error]).size).toBe(5);
  });

  it("describes the input with its hint", () => {
    const { input } = field({ hint: "Use a long one", type: "password", required: true });
    expect(input.type).toBe("password");
    expect(input.required).toBe(true);
    expect(input.getAttribute("aria-describedby")).toBe("f-hint");
    expect(descriptionOf(input)).toEqual(["Use a long one"]);
    expect(input.hasAttribute("aria-invalid")).toBe(false);
  });

  it("marks errors invalid and describes them after the hint", () => {
    const { input } = field({ hint: "Hint", errors: ["First", "Second"] });
    expect(input.getAttribute("aria-invalid")).toBe("true");
    expect(input.getAttribute("aria-describedby")).toBe("f-hint f-error-0 f-error-1");
    expect(descriptionOf(input)).toEqual(["Hint", "First", "Second"]);
  });

  it("describes errors without a hint", () => {
    const { input } = field({ errors: ["Only"], type: "email" });
    expect(input.type).toBe("email");
    expect(input.getAttribute("aria-describedby")).toBe("f-error-0");
    expect(descriptionOf(input)).toEqual(["Only"]);
  });

  it("treats an empty error list as valid", () => {
    const { input } = field({ errors: [] });
    expect(input.hasAttribute("aria-invalid")).toBe(false);
    expect(input.hasAttribute("aria-describedby")).toBe(false);
  });

  it("reports the new value on change", async () => {
    const { input, onChange } = field({ value: "" });
    await userEvent.setup().type(input, "x");
    expect(onChange).toHaveBeenCalledExactlyOnceWith("x");
  });
});

describe("Button", () => {
  function button(props: Partial<Parameters<typeof Button>[0]> = {}) {
    render(
      <Button type="submit" disabled={false} busy={false} {...props}>
        Go
      </Button>,
    );
    return screen.getByRole<HTMLButtonElement>("button", { name: "Go" });
  }

  it("renders an enabled button of the given type", () => {
    const element = button({ type: "button" });
    expect(element.type).toBe("button");
    expect(element.disabled).toBe(false);
    expect(element.hasAttribute("aria-busy")).toBe(false);
    expect(element.className).toBe(buttonStyles.button);
  });

  it("disables without busy", () => {
    const element = button({ disabled: true });
    expect(element.type).toBe("submit");
    expect(element.disabled).toBe(true);
    expect(element.hasAttribute("aria-busy")).toBe(false);
  });

  it("is busy and disabled while busy", () => {
    const element = button({ busy: true });
    expect(element.disabled).toBe(true);
    expect(element.getAttribute("aria-busy")).toBe("true");
  });
});

describe("FormError", () => {
  it("renders nothing without a message", () => {
    const { container } = render(<FormError />);
    expect(container.innerHTML).toBe("");
  });

  it("renders an alert with the message", () => {
    render(<FormError message="Failed" />);
    const alert = screen.getByRole("alert");
    expect(alert.textContent).toBe("Failed");
    expect(alert.className).toBe(errorStyles.alert);
  });
});

describe("AuthLayout", () => {
  it("renders the app name, title, content and footer in a card", () => {
    const { container } = render(
      <AuthLayout appName="App" title="Title" footer={<span>Foot</span>}>
        <p>Body</p>
      </AuthLayout>,
    );
    expect(screen.getByRole("heading", { level: 1 }).textContent).toBe("App");
    expect(screen.getByRole("heading", { level: 2 }).textContent).toBe("Title");
    expect(screen.getByRole("main").className).toBe(layoutStyles.page);
    const card = container.querySelector("section");
    expect(card?.className).toBe(layoutStyles.card);
    expect(card?.textContent).toBe("AppTitleBodyFoot");
    expect(container.querySelector("footer")?.className).toBe(layoutStyles.footer);
    expect(container.querySelector("header")?.className).toBe(layoutStyles.header);
    expect(screen.getByRole("heading", { level: 1 }).className).toBe(layoutStyles.appName);
    expect(screen.getByRole("heading", { level: 2 }).className).toBe(layoutStyles.title);
  });

  it("omits the footer when none is given", () => {
    const { container } = render(
      <AuthLayout appName="App" title="Title">
        <p>Body</p>
      </AuthLayout>,
    );
    expect(container.querySelector("footer")).toBeNull();
    expect(container.querySelector("section")?.textContent).toBe("AppTitleBody");
  });
});
