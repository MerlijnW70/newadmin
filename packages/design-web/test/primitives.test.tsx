import { cleanup, render, screen } from "@testing-library/react";
import { readFileSync } from "node:fs";
import { join } from "node:path";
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

  it("turns off capitalisation, correction and spell checking for email only", () => {
    const { input } = field({ type: "email" });
    expect(input.getAttribute("autocapitalize")).toBe("none");
    expect(input.getAttribute("autocorrect")).toBe("off");
    expect(input.getAttribute("spellcheck")).toBe("false");
    cleanup();
    for (const type of ["text", "password"] as const) {
      const other = field({ type }).input;
      expect(other.hasAttribute("autocapitalize")).toBe(false);
      expect(other.hasAttribute("autocorrect")).toBe(false);
      expect(other.hasAttribute("spellcheck")).toBe(false);
      cleanup();
    }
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

  function submitted(props: Partial<Parameters<typeof Button>[0]>) {
    const onSubmit = vi.fn((event: { preventDefault(): void }) => event.preventDefault());
    render(
      <form onSubmit={onSubmit}>
        <Button type="submit" disabled={false} busy={false} {...props}>
          Go
        </Button>
      </form>,
    );
    return { onSubmit, element: screen.getByRole<HTMLButtonElement>("button", { name: "Go" }) };
  }

  it("renders an enabled primary button of the given type", () => {
    const element = button({ type: "button" });
    expect(element.type).toBe("button");
    expect(element.disabled).toBe(false);
    expect(element.hasAttribute("aria-busy")).toBe(false);
    expect(element.hasAttribute("aria-disabled")).toBe(false);
    expect(element.className).toBe(buttonStyles.button);
    cleanup();
    expect(button({ variant: "primary" }).className).toBe(buttonStyles.button);
  });

  it("adds the secondary class for the secondary variant", () => {
    const element = button({ variant: "secondary" });
    expect(element.className).toBe(`${buttonStyles.button} ${buttonStyles.secondary}`);
    expect(buttonStyles.secondary).not.toBe(buttonStyles.button);
  });

  it("disables natively only for its disabled prop", () => {
    const element = button({ disabled: true });
    expect(element.type).toBe("submit");
    expect(element.disabled).toBe(true);
    expect(element.hasAttribute("aria-busy")).toBe(false);
    expect(element.hasAttribute("aria-disabled")).toBe(false);
  });

  it("stays focusable and ignores activation while busy", async () => {
    const { onSubmit, element } = submitted({ busy: true });
    expect(element.disabled).toBe(false);
    expect(element.getAttribute("aria-busy")).toBe("true");
    expect(element.getAttribute("aria-disabled")).toBe("true");
    const user = userEvent.setup();
    await user.click(element);
    expect(document.activeElement).toBe(element);
    await user.keyboard("{Enter}");
    await user.keyboard(" ");
    expect(onSubmit).not.toHaveBeenCalled();
  });

  it("stays focusable and ignores activation while inactive, without being busy", async () => {
    const { onSubmit, element } = submitted({ inactive: true });
    expect(element.disabled).toBe(false);
    expect(element.hasAttribute("aria-busy")).toBe(false);
    expect(element.getAttribute("aria-disabled")).toBe("true");
    await userEvent.setup().click(element);
    expect(document.activeElement).toBe(element);
    expect(onSubmit).not.toHaveBeenCalled();
  });

  it("submits when neither busy nor inactive", async () => {
    const { onSubmit, element } = submitted({ inactive: false });
    await userEvent.setup().click(element);
    expect(onSubmit).toHaveBeenCalledTimes(1);
  });
});

describe("FormError", () => {
  it("renders an empty polite live region without a message", () => {
    const { container } = render(<FormError />);
    const region = container.firstElementChild;
    expect(region?.tagName).toBe("DIV");
    expect(region?.className).toBe(errorStyles.region);
    expect(region?.getAttribute("aria-live")).toBe("polite");
    expect(region?.getAttribute("aria-atomic")).toBe("true");
    expect(region?.childElementCount).toBe(0);
    expect(region?.textContent).toBe("");
    expect(container.childElementCount).toBe(1);
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("takes the empty region out of the flex flow only while empty", () => {
    const css = readFileSync(join(import.meta.dirname, "..", "src", "primitives", "FormError.module.css"), "utf8");
    expect(css).toContain(".region:empty {\n  position: absolute;\n}");
    expect(errorStyles.region).not.toBe(errorStyles.alert);
  });

  it("renders the message inside the polite live region", () => {
    const { container } = render(<FormError message="Failed" />);
    const message = screen.getByText("Failed");
    expect(message.className).toBe(errorStyles.alert);
    expect(message.parentElement).toBe(container.firstElementChild);
    expect(message.parentElement?.className).toBe(errorStyles.region);
    expect(message.parentElement?.getAttribute("aria-live")).toBe("polite");
    expect(message.parentElement?.getAttribute("aria-atomic")).toBe("true");
    expect(screen.queryByRole("alert")).toBeNull();
  });
});

describe("AuthLayout", () => {
  it("renders the app name, title, content and footer in a card", () => {
    const { container } = render(
      <AuthLayout appName="App" title="Title" footer={<span>Foot</span>}>
        <p>Body</p>
      </AuthLayout>,
    );
    expect(screen.getAllByRole("heading").map((heading) => heading.textContent)).toEqual(["Title"]);
    expect(screen.getByRole("heading", { level: 1 }).textContent).toBe("Title");
    expect(screen.getByText("App").tagName).toBe("P");
    expect(screen.getByRole("main").className).toBe(layoutStyles.page);
    const card = container.querySelector("section");
    expect(card?.className).toBe(layoutStyles.card);
    expect(card?.textContent).toBe("AppTitleBodyFoot");
    expect(container.querySelector("footer")?.className).toBe(layoutStyles.footer);
    expect(container.querySelector("header")?.className).toBe(layoutStyles.header);
    expect(screen.getByText("App").className).toBe(layoutStyles.appName);
    expect(screen.getByRole("heading", { level: 1 }).className).toBe(layoutStyles.title);
  });

  it("sets the document title to the screen title and the app name", () => {
    document.title = "before";
    const { rerender } = render(
      <AuthLayout appName="App" title="Title">
        <p>Body</p>
      </AuthLayout>,
    );
    expect(document.title).toBe("Title · App");
    rerender(
      <AuthLayout appName="Other" title="Title">
        <p>Body</p>
      </AuthLayout>,
    );
    expect(document.title).toBe("Title · Other");
    rerender(
      <AuthLayout appName="Other" title="Next">
        <p>Body</p>
      </AuthLayout>,
    );
    expect(document.title).toBe("Next · Other");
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
