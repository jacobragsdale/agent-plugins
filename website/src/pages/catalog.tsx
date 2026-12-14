import {
  Button,
  ChevronDownIcon,
  FilterIcon,
  Popover,
  PopoverContent,
  PopoverTitle,
  PopoverTrigger,
  Skeleton,
  XIcon,
} from "@basis/ui";
import { Link, useNavigate } from "@tanstack/react-router";
import type { ReactElement } from "react";

import { useCatalog, useMe } from "#api/client.ts";
import { categories, isMcpServer, matchingPackages, publisher } from "#catalog.ts";
import type { Kind, Search } from "#catalog.ts";
import { PackageCard } from "#components/package-card.tsx";
import { SetupBanner } from "#components/setup-banner.tsx";
import { DiscoverySearch } from "#pages/home.tsx";

export function CatalogPage({
  kind,
  search,
}: {
  readonly kind: Kind;
  readonly search: Search;
}): ReactElement {
  const me = useMe();
  const catalog = useCatalog();
  const navigate = useNavigate();
  const to = categories.find((option) => option.id === kind)?.to ?? "/";
  function change(patch: Search) {
    void navigate({ to, search: { ...search, ...patch }, replace: true, resetScroll: false });
  }
  const packages = catalog.data?.packages ?? [];
  const installed = new Set(me.data?.app?.installed ?? []);
  const all = matchingPackages(packages, search, installed);
  const groups = {
    all,
    skill: all.filter((pkg) => !isMcpServer(pkg)),
    mcp: all.filter(isMcpServer),
  };
  const results = groups[kind];
  const teams = new Map(packages.map((pkg) => [pkg.namespace, publisher(pkg)]));
  const filters = [
    {
      label: teams.get(search.team ?? "") ?? search.team,
      clear: () => change({ team: undefined }),
    },
    {
      label: search.installed ? "Installed" : undefined,
      clear: () => change({ installed: undefined }),
    },
    {
      label: search.restricted ? "Restricted" : undefined,
      clear: () => change({ restricted: undefined }),
    },
  ].filter((f) => f.label);
  return (
    <>
      <DiscoverySearch
        kind={kind}
        query={search.q ?? ""}
        onChange={(q) => change({ q: q || undefined })}
      />
      <div className="mx-auto max-w-[1240px] px-5 pt-7 pb-16 sm:px-8">
        <SetupBanner />
        <div className="mb-6 flex flex-wrap items-center justify-between gap-x-3 gap-y-4">
          <nav aria-label="Plugin type" className="flex max-w-full flex-wrap items-center gap-1">
            {categories.map(({ id, label, to: path }) => (
              <Link
                key={id}
                to={path}
                search={search}
                resetScroll={false}
                aria-current={id === kind ? "page" : undefined}
                className={`flex h-[40px] items-center gap-2 rounded-[8px] px-4 text-sm font-medium ${kind === id ? "bg-[#1e3557] text-[#fff] dark:bg-[#cbddfa] dark:text-[#142645]" : "text-muted-foreground hover:bg-muted"}`}
              >
                {label}
                {catalog.data && <span className="text-xs opacity-85">{groups[id].length}</span>}
              </Link>
            ))}
          </nav>
          <div className="flex items-center gap-3">
            <Popover>
              <PopoverTrigger className="flex h-[40px] cursor-pointer items-center gap-2 rounded-[8px] border border-edge bg-card px-4 text-sm font-medium hover:border-primary">
                <FilterIcon aria-hidden="true" className="size-[16px]" />
                Filters{filters.length > 0 && ` (${filters.length})`}
              </PopoverTrigger>
              <PopoverContent align="end">
                <PopoverTitle>Filter plugins</PopoverTitle>
                <div className="mt-3 grid gap-4 text-sm">
                  <label className="grid gap-2">
                    Published by
                    <select
                      className="rounded-md border bg-card p-2"
                      value={search.team ?? ""}
                      onChange={(e) => change({ team: e.target.value || undefined })}
                    >
                      <option value="">All publishers</option>
                      {[...teams]
                        .sort((a, b) => a[1].localeCompare(b[1]))
                        .map(([ns, name]) => (
                          <option key={ns} value={ns}>
                            {name}
                          </option>
                        ))}
                    </select>
                  </label>
                  <label className="flex items-center gap-2">
                    <input
                      type="checkbox"
                      checked={!!search.installed}
                      onChange={(e) => change({ installed: e.target.checked || undefined })}
                    />
                    Installed
                  </label>
                  <label className="flex items-center gap-2">
                    <input
                      type="checkbox"
                      checked={!!search.restricted}
                      onChange={(e) => change({ restricted: e.target.checked || undefined })}
                    />
                    Restricted
                  </label>
                  <Button
                    variant="outline"
                    disabled={!filters.length}
                    onClick={() =>
                      change({ team: undefined, installed: undefined, restricted: undefined })
                    }
                  >
                    Clear filters
                  </Button>
                </div>
              </PopoverContent>
            </Popover>
            <label className="relative">
              <select
                aria-label="Sort by"
                value={search.sort ?? "popular"}
                onChange={(e) => {
                  const sort = e.target.value;
                  change({ sort: sort === "newest" || sort === "name" ? sort : undefined });
                }}
                className="h-[40px] cursor-pointer appearance-none rounded-[8px] border border-edge bg-card pr-9 pl-4 text-sm font-medium hover:border-primary"
              >
                <option value="popular">Most popular</option>
                <option value="newest">Newest</option>
                <option value="name">Name A–Z</option>
              </select>
              <ChevronDownIcon
                className="pointer-events-none absolute top-1/2 right-3 size-[16px] -translate-y-1/2"
                aria-hidden="true"
              />
            </label>
          </div>
        </div>
        {filters.length > 0 && (
          <div className="mb-5 flex flex-wrap gap-2">
            {filters.map((f, i) => (
              <button
                type="button"
                key={i}
                onClick={f.clear}
                aria-label={`Remove ${f.label} filter`}
                className="flex cursor-pointer items-center gap-2 rounded-[8px] bg-primary/10 px-3 py-1.5 text-sm text-primary"
              >
                {f.label}
                <XIcon aria-hidden="true" className="size-4" />
              </button>
            ))}
          </div>
        )}
        <span className="sr-only" role="status">
          {results.length} results
        </span>
        {catalog.isLoading || (search.installed && me.isLoading) ? (
          <div className="grid gap-5 md:grid-cols-3">
            {[1, 2, 3].map((n) => (
              <Skeleton key={n} className="h-[220px] rounded-xl" />
            ))}
          </div>
        ) : catalog.isError ? (
          <div role="alert" className="space-y-3 py-12 text-center">
            <p>We couldn’t load the catalog.</p>
            <Button onClick={() => void catalog.refetch()}>Try again</Button>
          </div>
        ) : results.length === 0 ? (
          <div className="space-y-3 py-12 text-center">
            <p>
              {packages.length ? "No plugins match your search." : "No plugins are available yet."}
            </p>
            {packages.length > 0 && (
              <Link to="/" search={{}} className="text-primary underline">
                Show all plugins
              </Link>
            )}
          </div>
        ) : (
          <div className="grid gap-5 md:grid-cols-2 lg:grid-cols-3">
            {results.map((pkg) => (
              <PackageCard key={pkg.id} pkg={pkg} installed={installed.has(pkg.id)} />
            ))}
          </div>
        )}
      </div>
    </>
  );
}
