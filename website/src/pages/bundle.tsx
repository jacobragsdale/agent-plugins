import {
  Alert,
  AlertDescription,
  AlertTitle,
  Badge,
  Card,
  CardContent,
  CardHeader,
  CardTitle,
  CopyButton,
  DateTime,
  Page,
  Skeleton,
  SparklesIcon,
} from "@basis/ui";
import { Link } from "@tanstack/react-router";
import type { ReactElement } from "react";

import { useBundle, useMe } from "#api/client.ts";
import { formatComposition, hasSkill, isMcpServer } from "#catalog.ts";
import { PackageCard } from "#components/package-card.tsx";
import { installedOnPrimaryDevice, InstallAction, SetupBanner } from "#components/setup-banner.tsx";

export function BundlePage({
  ns,
  bundleId,
}: {
  readonly ns: string;
  readonly bundleId: string;
}): ReactElement {
  const { data: me, isLoading: setupLoading } = useMe();
  const { data: detail, isLoading, error } = useBundle(ns, bundleId);

  if (isLoading || setupLoading) {
    return (
      <Page title={`${ns}/${bundleId}`}>
        <title>{`${ns}/${bundleId} · Agent Plugins`}</title>
        <div className="space-y-4">
          <Skeleton className="h-24 rounded-md" />
          <div className="grid gap-5 md:grid-cols-2 lg:grid-cols-3">
            {[1, 2, 3].map((n) => (
              <Skeleton key={n} className="h-[220px] rounded-xl" />
            ))}
          </div>
        </div>
      </Page>
    );
  }

  if (error || !detail) {
    return (
      <Page title={`${ns}/${bundleId}`}>
        <title>{`${ns}/${bundleId} · Agent Plugins`}</title>
        <Alert variant="destructive">
          <AlertTitle>Bundle unavailable</AlertTitle>
          <AlertDescription>
            {error instanceof Error
              ? error.message
              : "This bundle does not exist or your role does not grant access to it."}
          </AlertDescription>
        </Alert>
      </Page>
    );
  }

  const installed = installedOnPrimaryDevice(me);
  const visibleMemberIds = detail.packages.map((p) => p.id);
  const memberNames = Object.fromEntries(detail.packages.map((p) => [p.id, p.name]));
  const mcpCount = detail.packages.filter(isMcpServer).length;
  const skillCount = detail.packages.filter(hasSkill).length;
  const publisherName =
    detail.publisher.displayName ?? detail.publisher.account ?? detail.namespace;
  const shareUrl =
    typeof window !== "undefined"
      ? window.location.href
      : `/bundles/${encodeURIComponent(ns)}/${encodeURIComponent(bundleId)}`;

  return (
    <div className="space-y-7">
      <title>{`${detail.name} · Agent Plugins`}</title>
      <SetupBanner />

      <div className="flex flex-wrap items-center gap-5">
        <span
          aria-hidden="true"
          className="grid size-[52px] shrink-0 place-items-center rounded-[12px] bg-primary/10 text-primary"
        >
          <SparklesIcon className="size-6" />
        </span>
        <div className="min-w-[200px] flex-1">
          <div className="flex flex-wrap items-center gap-2.5">
            <h1 className="text-2xl font-bold tracking-heading wrap-anywhere">{detail.name}</h1>
            <Badge variant={detail.lane === "official" ? "info" : "secondary"}>
              {detail.lane === "official" ? "Official bundle" : "Bundle"}
            </Badge>
          </div>
          <p className="mt-1.5 flex flex-wrap items-center gap-x-2 gap-y-1 text-sm text-muted-foreground">
            <span>{publisherName}</span>
            <span aria-hidden="true">·</span>
            <span>{formatComposition(skillCount, mcpCount)}</span>
            {detail.effective === "private" && (
              <>
                <span aria-hidden="true">·</span>
                <span>Limited access</span>
              </>
            )}
          </p>
        </div>
        <div className="flex flex-wrap items-center gap-2.5">
          <CopyButton value={shareUrl} label="Copy share link" />
          <InstallAction
            id={detail.id}
            name={detail.name}
            label="Install bundle"
            kind="bundle"
            memberIds={visibleMemberIds}
            memberNames={memberNames}
          />
        </div>
      </div>

      {detail.description && (
        <p className="max-w-3xl text-base leading-relaxed text-muted-foreground">
          {detail.description}
        </p>
      )}

      {detail.hiddenMembers > 0 && (
        <Alert>
          <AlertTitle>Some items in this bundle require additional team access</AlertTitle>
          <AlertDescription>
            {detail.hiddenMembers === 1
              ? "1 plugin is hidden because you need additional team access."
              : `${String(detail.hiddenMembers)} plugins are hidden because you need additional team access.`}
          </AlertDescription>
        </Alert>
      )}

      <section className="space-y-4">
        <h2 className="text-lg font-semibold">Included plugins ({detail.packages.length})</h2>
        {detail.packages.length === 0 ? (
          <Card className="p-6 text-sm text-muted-foreground">
            No plugins in this bundle are available to your account yet.{" "}
            <Link to="/explore" search={{}} className="text-primary underline">
              Browse all plugins
            </Link>
          </Card>
        ) : (
          <div className="grid gap-5 md:grid-cols-2 lg:grid-cols-3">
            {detail.packages.map((pkg) => (
              <PackageCard
                key={pkg.id}
                pkg={pkg}
                installed={installed.has(pkg.id)}
                department={me?.department}
              />
            ))}
          </div>
        )}
      </section>

      <details className="max-w-md space-y-3">
        <summary className="cursor-pointer text-sm font-medium text-muted-foreground hover:text-foreground">
          About this bundle
        </summary>
        <Card>
          <CardHeader className="pb-2">
            <CardTitle className="text-sm font-semibold">Details</CardTitle>
          </CardHeader>
          <CardContent className="space-y-2 text-xs">
            <div className="flex justify-between gap-4">
              <span className="text-muted-foreground">Bundle ID</span>
              <span className="font-mono">{detail.id}</span>
            </div>
            <div className="flex justify-between gap-4">
              <span className="text-muted-foreground">Updated</span>
              <span>
                <DateTime value={detail.updatedAt} />
              </span>
            </div>
            <div className="flex justify-between gap-4">
              <span className="text-muted-foreground">Updated by</span>
              <span>{detail.updatedBy}</span>
            </div>
            <div className="flex justify-between gap-4">
              <span className="text-muted-foreground">Visibility</span>
              <span className="capitalize">{detail.effective}</span>
            </div>
          </CardContent>
        </Card>
      </details>
    </div>
  );
}
