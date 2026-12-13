import { LIMITS } from "@app/api-client";
import type { ErrorCode } from "./form";

export type LengthLimits = {
  readonly min: number;
  readonly max: number;
};

export const PASSWORD_LIMITS: LengthLimits = LIMITS.password;
export const DISPLAY_NAME_LIMITS: LengthLimits = LIMITS.displayName;
export const ORGANIZATION_NAME_LIMITS: LengthLimits = LIMITS.organizationName;

export function codePoints(value: string): number {
  return [...value].length;
}

export function withinLimits(value: string, limits: LengthLimits): boolean {
  const length = codePoints(value);
  return length >= limits.min && length <= limits.max;
}

export function passwordError(password: string): ErrorCode | undefined {
  if (password === "") return "required";
  return withinLimits(password, PASSWORD_LIMITS) ? undefined : "password_length";
}
