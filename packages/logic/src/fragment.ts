export type FragmentLocation = Pick<Location, "pathname" | "search" | "hash">;
export type FragmentHistory = Pick<History, "state" | "replaceState">;

const TOKEN_PARAMETER = "token";

export function takeFragmentToken(location: FragmentLocation, history: FragmentHistory): string | undefined {
  const token = new URLSearchParams(location.hash.slice(1)).get(TOKEN_PARAMETER);
  history.replaceState(history.state, "", `${location.pathname}${location.search}`);
  return token === null || token === "" ? undefined : token;
}
