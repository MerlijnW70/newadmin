import { cleanup, render, screen } from "@testing-library/react";
import { userEvent } from "@testing-library/user-event";
import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { DecimalInput } from "../src/index";

afterEach(cleanup);

interface HarnessProps {
  initial: string;
  report(text: string): void;
  onFocus?(): void;
  onBlur?(): void;
}

function Harness({ initial, report, onFocus, onBlur }: HarnessProps) {
  const [draft, setDraft] = useState(initial);
  return (
    <>
      <DecimalInput
        id="amount"
        className="amount"
        aria-label="Amount"
        aria-invalid={true}
        aria-describedby="amount-error"
        placeholder="Price"
        value={draft}
        onFocus={onFocus}
        onBlur={onBlur}
        onChange={(text) => {
          report(text);
          setDraft(text);
        }}
      />
      <output aria-label="Draft">{draft}</output>
      <button type="button">Elsewhere</button>
    </>
  );
}

function setup(initial: string, extra: Partial<HarnessProps> = {}) {
  const user = userEvent.setup();
  const report = vi.fn();
  render(<Harness initial={initial} report={report} {...extra} />);
  const input = screen.getByRole("textbox", { name: "Amount" }) as HTMLInputElement;
  const draft = () => screen.getByRole("status", { name: "Draft" }).textContent;
  const leave = () => user.click(screen.getByRole("button", { name: "Elsewhere" }));
  return { user, report, input, draft, leave };
}

describe("DecimalInput", () => {
  it("renders a decimal text input with the given label, id and invalid props", () => {
    const { input } = setup("12.50");
    expect(input.type).toBe("text");
    expect(input.inputMode).toBe("decimal");
    expect(input.id).toBe("amount");
    expect(input.className).toBe("amount");
    expect(input.placeholder).toBe("Price");
    expect(input.getAttribute("aria-invalid")).toBe("true");
    expect(input.getAttribute("aria-describedby")).toBe("amount-error");
    expect(input.value).toBe("12.50");
  });

  it("E1: clears a zero on focus, shows and reports what is typed and keeps it on blur", async () => {
    const { user, report, input, draft, leave } = setup("0");
    await user.click(input);
    expect(input.value).toBe("");
    expect(draft()).toBe("0");
    expect(report).not.toHaveBeenCalled();
    await user.type(input, "95");
    expect(input.value).toBe("95");
    expect(report.mock.calls).toEqual([["9"], ["95"]]);
    await leave();
    expect(input.value).toBe("95");
    expect(draft()).toBe("95");
    expect(report).toHaveBeenCalledTimes(2);
  });

  it("E2: restores the zero text when left without typing", async () => {
    const { user, report, input, draft, leave } = setup("0.00");
    await user.click(input);
    expect(input.value).toBe("");
    await leave();
    expect(input.value).toBe("0.00");
    expect(draft()).toBe("0.00");
    expect(report).not.toHaveBeenCalled();
  });

  it("E3: leaves a non-zero value as a plain input", async () => {
    const { user, report, input, draft, leave } = setup("12.50");
    await user.click(input);
    expect(input.value).toBe("12.50");
    expect(input.selectionStart).toBe(input.selectionEnd);
    await user.type(input, "5");
    expect(input.value).toBe("12.505");
    await user.clear(input);
    await leave();
    expect(input.value).toBe("");
    expect(draft()).toBe("");
    expect(report.mock.calls).toEqual([["12.505"], [""]]);
  });

  it("E4: puts the zero back when the typed text is deleted again", async () => {
    const { user, report, input, draft, leave } = setup("0");
    await user.click(input);
    await user.type(input, "7");
    await user.type(input, "{Backspace}");
    expect(input.value).toBe("");
    expect(draft()).toBe("");
    await leave();
    expect(input.value).toBe("0");
    expect(draft()).toBe("0");
    expect(report.mock.calls).toEqual([["7"], [""], ["0"]]);
  });

  it("clears the zero again on a second focus and treats an empty value as plain", async () => {
    const zero = setup("0,00");
    await zero.user.click(zero.input);
    await zero.leave();
    await zero.user.click(zero.input);
    expect(zero.input.value).toBe("");
    await zero.leave();
    expect(zero.input.value).toBe("0,00");
    cleanup();
    const empty = setup("");
    await empty.user.click(empty.input);
    await empty.leave();
    expect(empty.report).not.toHaveBeenCalled();
    expect(empty.input.value).toBe("");
  });

  it("passes focus and blur on to the caller", async () => {
    const onFocus = vi.fn();
    const onBlur = vi.fn();
    const { user, input, leave } = setup("0", { onFocus, onBlur });
    await user.click(input);
    expect(onFocus).toHaveBeenCalledTimes(1);
    expect(onBlur).not.toHaveBeenCalled();
    await leave();
    expect(onBlur).toHaveBeenCalledTimes(1);
  });
});
