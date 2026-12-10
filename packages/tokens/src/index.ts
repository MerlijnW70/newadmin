import { tokens, type ColorToken } from "./generated/tokens";

export { tokens };
export type { ColorToken, ThemeName } from "./generated/tokens";

type Tokens = typeof tokens;
type KeyOf<T> = Extract<keyof T, string>;
type FontKey = { [G in KeyOf<Tokens["font"]>]: `${G}-${KeyOf<Tokens["font"][G]>}` }[KeyOf<Tokens["font"]>];

type CssVarKeys = {
  color: ColorToken;
  space: KeyOf<Tokens["space"]>;
  radius: KeyOf<Tokens["radius"]>;
  font: FontKey;
  shadow: KeyOf<Tokens["shadow"]>;
};

export function cssVar<G extends keyof CssVarKeys, K extends CssVarKeys[G]>(group: G, key: K): `var(--${G}-${K})` {
  return `var(--${group}-${key})`;
}
