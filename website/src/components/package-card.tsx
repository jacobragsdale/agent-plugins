import { CheckIcon, ChartColumnIcon, ClockIcon, LandmarkIcon, SparklesIcon } from "@basis/ui";
import { Link } from "@tanstack/react-router";
import type { ReactElement } from "react";

import type { CatalogPackage } from "#api/client.ts";
import { isMcpServer, publisher } from "#catalog.ts";
import { InstallAction } from "./setup-banner.tsx";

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

function PlugIcon(): ReactElement {
  return (
    <svg
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="2"
      strokeLinecap="round"
      aria-hidden="true"
    >
      <path d="M9 3v5m6-5v5M4 8h16M6 8v4a6 6 0 0 0 12 0V8m-6 10v4" />
    </svg>
  );
}

export function PackageCard({
  pkg,
  installed,
}: {
  readonly pkg: CatalogPackage;
  readonly installed: boolean;
}): ReactElement {
  const server = isMcpServer(pkg);
  return (
    <article className="relative flex flex-col gap-4 rounded-[12px] border border-edge/85 bg-card p-[22px] transition-shadow hover:border-primary/40 hover:shadow-[0_6px_22px_#1e396510]">
      <div className="flex items-center gap-[14px]">
        <PluginIcon pkg={pkg} />
        <div className="min-w-0">
          <h2 className="text-[17px] leading-snug font-semibold tracking-[-0.025em] wrap-anywhere">
            <Link
              to="/p/$ns/$pkg"
              params={{ ns: pkg.namespace, pkg: pkg.packageId }}
              className="after:absolute after:inset-0 after:rounded-[12px] focus-visible:after:ring-2 focus-visible:after:ring-primary"
            >
              {pkg.name}
            </Link>
          </h2>
          <p className="mt-1 text-[13px] text-muted-foreground">{publisher(pkg)}</p>
        </div>
      </div>
      <p className="line-clamp-3 text-[14.5px] leading-[1.55] text-muted-foreground">
        {pkg.description}
      </p>
      <div className="mt-auto flex flex-wrap items-center justify-between gap-2 pt-2 text-[13px] font-medium">
        <span className="flex items-center gap-1.5 text-muted-foreground [&_svg]:size-[16px]">
          {server ? <PlugIcon /> : <SparklesIcon aria-hidden="true" />}
          {server ? "MCP server" : "Skill"}
          {pkg.restricted && <span className="text-xs">· Restricted</span>}
        </span>
        <div className="relative">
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
