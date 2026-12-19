import {
  ArrowRightIcon,
  Badge,
  Button,
  ButtonLink,
  TextLink,
  ChevronDownIcon,
  FilterIcon,
  Popover,
  PopoverContent,
  PopoverTitle,
  PopoverTrigger,
  Skeleton,
  SparklesIcon,
  XIcon,
  toast,
} from "@basis/ui";
import { Link, useNavigate } from "@tanstack/react-router";
import { useEffect, useState } from "react";
import type { ReactElement } from "react";

import {
  useCatalog,
  useDeclinePackage,
  useMe,
  usePreferences,
  useRecommendations,
  useSearch,
} from "#api/client.ts";
import type { CatalogPackage, QualityTier, StarterBundleRecommendation } from "#api/client.ts";
import {
  QUALITY_TIERS,
  categories,
  formatComposition,
  hasSkill,
  isMcpServer,
  publisher,
  resolveCatalogResults,
} from "#catalog.ts";
import type { Kind, Search } from "#catalog.ts";
import { PackageCard } from "#components/package-card.tsx";
import {
  installedOnPrimaryDevice,
  InstallAction,
  SetupBanner,
  appNames,
  primaryDevice,
  hasApps,
} from "#components/setup-banner.tsx";
import { DiscoverySearch } from "#pages/home.tsx";

function StarterBundleCard({
  bundle,
}: {
  readonly bundle: StarterBundleRecommendation;
}): ReactElement {
  const mcpCount = bundle.members.filter(isMcpServer).length;
  const skillCount = bundle.members.filter(hasSkill).length;
  const visibleMemberIds = bundle.members.map((member) => member.id);
  const memberNames = Object.fromEntries(bundle.members.map((member) => [member.id, member.name]));

  return (
    <article className="relative flex flex-col gap-3 rounded-[12px] border border-edge/85 bg-card p-[22px] transition-shadow hover:border-primary/40 hover:shadow-[0_6px_22px_#1e396510]">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="flex items-center gap-3">
          <span
            aria-hidden="true"
            className="grid size-[42px] shrink-0 place-items-center rounded-[10px] bg-primary/10 text-primary"
          >
            <SparklesIcon className="size-5" />
          </span>
          <div className="min-w-0">
            <h3 className="text-[17px] leading-snug font-semibold tracking-[-0.025em] wrap-anywhere">
              <Link
                to="/bundles/$ns/$bundleId"
                params={{ ns: bundle.namespace, bundleId: bundle.bundleId }}
                className="after:absolute after:inset-0 after:rounded-[12px] focus-visible:after:ring-2 focus-visible:after:ring-primary"
              >
                {bundle.name}
              </Link>
            </h3>
            <p className="mt-0.5 text-xs text-muted-foreground">
              {formatComposition(skillCount, mcpCount)}
            </p>
          </div>
        </div>
        <Badge variant={bundle.isOnboarding ? "info" : "secondary"}>
          {bundle.isOnboarding ? "Onboarding" : (bundle.teamName ?? bundle.namespace)}
        </Badge>
      </div>
      <p className="line-clamp-2 text-[14.5px] leading-[1.55] text-muted-foreground">
        {bundle.description}
      </p>
      <div className="mt-auto flex flex-wrap items-center justify-between gap-2 pt-2 text-[13px] font-medium">
        <Link
          to="/bundles/$ns/$bundleId"
          params={{ ns: bundle.namespace, bundleId: bundle.bundleId }}
          className="relative z-10 inline-flex items-center gap-1 text-primary hover:underline"
        >
          View bundle
          <ArrowRightIcon className="size-3.5" aria-hidden="true" />
        </Link>
        <div className="relative z-10">
          <InstallAction
            id={bundle.id}
            name={bundle.name}
            label="Install"
            kind="bundle"
            memberIds={visibleMemberIds}
            memberNames={memberNames}
          />
        </div>
      </div>
    </article>
  );
}

function CuratedSection({
  title,
  description,
  action,
  packages,
  installed,
  department,
  onHide,
  hidingIds,
}: {
  readonly title: string;
  readonly onHide: (pkg: CatalogPackage) => void;
  readonly hidingIds: ReadonlySet<string>;
  readonly description?: string | undefined;
  readonly action?: ReactElement | undefined;
  readonly packages: readonly CatalogPackage[];
  readonly installed: ReadonlySet<string>;
  readonly department?: string | null | undefined;
}): ReactElement {
  return (
    <section className="space-y-4">
      <div className="flex flex-wrap items-end justify-between gap-2">
        <div>
          <h2 className="text-xl font-semibold tracking-[-0.02em]">{title}</h2>
          {description && <p className="mt-0.5 text-sm text-muted-foreground">{description}</p>}
        </div>
        {action}
      </div>
      <div className="grid gap-5 md:grid-cols-2 lg:grid-cols-3">
        {packages.map((pkg) => (
          <PackageCard
            key={pkg.id}
            pkg={pkg}
            installed={installed.has(pkg.id)}
            department={department}
            hiding={hidingIds.has(pkg.id)}
            onDecline={() => onHide(pkg)}
          />
        ))}
      </div>
    </section>
  );
}

export function CatalogPage({
  kind,
  search,
  mode = "explore",
}: {
  readonly kind: Kind;
  readonly search: Search;
  readonly mode?: "home" | "explore" | undefined;
}): ReactElement {
  const me = useMe();
  const catalog = useCatalog();
  const agents = hasApps(me.data) ? appNames(primaryDevice(me.data), "conjunction") : "";
  const preferences = usePreferences();
  const declinePackage = useDeclinePackage();
  const navigate = useNavigate();

  const trimmedQuery = (search.q ?? "").trim();
  const [debouncedQuery, setDebouncedQuery] = useState(trimmedQuery);
  useEffect(() => {
    if (!trimmedQuery) {
      setDebouncedQuery("");
      return undefined;
    }
    const timer = window.setTimeout(() => setDebouncedQuery(trimmedQuery), 150);
    return () => window.clearTimeout(timer);
  }, [trimmedQuery]);

  const hasActiveFilter = Boolean(
    trimmedQuery ||
    search.team ||
    search.tier ||
    search.installed ||
    search.restricted ||
    search.sort,
  );
  const wantCurated = mode === "home" && kind === "all" && !hasActiveFilter;

  const recommendations = useRecommendations(mode === "home");
  const serverSearch = useSearch(
    {
      q: debouncedQuery,
      kind: undefined,
      tier: search.tier,
      team: search.team,
      mode: "explicit",
      limit: 100,
    },
    debouncedQuery.length > 0,
  );

  const searching =
    Boolean(trimmedQuery) && (trimmedQuery !== debouncedQuery || serverSearch.isLoading);
  const loadingCards = catalog.isLoading || me.isLoading || preferences.isLoading;
  const currentPath =
    mode === "home" && kind === "all"
      ? "/"
      : (categories.find((option) => option.id === kind)?.to ?? "/explore");

  function change(patch: Search) {
    void navigate({
      to: currentPath,
      search: { ...search, ...patch },
      replace: true,
      resetScroll: false,
    });
  }

  const [hidingIds, setHidingIds] = useState<ReadonlySet<string>>(() => new Set());
  const declinedSet = new Set(preferences.data?.exclusions ?? []);
  const packages = (catalog.data?.packages ?? []).filter(
    (p) => !p.deprecated && !declinedSet.has(p.id),
  );
  const installed = installedOnPrimaryDevice(me.data);
  const department = recommendations.data?.department ?? me.data?.department ?? null;

  const { results, tabCounts, reasonById, matchedTermsById } = resolveCatalogResults({
    packages,
    search,
    kind,
    installed,
    serverData: serverSearch.data,
    hidden: declinedSet,
  });

  const handleDecline = (pkg: CatalogPackage) => {
    if (hidingIds.has(pkg.id)) return;
    setHidingIds((prev) => new Set(prev).add(pkg.id));
    void declinePackage
      .mutateAsync(pkg.id)
      .then(() => {
        toast.add({
          title: `Hidden ${pkg.name}. Restore it anytime from My setup.`,
          type: "success",
        });
      })
      .catch((err) => {
        toast.add({
          title: err instanceof Error ? err.message : "Could not save preference.",
          type: "destructive",
        });
      })
      .finally(() => {
        setHidingIds((prev) => {
          const next = new Set(prev);
          next.delete(pkg.id);
          return next;
        });
      });
  };

  const teams = new Map(packages.map((pkg) => [pkg.namespace, publisher(pkg)]));
  if (search.team && !teams.has(search.team)) {
    const known = (catalog.data?.packages ?? []).find((p) => p.namespace === search.team);
    teams.set(search.team, known ? publisher(known) : search.team);
  }
  const tierLabel = QUALITY_TIERS.find((t) => t.id === search.tier)?.label;
  const filters = [
    {
      label: tierLabel,
      clear: () => change({ tier: undefined }),
    },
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

  const suggestions = recommendations.data;
  const shown = (pkg: CatalogPackage) => !declinedSet.has(pkg.id);
  const recs = suggestions && {
    ...suggestions,
    forYourTeam: suggestions.forYourTeam.filter(shown),
    companyEssentials: suggestions.companyEssentials.filter(shown),
    popularWithPeers: suggestions.popularWithPeers.filter(shown),
  };
  const hasCuratedContent = Boolean(
    recs &&
    (recs.starterBundles.length > 0 ||
      recs.forYourTeam.length > 0 ||
      recs.companyEssentials.length > 0 ||
      recs.popularWithPeers.length > 0),
  );
  const showCuratedHome =
    wantCurated && (loadingCards || recommendations.isLoading || hasCuratedContent);

  return (
    <>
      <DiscoverySearch
        agents={agents}
        kind={kind}
        query={search.q ?? ""}
        onChange={(q) => change({ q: q || undefined })}
      />
      <div className="mx-auto max-w-[1240px] px-5 pt-7 pb-16 sm:px-8">
        <SetupBanner />

        {showCuratedHome ? (
          loadingCards || (recommendations.isLoading && !recs) ? (
            <div className="space-y-8">
              <div className="grid gap-5 md:grid-cols-3">
                {[1, 2, 3].map((n) => (
                  <Skeleton key={n} className="h-[180px] rounded-xl" />
                ))}
              </div>
              <div className="grid gap-5 md:grid-cols-3">
                {[4, 5, 6].map((n) => (
                  <Skeleton key={n} className="h-[220px] rounded-xl" />
                ))}
              </div>
            </div>
          ) : (
            recs && (
              <div className="space-y-8">
                <nav aria-label="Browse catalog" className="flex flex-wrap items-center gap-2">
                  <ButtonLink render={<Link to="/explore" search={{}} />}>
                    All plugins ({packages.length})
                  </ButtonLink>
                  <ButtonLink variant="outline" render={<Link to="/skills" search={{}} />}>
                    Skills
                  </ButtonLink>
                  <ButtonLink variant="outline" render={<Link to="/mcp" search={{}} />}>
                    MCP servers
                  </ButtonLink>
                </nav>
                {recs.starterBundles.length > 0 && (
                  <section className="space-y-4">
                    <div>
                      <h2 className="text-xl font-semibold tracking-[-0.02em]">Starter bundles</h2>
                      <p className="mt-0.5 text-sm text-muted-foreground">
                        Review the included plugins together before installing.
                      </p>
                    </div>
                    <div
                      className={
                        recs.starterBundles.length === 2
                          ? "grid gap-5 md:grid-cols-2"
                          : "grid gap-5 md:grid-cols-2 lg:grid-cols-3"
                      }
                    >
                      {recs.starterBundles.map((bundle) => (
                        <StarterBundleCard key={bundle.id} bundle={bundle} />
                      ))}
                    </div>
                  </section>
                )}

                {recs.forYourTeam.length > 0 && (
                  <CuratedSection
                    onHide={handleDecline}
                    hidingIds={hidingIds}
                    title="Recommended for your team"
                    description="Plugins maintained for the teams and groups you belong to."
                    packages={recs.forYourTeam}
                    installed={installed}
                    department={department}
                  />
                )}

                {recs.companyEssentials.length > 0 && (
                  <CuratedSection
                    onHide={handleDecline}
                    hidingIds={hidingIds}
                    title="Company essentials"
                    description="Official, company-maintained plugins ready for everyone."
                    action={
                      <Link
                        to="/explore"
                        search={{ tier: "official" }}
                        className="inline-flex items-center gap-1 text-sm font-medium text-primary hover:underline"
                      >
                        See all official
                        <ArrowRightIcon className="size-4" aria-hidden="true" />
                      </Link>
                    }
                    packages={recs.companyEssentials}
                    installed={installed}
                    department={department}
                  />
                )}

                {recs.popularWithPeers.length > 0 && (
                  <CuratedSection
                    onHide={handleDecline}
                    hidingIds={hidingIds}
                    title={department ? `Popular in ${department}` : "Popular with peers"}
                    description="Widely adopted plugins across your department."
                    packages={recs.popularWithPeers}
                    installed={installed}
                    department={department}
                  />
                )}
              </div>
            )
          )
        ) : (
          <>
            <div className="mb-5 flex flex-wrap items-center justify-between gap-x-3 gap-y-4">
              <nav
                aria-label="Plugin type"
                className="flex max-w-full flex-wrap items-center gap-1"
              >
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
                    <span className="inline-block min-w-5 text-xs tabular-nums opacity-85">
                      {loadingCards || searching ? "…" : tabCounts[id]}
                    </span>
                  </Link>
                ))}
              </nav>
              <div className="flex flex-wrap items-center gap-3">
                <div
                  role="group"
                  aria-label="Quality tier"
                  className="hidden items-center gap-1 rounded-[8px] border border-edge bg-card p-1 lg:flex"
                >
                  <button
                    type="button"
                    aria-pressed={!search.tier}
                    onClick={() => change({ tier: undefined })}
                    className={`cursor-pointer rounded-[6px] px-2.5 py-1 text-xs font-medium transition-colors ${!search.tier ? "bg-primary/12 text-primary" : "text-muted-foreground hover:text-foreground"}`}
                  >
                    All
                  </button>
                  {QUALITY_TIERS.map(({ id, label }) => (
                    <button
                      key={id}
                      type="button"
                      aria-pressed={search.tier === id}
                      onClick={() => change({ tier: search.tier === id ? undefined : id })}
                      className={`cursor-pointer rounded-[6px] px-2.5 py-1 text-xs font-medium transition-colors ${search.tier === id ? "bg-primary/12 text-primary" : "text-muted-foreground hover:text-foreground"}`}
                    >
                      {label}
                    </button>
                  ))}
                </div>
                <Popover>
                  <PopoverTrigger className="flex h-[40px] cursor-pointer items-center gap-2 rounded-[8px] border border-edge bg-card px-4 text-sm font-medium hover:border-primary">
                    <FilterIcon aria-hidden="true" className="size-[16px]" />
                    Filters{filters.length > 0 && ` (${filters.length})`}
                  </PopoverTrigger>
                  <PopoverContent align="end">
                    <PopoverTitle>Filter plugins</PopoverTitle>
                    <div className="mt-3 grid gap-4 text-sm">
                      <label className="grid gap-2">
                        Quality
                        <select
                          className="rounded-md border bg-card p-2"
                          value={search.tier ?? ""}
                          onChange={(e) => {
                            const value = e.target.value;
                            const next: QualityTier | undefined =
                              value === "official" || value === "team" || value === "community"
                                ? value
                                : undefined;
                            change({ tier: next });
                          }}
                        >
                          <option value="">All tiers</option>
                          {QUALITY_TIERS.map(({ id, label }) => (
                            <option key={id} value={id}>
                              {label}
                            </option>
                          ))}
                        </select>
                      </label>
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
                          change({
                            tier: undefined,
                            team: undefined,
                            installed: undefined,
                            restricted: undefined,
                          })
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
                    <option value="popular">{trimmedQuery ? "Best match" : "Most popular"}</option>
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
            {trimmedQuery && !searching && serverSearch.isError && (
              <p role="alert" className="mb-3 text-sm">
                Showing local matches. Ranked search is unavailable.{" "}
                <Button
                  size="sm"
                  variant="ghost"
                  disabled={serverSearch.isFetching}
                  onClick={() => void serverSearch.refetch()}
                >
                  Try again
                </Button>
              </p>
            )}
            <span className="sr-only" role="status">
              {searching || loadingCards
                ? "Loading results"
                : results.length === 1
                  ? "1 result"
                  : `${String(results.length)} results`}
            </span>
            {loadingCards || searching ? (
              <div className="grid gap-5 md:grid-cols-3">
                {[1, 2, 3].map((n) => (
                  <Skeleton key={n} className="h-[220px] rounded-xl" />
                ))}
              </div>
            ) : catalog.isError ? (
              <div role="alert" className="space-y-3 py-12 text-center">
                <p>We couldn’t load the catalog.</p>
                <Button disabled={catalog.isFetching} onClick={() => void catalog.refetch()}>
                  {catalog.isFetching ? "Loading…" : "Try again"}
                </Button>
              </div>
            ) : results.length === 0 ? (
              <div className="space-y-3 py-12 text-center">
                {search.installed && !installed.size ? (
                  agents ? (
                    <p>No plugins installed yet for {agents}.</p>
                  ) : (
                    <TextLink render={<Link to="/installed" />}>
                      Connect your AI agent to install plugins
                    </TextLink>
                  )
                ) : (
                  <p>
                    {!packages.length
                      ? "No plugins are available yet."
                      : trimmedQuery
                        ? "No " +
                          (kind === "skill"
                            ? "skills"
                            : kind === "mcp"
                              ? "MCP servers"
                              : "plugins") +
                          " match “" +
                          trimmedQuery +
                          "”."
                        : "No plugins match these filters."}
                  </p>
                )}
                {packages.length > 0 && (
                  <Link to="/explore" search={{}} className="text-primary underline">
                    Show all plugins
                  </Link>
                )}
              </div>
            ) : (
              <div className="grid gap-5 md:grid-cols-2 lg:grid-cols-3">
                {results.map((pkg) => (
                  <PackageCard
                    key={pkg.id}
                    pkg={pkg}
                    installed={installed.has(pkg.id)}
                    department={department}
                    reason={reasonById.get(pkg.id)}
                    matchedTerms={matchedTermsById.get(pkg.id)}
                    hiding={hidingIds.has(pkg.id)}
                    onDecline={trimmedQuery ? () => handleDecline(pkg) : undefined}
                  />
                ))}
              </div>
            )}
          </>
        )}
      </div>
    </>
  );
}
