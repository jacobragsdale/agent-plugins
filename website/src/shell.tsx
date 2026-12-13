/* The portal's shell: a slim sidebar of places (Discover, My Library, Teams, and Admin for admins) and a header of
 * actions (search, notifications, help and Publish). The places are drawn here rather than from the routes, so that
 * Discover stays marked on its tabs and on every package and bundle page. */

import {
  AppShell,
  Badge,
  Button,
  ButtonLink,
  ChevronDownIcon,
  CompassIcon,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
  InboxIcon,
  LandmarkIcon,
  PlusIcon,
  SearchIcon,
  SettingsIcon,
  SidebarGroup,
  SidebarGroupContent,
  SidebarMenu,
  SidebarMenuBadge,
  SidebarMenuButton,
  SidebarMenuItem,
  SparklesIcon,
  UploadIcon,
  UsersIcon,
} from "@basis/ui";
import type { PaletteCommand } from "@basis/ui";
import { Link, useLocation, useNavigate } from "@tanstack/react-router";
import type { ComponentType, ReactElement, SVGProps } from "react";

import { useCatalog, useMe, useReviews } from "#api/client.ts";
import type { CatalogPackage } from "#api/client.ts";
import { runAsync } from "#domain/async.ts";
import { kindLabel } from "#domain/catalog.ts";

interface Place {
  readonly to: "/" | "/library" | "/teams" | "/admin";
  readonly label: string;
  readonly icon: ComponentType<SVGProps<SVGSVGElement>>;
  /** The paths the place is marked on, besides its own and those under it. */
  readonly alsoOn?: readonly string[];
}

const discoverPaths = ["/skills", "/mcp", "/bundles", "/p/", "/b/"];

const places: readonly Place[] = [
  { alsoOn: discoverPaths, icon: SparklesIcon, label: "Discover", to: "/" },
  { icon: LandmarkIcon, label: "My Library", to: "/library" },
  { icon: UsersIcon, label: "Teams", to: "/teams" },
];

const adminPlace: Place = { icon: SettingsIcon, label: "Admin", to: "/admin" };

function isOn(place: Place, path: string): boolean {
  if (path === place.to || (place.to !== "/" && path.startsWith(`${place.to}/`))) {
    return true;
  }
  return (place.alsoOn ?? []).some((prefix) => path === prefix || path.startsWith(prefix));
}

function Places({
  isAdmin,
  pendingReviews,
}: {
  readonly isAdmin: boolean;
  readonly pendingReviews: number;
}): ReactElement {
  const path = useLocation({ select: (location) => location.pathname });
  const shown = isAdmin ? [...places, adminPlace] : places;
  return (
    <SidebarGroup>
      <SidebarGroupContent>
        <SidebarMenu>
          {shown.map((place) => (
            <SidebarMenuItem key={place.to}>
              <SidebarMenuButton isActive={isOn(place, path)} render={<Link to={place.to} />}>
                <place.icon aria-hidden="true" />
                <span>{place.label}</span>
              </SidebarMenuButton>
              {place === adminPlace && pendingReviews > 0 && (
                <SidebarMenuBadge>{pendingReviews}</SidebarMenuBadge>
              )}
            </SidebarMenuItem>
          ))}
        </SidebarMenu>
      </SidebarGroupContent>
    </SidebarGroup>
  );
}

/** Opens the command palette, which listens for Ctrl+K; basis-ui has no other way in yet. */
function openPalette(): void {
  document.dispatchEvent(
    new KeyboardEvent("keydown", { bubbles: true, ctrlKey: true, key: "k", metaKey: false }),
  );
}

function HeaderActions({ unread }: { readonly unread: number }): ReactElement {
  return (
    <div className="flex items-center gap-1">
      <Button type="button" variant="outline" size="sm" onClick={openPalette}>
        <SearchIcon aria-hidden="true" />
        <span>Search packages</span>
        <kbd className="ml-2 font-mono text-xs text-muted-foreground">Ctrl K</kbd>
      </Button>
      <ButtonLink
        variant="ghost"
        size="sm"
        aria-label={unread > 0 ? `Notifications, ${String(unread)} unread` : "Notifications"}
        render={<Link to="/notifications" />}
      >
        <InboxIcon aria-hidden="true" />
        {unread > 0 && <Badge variant="info">{unread}</Badge>}
      </ButtonLink>
      <ButtonLink
        variant="ghost"
        size="sm"
        render={<Link to="/help/$topic" params={{ topic: "getting-started" }} />}
      >
        <CompassIcon aria-hidden="true" />
        <span>Help</span>
      </ButtonLink>
      <DropdownMenu>
        <DropdownMenuTrigger render={<Button type="button" variant="outline" size="sm" />}>
          <UploadIcon aria-hidden="true" />
          <span>Publish</span>
          <ChevronDownIcon aria-hidden="true" />
        </DropdownMenuTrigger>
        <DropdownMenuContent align="end">
          <DropdownMenuItem render={<Link to="/publish" />}>
            <SparklesIcon aria-hidden="true" />
            Skill
          </DropdownMenuItem>
          <DropdownMenuItem render={<Link to="/publish/mcp" />}>
            <PlusIcon aria-hidden="true" />
            MCP server
          </DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
    </div>
  );
}

type PalettePath =
  | "/"
  | "/skills"
  | "/mcp"
  | "/bundles"
  | "/library"
  | "/teams"
  | "/notifications"
  | "/publish"
  | "/publish/mcp";

/** What Ctrl+K offers: the app's places and actions, then every package in the catalog by name. */
function usePaletteCommands(packages: readonly CatalogPackage[]): PaletteCommand[] {
  const navigate = useNavigate();
  const go =
    (to: PalettePath): (() => void) =>
    () => {
      runAsync(async () => navigate({ to }));
    };
  const open =
    (item: CatalogPackage): (() => void) =>
    () => {
      runAsync(async () =>
        navigate({ params: { ns: item.namespace, pkg: item.packageId }, to: "/p/$ns/$pkg" }),
      );
    };
  const pages: PaletteCommand[] = [
    { group: "Go to", icon: SparklesIcon, id: "discover", label: "Discover", run: go("/") },
    { group: "Go to", icon: SparklesIcon, id: "skills", label: "Skills", run: go("/skills") },
    { group: "Go to", icon: SparklesIcon, id: "mcp", label: "MCP servers", run: go("/mcp") },
    { group: "Go to", icon: SparklesIcon, id: "bundles", label: "Bundles", run: go("/bundles") },
    { group: "Go to", icon: LandmarkIcon, id: "library", label: "My Library", run: go("/library") },
    { group: "Go to", icon: UsersIcon, id: "teams", label: "Teams", run: go("/teams") },
    {
      group: "Go to",
      icon: InboxIcon,
      id: "notifications",
      label: "Notifications",
      run: go("/notifications"),
    },
    {
      group: "Publish",
      icon: UploadIcon,
      id: "publish-skill",
      label: "Publish a skill",
      run: go("/publish"),
    },
    {
      group: "Publish",
      icon: PlusIcon,
      id: "publish-mcp",
      label: "Publish an MCP server",
      run: go("/publish/mcp"),
    },
  ];
  const found = packages.map((item) => ({
    group: "Packages",
    id: `package:${item.id}`,
    keywords: [item.id, item.description, kindLabel(item), ...item.tags],
    label: item.name,
    run: open(item),
  }));
  return [...pages, ...found];
}

function PortalShell(): ReactElement {
  const meQuery = useMe();
  const me = meQuery.data?.data;
  const isAdmin = me?.admin === true;
  const reviewsQuery = useReviews({ query: { enabled: isAdmin } });
  const catalogQuery = useCatalog();
  const unread = me?.unreadNotifications ?? 0;
  const pendingReviews = reviewsQuery.data?.data.length ?? 0;
  const commands = usePaletteCommands(catalogQuery.data?.data.packages ?? []);

  return (
    <AppShell
      appName="Agent Plugins"
      commands={commands}
      header={<HeaderActions unread={unread} />}
      sidebarSections={<Places isAdmin={isAdmin} pendingReviews={pendingReviews} />}
    />
  );
}

export { PortalShell };
