import { isZeroText } from "@app/logic";
import { useState, type FocusEvent, type InputHTMLAttributes } from "react";

export interface DecimalInputProps extends Omit<InputHTMLAttributes<HTMLInputElement>, "type" | "inputMode" | "value" | "onChange"> {
  value: string;
  onChange(text: string): void;
}

export function DecimalInput({ value, onChange, onFocus, onBlur, ...rest }: DecimalInputProps) {
  const [held, setHeld] = useState<string | undefined>(undefined);
  const [blank, setBlank] = useState(false);
  const shown = blank ? "" : value;

  function focus(event: FocusEvent<HTMLInputElement>) {
    const zero = isZeroText(value);
    setHeld(zero ? value : undefined);
    setBlank(zero);
    onFocus?.(event);
  }

  function blur(event: FocusEvent<HTMLInputElement>) {
    if (held !== undefined && value === "") onChange(held);
    setBlank(false);
    onBlur?.(event);
  }

  return (
    <input
      {...rest}
      type="text"
      inputMode="decimal"
      value={shown}
      onFocus={focus}
      onBlur={blur}
      onChange={(event) => {
        setBlank(false);
        onChange(event.target.value);
      }}
    />
  );
}
