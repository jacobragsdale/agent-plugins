/* Route smoke & axe verification against committed fixtures for every portal route. */

import { checkRoutes } from "@basis/ui/testing";

import { routeTree } from "#routes.ts";

checkRoutes(routeTree, {
  params: {
    "/b/$ns/$id": { id: "onboarding", ns: "official" },
    "/b/$ns/$id/edit": { id: "onboarding", ns: "official" },
    "/help/$topic": { topic: "publish" },
    "/p/$ns/$pkg": { ns: "official", pkg: "sql-review" },
    "/p/$ns/$pkg/edit-mcp": { ns: "official", pkg: "sql-review" },
    "/p/$ns/$pkg/upload": { ns: "official", pkg: "sql-review" },
    "/teams/$ns": { ns: "data-team" },
    "/teams/$ns/ci": { ns: "data-team" },
  },
});
