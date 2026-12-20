import {
  Badge,
  CheckCircle2Icon,
  CheckIcon,
  ChartColumnIcon,
  ClockIcon,
  LandmarkIcon,
  SparklesIcon,
  UsersIcon,
} from "@basis/ui";
import { Link } from "@tanstack/react-router";
import type { ReactElement } from "react";

import type { CatalogPackage, MatchedTerm, QualityTier } from "#api/client.ts";
import { isMcpServer, isMixedPackage, publisher, qualityTierOf } from "#catalog.ts";
import { InstallAction } from "./setup-banner.tsx";

export function shouldShowPublisher(
  pkg: Pick<CatalogPackage, "namespace" | "teamName" | "publisher">,
  tier: QualityTier,
): boolean {
  const label = publisher(pkg).trim();
  if (!label) return false;
  if (tier === "official" && label.toLowerCase() === "official") return false;
  return true;
}

export function QualityTierBadge({
  tier,
  teamVerified = false,
  directoryLinked = false,
  verbose = false,
}: {
  readonly tier: QualityTier;
  readonly teamVerified?: boolean | undefined;
  readonly directoryLinked?: boolean | undefined;
  readonly verbose?: boolean | undefined;
}): ReactElement {
  if (tier === "official") {
    return (
      <Badge variant="info" dot>
        Official
      </Badge>
    );
  }
  if (tier === "team") {
    if (teamVerified) {
      return (
        <Badge variant="secondary" className="gap-1" title="Team-Verified (admin verified)">
          <CheckCircle2Icon className="size-3" aria-hidden="true" />
          {verbose ? (
            "Team-Verified"
          ) : (
            <>
              <span aria-hidden="true">Team</span>
              <span className="sr-only">Team-Verified</span>
            </>
          )}
        </Badge>
      );
    }
    if (directoryLinked) {
      return (
        <Badge variant="outline" title="Linked to a directory group (not yet admin-verified)">
          {verbose ? "Directory linked" : "Team · Directory linked"}
        </Badge>
      );
    }
    return <Badge variant="secondary">Team</Badge>;
  }
  return <Badge variant="outline">Community</Badge>;
}

export function PluginIcon({
  pkg,
}: {
  readonly pkg: Pick<CatalogPackage, "name" | "tags" | "kind" | "mcpServers">;
}): ReactElement {
  const terms = [pkg.name, ...pkg.tags].join(" ").toLowerCase();
  const server = isMcpServer(pkg);
  const [color, icon] = /ticket|jira|issue/u.test(terms)
    ? [
        "bg-[#e6efff] text-[#2b58b1] dark:text-[#93b7ff]",
        <svg key="ticket" viewBox="0 0 24 24" fill="currentColor">
          <path d="M3 4h18v17h-4V9H3z" opacity=".5" />
          <path d="M3 10h13v11h-4v-7H3z" />
          <path d="M3 15h8v6H7z" opacity=".75" />
        </svg>,
      ]
    : /warehouse|analytics/u.test(terms)
      ? ["bg-[#e6f0fa] text-[#295d87] dark:text-[#9fc9ed]", <LandmarkIcon key="warehouse" />]
      : /sql|database/u.test(terms)
        ? [
            "bg-[#eeedfb] text-[#5752a4] dark:text-[#bbb5fc]",
            <svg key="sql" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.9">
              <ellipse cx="12" cy="5" rx="8" ry="3" />
              <path d="M4 5v14c0 4 16 4 16 0V5M4 12c0 4 16 4 16 0" />
            </svg>,
          ]
        : /pricing|audit|report|finance/u.test(terms)
          ? ["bg-[#e0f1ed] text-[#1b6959] dark:text-[#8adcc3]", <ChartColumnIcon key="chart" />]
          : /triage|overnight|schedule/u.test(terms)
            ? ["bg-[#f8efde] text-[#875721] dark:text-[#efc67e]", <ClockIcon key="clock" />]
            : server
              ? ["bg-[#e6f0fa] text-[#295d87] dark:text-[#9fc9ed]", <PlugIcon key="plug" />]
              : ["bg-[#eeedfb] text-[#5752a4] dark:text-[#bbb5fc]", <SparklesIcon key="spark" />];
  return (
    <span
      aria-hidden="true"
      className={`grid size-[46px] shrink-0 place-items-center rounded-[10px] dark:bg-current/10 [&_svg]:size-[25px] ${color}`}
    >
      {icon}
    </span>
  );
}

export function PlugIcon({ className }: { readonly className?: string } = {}): ReactElement {
  return (
    <svg
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="2"
      strokeLinecap="round"
      aria-hidden="true"
      className={className}
    >
      <path d="M9 3v5m6-5v5M4 8h16M6 8v4a6 6 0 0 0 12 0V8m-6 10v4" />
    </svg>
  );
}

export function PackageCard({
  pkg,
  installed,
  department,
  reason,
  matchedTerms,
  onDecline,
  hiding = false,
}: {
  readonly pkg: CatalogPackage;
  readonly installed: boolean;
  readonly department?: string | null | undefined;
  readonly reason?: string | null | undefined;
  readonly matchedTerms?: readonly MatchedTerm[] | undefined;
  readonly onDecline?: (() => void) | undefined;
  readonly hiding?: boolean | undefined;
}): ReactElement {
  const server = isMcpServer(pkg);
  const mixed = isMixedPackage(pkg);
  const tier = qualityTierOf(pkg);
  const peerCount =
    pkg.peerUsersInDepartment != null && pkg.peerUsersInDepartment >= 5
      ? pkg.peerUsersInDepartment
      : null;
  const distinctTerms = matchedTerms
    ? [...new Map(matchedTerms.map((t) => [`${t.field}:${t.term}`, t])).values()].slice(0, 4)
    : [];

  return (
    <article className="relative flex flex-col gap-3.5 rounded-[12px] border border-edge/85 bg-card p-[22px] transition-shadow hover:border-primary/40 hover:shadow-[0_6px_22px_#1e396510]">
      <div className="flex items-start gap-[14px]">
        <PluginIcon pkg={pkg} />
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-center gap-2">
            <h3 className="text-[17px] leading-snug font-semibold tracking-[-0.025em] wrap-anywhere">
              <Link
                to="/p/$ns/$pkg"
                params={{ ns: pkg.namespace, pkg: pkg.packageId }}
                className="after:absolute after:inset-0 after:rounded-[12px] focus-visible:after:ring-2 focus-visible:after:ring-primary"
              >
                {pkg.name}
              </Link>
            </h3>
            <QualityTierBadge
              tier={tier}
              teamVerified={pkg.teamVerified}
              directoryLinked={pkg.directoryLinked}
            />
          </div>
          {shouldShowPublisher(pkg, tier) && (
            <p className="mt-1 text-[13px] text-muted-foreground">{publisher(pkg)}</p>
          )}
        </div>
      </div>
      <p className="line-clamp-3 text-[14.5px] leading-[1.55] text-muted-foreground">
        {pkg.summary || pkg.description}
      </p>
      {(peerCount !== null || reason || distinctTerms.length > 0) && (
        <div className="flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
          {peerCount !== null && (
            <span className="inline-flex items-center gap-1.5">
              <UsersIcon className="size-3.5 shrink-0" aria-hidden="true" />
              Used by {peerCount} in {department ?? "your department"}
            </span>
          )}
          {reason && (
            <span className="rounded-md bg-primary/8 px-2 py-0.5 font-medium text-primary">
              {reason}
            </span>
          )}
          {distinctTerms.map((m) => (
            <span
              key={`${m.field}:${m.term}`}
              className="rounded-md border border-edge/70 bg-muted/40 px-1.5 py-0.5 font-mono text-[11px]"
              title={`Matched ${m.field}`}
            >
              {m.field}: {m.term}
            </span>
          ))}
        </div>
      )}
      <div className="mt-auto flex flex-wrap items-center justify-between gap-2 pt-2 text-[13px] font-medium">
        <span className="flex items-center gap-1.5 text-muted-foreground [&_svg]:size-[16px]">
          {server ? <PlugIcon /> : <SparklesIcon aria-hidden="true" />}
          {mixed ? "Skill + MCP" : server ? "MCP server" : "Skill"}
          {pkg.restricted && <span className="text-xs">· Restricted</span>}
        </span>
        <div className="relative z-10 flex min-w-0 flex-wrap items-center gap-2">
          {onDecline && !installed && (
            <button
              type="button"
              disabled={hiding}
              onClick={onDecline}
              className="cursor-pointer rounded-md px-2 py-1 text-xs text-muted-foreground hover:bg-muted hover:text-foreground disabled:cursor-default disabled:opacity-50"
              aria-label={`Hide ${pkg.name} from suggestions and search`}
              title="Hide from suggestions and search. Restore in My setup."
            >
              {hiding ? "Hiding…" : "Hide"}
            </button>
          )}
          {installed ? (
            <Link
              to="/installed"
              className="flex h-[35px] items-center gap-1.5 text-success hover:underline"
            >
              <CheckIcon className="size-4" aria-hidden="true" />
              Installed
            </Link>
          ) : (
            <InstallAction id={pkg.id} name={pkg.name} />
          )}
        </div>
      </div>
    </article>
  );
}
