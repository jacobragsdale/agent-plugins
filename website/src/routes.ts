/* All 18 portal routes + legacy redirects, lazy-loaded per page so each route stays within its JS/CSS budget. */

import {
  GroupIcon,
  InboxIcon,
  LandmarkIcon,
  LayoutDashboardIcon,
  PlusIcon,
  SparklesIcon,
  TableIcon,
  UploadIcon,
  UsersIcon,
} from "@basis/ui";
import { createRootRoute, createRoute, lazyRouteComponent } from "@tanstack/react-router";

import { catalogSearchSchema } from "./pages/catalog-search.ts";
import {
  RedirectToGettingStarted,
  RedirectToLibrary,
  RedirectToManifest,
  RedirectToSkills,
} from "./pages/redirects.tsx";
import { PortalShell } from "./shell.tsx";

const rootRoute = createRootRoute({ component: PortalShell });

const homeRoute = createRoute({
  component: lazyRouteComponent(async () => import("./pages/home.tsx"), "HomePage"),
  getParentRoute: () => rootRoute,
  path: "/",
  staticData: { group: "Browse", icon: LayoutDashboardIcon, title: "Home" },
});

const skillsRoute = createRoute({
  component: lazyRouteComponent(async () => import("./pages/catalog.tsx"), "SkillsPage"),
  getParentRoute: () => rootRoute,
  path: "/skills",
  staticData: { group: "Browse", icon: SparklesIcon, title: "Skills" },
  validateSearch: catalogSearchSchema,
});

const mcpRoute = createRoute({
  component: lazyRouteComponent(async () => import("./pages/catalog.tsx"), "McpPage"),
  getParentRoute: () => rootRoute,
  path: "/mcp",
  staticData: { group: "Browse", icon: TableIcon, title: "MCP Servers" },
  validateSearch: catalogSearchSchema,
});

const bundlesRoute = createRoute({
  component: lazyRouteComponent(async () => import("./pages/bundles.tsx"), "BundlesPage"),
  getParentRoute: () => rootRoute,
  path: "/bundles",
  staticData: { group: "Browse", icon: GroupIcon, title: "Bundles" },
});

const libraryRoute = createRoute({
  component: lazyRouteComponent(async () => import("./pages/library.tsx"), "LibraryPage"),
  getParentRoute: () => rootRoute,
  path: "/library",
  staticData: { group: "Workspace", icon: LandmarkIcon, title: "My Library" },
});

const teamsRoute = createRoute({
  component: lazyRouteComponent(async () => import("./pages/teams.tsx"), "TeamsPage"),
  getParentRoute: () => rootRoute,
  path: "/teams",
  staticData: { group: "Workspace", icon: UsersIcon, title: "Teams" },
});

const notificationsRoute = createRoute({
  component: lazyRouteComponent(
    async () => import("./pages/notifications.tsx"),
    "NotificationsPage",
  ),
  getParentRoute: () => rootRoute,
  path: "/notifications",
  staticData: { group: "Workspace", icon: InboxIcon, title: "Notifications" },
});

const publishRoute = createRoute({
  component: lazyRouteComponent(async () => import("./pages/publish.tsx"), "PublishPage"),
  getParentRoute: () => rootRoute,
  path: "/publish",
  staticData: { group: "Contribute", icon: UploadIcon, title: "Publish skill" },
});

const publishMcpRoute = createRoute({
  component: lazyRouteComponent(async () => import("./pages/mcp-publish.tsx"), "McpPublishPage"),
  getParentRoute: () => rootRoute,
  path: "/publish/mcp",
  staticData: { group: "Contribute", icon: PlusIcon, title: "Publish MCP" },
});

const packageRoute = createRoute({
  component: lazyRouteComponent(async () => import("./pages/package.tsx"), "PackagePage"),
  getParentRoute: () => rootRoute,
  path: "/p/$ns/$pkg",
  staticData: { title: "Package" },
});

const packageUploadRoute = createRoute({
  component: lazyRouteComponent(async () => import("./pages/publish.tsx"), "PublishPage"),
  getParentRoute: () => rootRoute,
  path: "/p/$ns/$pkg/upload",
  staticData: { title: "Publish version" },
});

const packageEditMcpRoute = createRoute({
  component: lazyRouteComponent(async () => import("./pages/mcp-publish.tsx"), "McpPublishPage"),
  getParentRoute: () => rootRoute,
  path: "/p/$ns/$pkg/edit-mcp",
  staticData: { title: "Edit MCP" },
});

const bundleNewRoute = createRoute({
  component: lazyRouteComponent(async () => import("./pages/bundle-edit.tsx"), "BundleEditPage"),
  getParentRoute: () => rootRoute,
  path: "/bundles/new",
  staticData: { inNavigation: false, title: "New bundle" },
});

const bundleRoute = createRoute({
  component: lazyRouteComponent(async () => import("./pages/bundle.tsx"), "BundlePage"),
  getParentRoute: () => rootRoute,
  path: "/b/$ns/$id",
  staticData: { title: "Bundle" },
});

const bundleEditRoute = createRoute({
  component: lazyRouteComponent(async () => import("./pages/bundle-edit.tsx"), "BundleEditPage"),
  getParentRoute: () => rootRoute,
  path: "/b/$ns/$id/edit",
  staticData: { title: "Edit bundle" },
});

const teamRoute = createRoute({
  component: lazyRouteComponent(async () => import("./pages/team.tsx"), "TeamPage"),
  getParentRoute: () => rootRoute,
  path: "/teams/$ns",
  staticData: { title: "Team" },
});

const teamCiRoute = createRoute({
  component: lazyRouteComponent(async () => import("./pages/team-ci.tsx"), "TeamCiPage"),
  getParentRoute: () => rootRoute,
  path: "/teams/$ns/ci",
  staticData: { title: "CI & tokens" },
});

const adminRoute = createRoute({
  component: lazyRouteComponent(async () => import("./pages/admin.tsx"), "AdminPage"),
  getParentRoute: () => rootRoute,
  path: "/admin",
  staticData: { inNavigation: false, title: "Admin" },
});

const helpTopicRoute = createRoute({
  component: lazyRouteComponent(async () => import("./pages/help.tsx"), "HelpPage"),
  getParentRoute: () => rootRoute,
  path: "/help/$topic",
  staticData: { title: "Help" },
});

const browseRedirect = createRoute({
  component: RedirectToSkills,
  getParentRoute: () => rootRoute,
  path: "/browse",
});

const mineRedirect = createRoute({
  component: RedirectToLibrary,
  getParentRoute: () => rootRoute,
  path: "/mine",
});

const helpRedirect = createRoute({
  component: RedirectToGettingStarted,
  getParentRoute: () => rootRoute,
  path: "/help",
});

const helpSourceManifestRedirect = createRoute({
  component: RedirectToManifest,
  getParentRoute: () => rootRoute,
  path: "/help/source-manifest",
});

const routeTree = rootRoute.addChildren([
  homeRoute,
  skillsRoute,
  mcpRoute,
  bundlesRoute,
  libraryRoute,
  teamsRoute,
  notificationsRoute,
  publishRoute,
  publishMcpRoute,
  packageRoute,
  packageUploadRoute,
  packageEditMcpRoute,
  bundleNewRoute,
  bundleRoute,
  bundleEditRoute,
  teamRoute,
  teamCiRoute,
  adminRoute,
  helpTopicRoute,
  browseRedirect,
  mineRedirect,
  helpRedirect,
  helpSourceManifestRedirect,
]);

export { routeTree };
