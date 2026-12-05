import type { CanDeactivateFn, CanMatchFn, Routes } from "@angular/router";
import { adminOnly } from "./session";

/** Only the topics help.html has a case for; any other /help/... falls through to not found. */
export const helpTopics = ["getting-started", "publish", "manifest", "ci"] as const;
const helpTopic: CanMatchFn = (_route, segments) => helpTopics.some((topic) => topic === segments[1]?.path);

/** A page with unsaved work asks before an in-app navigation leaves it. */
export const confirmLeave: CanDeactivateFn<{ mayLeave(): boolean }> = (page) => page.mayLeave();

export const routes: Routes = [
  { path: "", title: "Agent Plugins", loadComponent: () => import("./pages/home").then((page) => page.HomePage) },
  { path: "skills", title: "Skills · Agent Plugins", data: { section: "skill" }, loadComponent: () => import("./pages/catalog").then((page) => page.CatalogPage) },
  { path: "mcp", title: "MCP Servers · Agent Plugins", data: { section: "mcp" }, loadComponent: () => import("./pages/catalog").then((page) => page.CatalogPage) },
  { path: "bundles", title: "Bundles · Agent Plugins", loadComponent: () => import("./pages/bundles").then((page) => page.BundlesPage) },
  // V1 addresses people bookmarked.
  { path: "browse", redirectTo: "skills" },
  { path: "mine", redirectTo: "library" },
  { path: "p/:ns/:pkg", title: "Package · Agent Plugins", loadComponent: () => import("./pages/package").then((page) => page.PackagePage) },
  {
    path: "p/:ns/:pkg/upload",
    title: "New version · Agent Plugins",
    data: { mode: "upload" },
    canDeactivate: [confirmLeave],
    loadComponent: () => import("./pages/publish").then((page) => page.PublishPage)
  },
  { path: "p/:ns/:pkg/edit-mcp", title: "New version · Agent Plugins", canDeactivate: [confirmLeave], loadComponent: () => import("./pages/mcp-publish").then((page) => page.McpPublishPage) },
  { path: "b/:ns/:id", title: "Bundle · Agent Plugins", loadComponent: () => import("./pages/bundle").then((page) => page.BundlePage) },
  { path: "b/:ns/:id/edit", title: "Edit bundle · Agent Plugins", loadComponent: () => import("./pages/bundle-edit").then((page) => page.BundleEditPage) },
  { path: "bundles/new", title: "New bundle · Agent Plugins", loadComponent: () => import("./pages/bundle-edit").then((page) => page.BundleEditPage) },
  { path: "teams", title: "Teams · Agent Plugins", loadComponent: () => import("./pages/teams").then((page) => page.TeamsPage) },
  { path: "teams/:ns", title: "Team · Agent Plugins", loadComponent: () => import("./pages/team").then((page) => page.TeamPage) },
  { path: "teams/:ns/ci", title: "CI settings · Agent Plugins", loadComponent: () => import("./pages/team-ci").then((page) => page.TeamCiPage) },
  { path: "publish", title: "Publish a skill · Agent Plugins", data: { mode: "new" }, canDeactivate: [confirmLeave], loadComponent: () => import("./pages/publish").then((page) => page.PublishPage) },
  { path: "publish/mcp", title: "Publish an MCP server · Agent Plugins", canDeactivate: [confirmLeave], loadComponent: () => import("./pages/mcp-publish").then((page) => page.McpPublishPage) },
  { path: "notifications", title: "Notifications · Agent Plugins", loadComponent: () => import("./pages/notifications").then((page) => page.NotificationsPage) },
  { path: "library", title: "My Library · Agent Plugins", loadComponent: () => import("./pages/library").then((page) => page.LibraryPage) },
  { path: "admin", title: "Admin · Agent Plugins", canMatch: [adminOnly], loadComponent: () => import("./pages/admin").then((page) => page.AdminPage) },
  { path: "help", pathMatch: "full", redirectTo: "help/getting-started" },
  { path: "help/source-manifest", redirectTo: "help/manifest" },
  { path: "help/:topic", canMatch: [helpTopic], title: "Help · Agent Plugins", loadComponent: () => import("./pages/help").then((page) => page.HelpPage) },
  { path: "**", title: "Not found · Agent Plugins", loadComponent: () => import("./pages/not-found").then((page) => page.NotFoundPage) }
];
