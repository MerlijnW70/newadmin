import { useSyncExternalStore, type MouseEvent } from "react";

export const DOCUMENTS_PATH = "/documents";

export type Route = { readonly screen: "list" } | { readonly screen: "document"; readonly id: string };

const listeners = new Set<() => void>();
const DOCUMENT_PATH = /^\/documents\/([^/]+)$/;
const MAIN_BUTTON = 0;
let pendingFocus = false;

function notify() {
  pendingFocus = true;
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void): () => void {
  if (listeners.size === 0) window.addEventListener("popstate", notify);
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
    if (listeners.size === 0) window.removeEventListener("popstate", notify);
  };
}

function currentPath(): string {
  return window.location.pathname;
}

export function usePath(): string {
  return useSyncExternalStore(subscribe, currentPath);
}

export function navigate(path: string) {
  window.history.pushState(null, "", path);
  notify();
}

export function documentPath(id: string): string {
  return `${DOCUMENTS_PATH}/${id}`;
}

export function routeOf(path: string): Route {
  const match = DOCUMENT_PATH.exec(path);
  const id = match?.[1];
  return id === undefined ? { screen: "list" } : { screen: "document", id };
}

export function followLink(event: MouseEvent<HTMLAnchorElement>, path: string) {
  if (event.button !== MAIN_BUTTON || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
  event.preventDefault();
  navigate(path);
}

export function focusHeading(heading: HTMLHeadingElement | null) {
  if (heading === null || !pendingFocus) return;
  pendingFocus = false;
  heading.focus();
}
