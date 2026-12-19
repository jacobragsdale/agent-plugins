import {
  CommandPalette,
  PlusIcon,
  SearchIcon,
  ShortcutProvider,
  TooltipProvider,
  UserMenu,
} from "@basis/ui";
import type { PaletteCommand } from "@basis/ui";
import { Link, Outlet, useLocation, useNavigate } from "@tanstack/react-router";
import { useCallback, useEffect, useMemo, useRef } from "react";
import type { ReactElement } from "react";

import { useCatalog, useMe, usePreferences } from "#api/client.ts";
import { matchingPackages } from "#catalog.ts";
import { DeviceReviewProvider } from "#components/device-review.tsx";
import { ActionTrackerObserver } from "#components/setup-banner.tsx";

const basePlaces = [
  { label: "Discover", to: "/" },
  { label: "My setup", to: "/installed" },
  { label: "Teams", to: "/teams" },
  { label: "Publish", to: "/publish" },
] as const;

const adminPlace = { label: "Admin", to: "/admin" } as const;
const EMPTY_INSTALLED: ReadonlySet<string> = new Set();

export function openPalette(): void {
  const isApple =
    typeof navigator !== "undefined" && /Mac|iPhone|iPad/u.test(navigator.userAgent);
  document.dispatchEvent(
    new KeyboardEvent("keydown", {
      bubbles: true,
      ctrlKey: !isApple,
      key: "k",
      metaKey: isApple,
    }),
  );
}

export function Shell(): ReactElement {
  const { data: me } = useMe();
  const { data: catalog } = useCatalog();
  const exclusions = usePreferences().data?.exclusions;
  const catalogPackages = catalog?.packages;
  const visiblePackages = useMemo(() => {
    const hidden = new Set(exclusions ?? []);
    return (catalogPackages ?? []).filter((pkg) => !pkg.deprecated && !hidden.has(pkg.id));
  }, [catalogPackages, exclusions]);

  const path = useLocation({ select: (l) => l.pathname });
  const navigate = useNavigate();
  const main = useRef<HTMLElement>(null);

  const isAdmin = Boolean(me?.admin);
  const navPlaces = isAdmin ? [...basePlaces.slice(0, 3), adminPlace] : basePlaces.slice(0, 3);
  const allPlaces = [...basePlaces, adminPlace];
  const section =
    allPlaces.find((p) => p.to === path || (p.to !== "/" && path.startsWith(`${p.to}/`))) ??
    basePlaces[0];
  const browsing = path === "/" || path === "/explore" || path === "/skills" || path === "/mcp";
  const ownsDetailTitle = path.startsWith("/p/") || path.startsWith("/bundles/");
  const shellTitle =
    path === "/explore"
      ? "Explore · Agent Plugins"
      : path === "/skills"
        ? "Skills · Agent Plugins"
        : path === "/mcp"
          ? "MCP servers · Agent Plugins"
          : `${section.label} · Agent Plugins`;

  useEffect(() => {
    main.current?.focus({ preventScroll: true });
  }, [path]);

  const commands: PaletteCommand[] = [
    ...basePlaces.map(({ to, label }) => ({
      group: "Navigate",
      id: to,
      label,
      run: () => void navigate({ to }),
    })),
    ...(isAdmin
      ? [
          {
            group: "Navigate",
            id: adminPlace.to,
            label: adminPlace.label,
            run: () => void navigate({ to: adminPlace.to }),
          },
        ]
      : []),
    {
      group: "Navigate",
      id: "explore",
      label: "Explore all plugins",
      run: () => void navigate({ to: "/explore" }),
    },
    {
      group: "Navigate",
      id: "skills",
      label: "Browse skills",
      run: () => void navigate({ to: "/skills" }),
    },
    {
      group: "Navigate",
      id: "mcp",
      label: "Browse MCP servers",
      run: () => void navigate({ to: "/mcp" }),
    },
  ];

  const searchEntities = useCallback(
    async (query: string): Promise<readonly PaletteCommand[]> => {
      const trimmed = query.trim();
      if (!trimmed) return [];
      const matches = matchingPackages(visiblePackages, { q: trimmed }, EMPTY_INSTALLED);
      return matches.slice(0, 50).map((pkg) => ({
        id: pkg.id,
        keywords: [
          trimmed,
          pkg.id,
          pkg.namespace,
          pkg.teamName ?? "",
          ...pkg.tags,
          ...(pkg.aliases ?? []),
          ...(pkg.capabilities ?? []),
          ...(pkg.systems ?? []),
          pkg.description,
        ],
        label: pkg.name,
        run: () =>
          void navigate({ params: { ns: pkg.namespace, pkg: pkg.packageId }, to: "/p/$ns/$pkg" }),
      }));
    },
    [navigate, visiblePackages],
  );

  return (
    <ShortcutProvider>
      <TooltipProvider>
        {!ownsDetailTitle && <title>{shellTitle}</title>}
        <ActionTrackerObserver />
        <div className="min-h-dvh bg-[#f8f9fc] text-[#172641] dark:bg-background dark:text-foreground">
          <a
            href="#content"
            className="fixed top-2 left-2 z-50 rounded-lg bg-card p-3 not-focus:sr-only"
          >
            Skip to content
          </a>
          <header className="border-b border-edge/70 bg-card">
            <div className="mx-auto flex max-w-[1240px] flex-wrap items-center justify-between gap-x-6 px-5 sm:px-8 md:min-h-[68px]">
              <Link
                to="/"
                className="flex h-[62px] items-center gap-2.5 text-[19px] font-semibold tracking-[-0.03em]"
              >
                <img src="/mark.svg" width="32" height="32" alt="" />
                Agent Plugins
              </Link>
              <nav
                aria-label="Main"
                className="order-last flex w-full items-stretch justify-around gap-5 self-stretch text-sm font-medium md:order-none md:mr-auto md:ml-5 md:w-auto md:gap-8"
              >
                {navPlaces.map((place) => (
                  <Link
                    key={place.to}
                    to={place.to}
                    aria-current={place.to === section.to ? "page" : undefined}
                    className={`flex min-h-[44px] items-center border-b-2 pt-0.5 transition-colors ${place.to === section.to ? "border-primary text-primary" : "border-transparent text-muted-foreground hover:text-foreground"}`}
                  >
                    {place.label}
                  </Link>
                ))}
              </nav>
              <div className="flex min-w-0 items-center gap-3">
                <button
                  type="button"
                  onClick={openPalette}
                  aria-label="Quick search"
                  title="Quick search (Ctrl or ⌘ K)"
                  className="hidden size-[36px] cursor-pointer place-items-center rounded-pill text-muted-foreground hover:bg-muted sm:grid"
                >
                  <SearchIcon className="size-[19px]" aria-hidden="true" />
                </button>
                <Link
                  to="/publish"
                  className="flex h-[36px] items-center gap-1.5 rounded-[8px] border border-edge px-3 text-sm font-medium hover:bg-muted"
                  aria-label="Publish"
                >
                  <PlusIcon className="size-[16px]" aria-hidden="true" />
                  <span className="hidden sm:inline">Publish</span>
                </Link>
                <div className="max-w-[27vw] truncate sm:max-w-[155px] [&_button]:max-w-full [&_button]:truncate">
                  <UserMenu />
                </div>
              </div>
            </div>
          </header>
          <main
            ref={main}
            id="content"
            tabIndex={-1}
            className={
              browsing ? "outline-none" : "mx-auto max-w-[1140px] px-4 py-8 outline-none sm:px-8"
            }
          >
            <DeviceReviewProvider path={path}>
              <Outlet />
            </DeviceReviewProvider>
          </main>
          <CommandPalette commands={commands} searchEntities={searchEntities} />
        </div>
      </TooltipProvider>
    </ShortcutProvider>
  );
}
