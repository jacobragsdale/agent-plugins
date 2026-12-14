import { Skeleton } from "@basis/ui";
import { createRootRoute, createRoute } from "@tanstack/react-router";
import { lazy, Suspense } from "react";

import { CatalogPage } from "#pages/catalog.tsx";
import { catalogSearch } from "#catalog.ts";
import { InstalledPage } from "#pages/installed.tsx";
import { TeamPage } from "#pages/team.tsx";
import { TeamsPage } from "#pages/teams.tsx";
import { Shell } from "#shell.tsx";

const LazyPackagePage = lazy(async () => ({
  default: (await import("#pages/package.tsx")).PackagePage,
}));

const LazyPublishPage = lazy(async () => ({
  default: (await import("#pages/publish.tsx")).PublishPage,
}));

const rootRoute = createRootRoute({ component: Shell });

const homeRoute = createRoute({
  component: function HomeRoute() {
    return <CatalogPage kind="all" search={homeRoute.useSearch()} />;
  },
  getParentRoute: () => rootRoute,
  path: "/",
  validateSearch: catalogSearch,
});

const skillsRoute = createRoute({
  component: function SkillsRoute() {
    return <CatalogPage kind="skill" search={skillsRoute.useSearch()} />;
  },
  getParentRoute: () => rootRoute,
  path: "/skills",
  validateSearch: catalogSearch,
});

const mcpRoute = createRoute({
  component: function McpRoute() {
    return <CatalogPage kind="mcp" search={mcpRoute.useSearch()} />;
  },
  getParentRoute: () => rootRoute,
  path: "/mcp",
  validateSearch: catalogSearch,
});

const installedRoute = createRoute({
  component: InstalledPage,
  getParentRoute: () => rootRoute,
  path: "/installed",
});

const packageRoute = createRoute({
  component: function PackageRoute() {
    const { ns, pkg } = packageRoute.useParams();
    return (
      <Suspense fallback={<Skeleton className="m-6 h-[520px] rounded-md" />}>
        <LazyPackagePage key={`${ns}/${pkg}`} ns={ns} pkg={pkg} />
      </Suspense>
    );
  },
  getParentRoute: () => rootRoute,
  path: "/p/$ns/$pkg",
});

const publishRoute = createRoute({
  component: function PublishRoute() {
    return (
      <Suspense fallback={<Skeleton className="m-6 h-[520px] rounded-md" />}>
        <LazyPublishPage />
      </Suspense>
    );
  },
  getParentRoute: () => rootRoute,
  path: "/publish",
});

const teamsRoute = createRoute({
  component: TeamsPage,
  getParentRoute: () => rootRoute,
  path: "/teams",
});

const teamRoute = createRoute({
  component: function TeamRoute() {
    const { ns } = teamRoute.useParams();
    return <TeamPage ns={ns} />;
  },
  getParentRoute: () => rootRoute,
  path: "/teams/$ns",
});

export const routeTree = rootRoute.addChildren([
  homeRoute,
  skillsRoute,
  mcpRoute,
  installedRoute,
  packageRoute,
  publishRoute,
  teamsRoute,
  teamRoute,
]);
