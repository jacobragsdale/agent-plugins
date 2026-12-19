import { createRouter } from "@tanstack/react-router";

import { routeTree } from "./routes.tsx";

// Older desktop builds open the retired download anchor when an update is needed.
if (location.pathname === "/" && location.hash === "#download") {
  history.replaceState(history.state, "", "/installed");
}

// Keep search query parameters as strings so unquoted numeric or JSON-literal
// queries such as `?q=404`, `?q=true`, or `?q=null` survive direct navigation.
export function parseSearchString(searchStr: string): Record<string, unknown> {
  const raw = searchStr.startsWith("?") ? searchStr.slice(1) : searchStr;
  const params = new URLSearchParams(raw);
  const out: Record<string, unknown> = {};
  for (const [key, value] of params.entries()) {
    if (key === "installed" || key === "restricted") {
      out[key] = value === "true" ? true : value;
    } else {
      out[key] = value;
    }
  }
  return out;
}

export function stringifySearchObject(search: Record<string, unknown>): string {
  const params = new URLSearchParams();
  for (const [key, value] of Object.entries(search)) {
    if (typeof value === "string") {
      if (value !== "") params.set(key, value);
    } else if (typeof value === "number") {
      params.set(key, String(value));
    } else if (value === true) {
      params.set(key, "true");
    }
  }
  const text = params.toString();
  return text ? `?${text}` : "";
}

export const router = createRouter({
  defaultPreload: "intent",
  parseSearch: parseSearchString,
  routeTree,
  scrollRestoration: true,
  stringifySearch: stringifySearchObject,
});

declare module "@tanstack/react-router" {
  interface Register {
    router: typeof router;
  }
}
