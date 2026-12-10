const PREFERRED_COOKIES = ["__Host-csrf", "csrf"] as const;

export function readCsrfCookie(cookieHeader: string): string | undefined {
  const cookies = new Map<string, string>();
  for (const pair of cookieHeader.split(";")) {
    const separator = pair.indexOf("=");
    if (separator === -1) continue;
    const name = pair.slice(0, separator).trim();
    const value = pair.slice(separator + 1).trim();
    if (name === "" || value === "" || cookies.has(name)) continue;
    cookies.set(name, value);
  }
  return PREFERRED_COOKIES.map((name) => cookies.get(name)).find((value) => value !== undefined);
}

export function readBrowserCsrfToken(): string | undefined {
  return readCsrfCookie(globalThis.document?.cookie ?? "");
}
