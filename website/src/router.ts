import { createRouter } from "@tanstack/react-router";

import { routeTree } from "./routes.tsx";

// Older desktop builds open the retired download anchor when an update is needed.
if (location.pathname === "/" && location.hash === "#download") {
  history.replaceState(history.state, "", "/installed");
}

export const router = createRouter({
  defaultPreload: "intent",
  routeTree,
  scrollRestoration: true,
});

declare module "@tanstack/react-router" {
  interface Register {
    router: typeof router;
  }
}
