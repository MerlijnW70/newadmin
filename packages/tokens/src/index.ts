import { tokens, type ColorToken } from "./generated/tokens";

export { tokens };
export type { ColorToken, ThemeName } from "./generated/tokens";

type Tokens = typeof tokens;
type KeyOf<T> = Extract<keyof T, string>;
type FlatKey<T> = { [K in KeyOf<T>]: T[K] extends string | number ? K : `${K}-${FlatKey<T[K]>}` }[KeyOf<T>];

type CssVarKeys = { [G in KeyOf<Tokens>]: G extends "color" ? ColorToken : FlatKey<Tokens[G]> };

export function cssVar<G extends keyof CssVarKeys, K extends CssVarKeys[G]>(group: G, key: K): `var(--${G}-${K})` {
  return `var(--${group}-${key})`;
}
