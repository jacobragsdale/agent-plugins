/* Portal Home page: editorial layout with contextual desktop installer, starter kits, shared items, and popular shelves. */

import {
  Badge,
  ButtonLink,
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
  CopyButton,
  DownloadIcon,
  Page,
  QueryState,
  SectionHeader,
  TextLink,
} from "@basis/ui";
import { Link } from "@tanstack/react-router";
import type { ReactElement } from "react";

import { useCatalog, useDownloadsManifest, useMe } from "#api/client.ts";
import type { DownloadPlatformView } from "#api/client.ts";
import { StarterKitCard } from "#components/bundle-card.tsx";
import { PackageCard } from "#components/package-card.tsx";
import { inSection, recommended } from "#domain/catalog.ts";
import { formatBytes } from "#domain/format.ts";

const shelfLimit = 6;
const shortShaLength = 12;

function detectOs(): "windows" | "linux" | null {
  const agent = globalThis.navigator?.userAgent.toLowerCase() ?? "";
  if (agent.includes("windows")) {
    return "windows";
  }
  return agent.includes("linux") && !agent.includes("android") ? "linux" : null;
}

function encodeReleaseHref(file: string): string {
  return `/downloads/${file
    .split("/")
    .map((segment) => encodeURIComponent(segment))
    .join("/")}`;
}

function PlatformRow({
  platform,
  currentOs,
}: {
  readonly platform: DownloadPlatformView;
  readonly currentOs: "windows" | "linux" | null;
}): ReactElement {
  const isThisPc = currentOs !== null && platform.id === currentOs;
  const href = platform.file === null ? null : encodeReleaseHref(platform.file);

  return (
    <div className="flex flex-wrap items-center justify-between gap-3 py-2">
      <div className="space-y-1">
        <div className="flex items-center gap-2">
          <span className="text-sm font-medium">{platform.name}</span>
          {isThisPc && <Badge variant="info">This PC</Badge>}
          <span className="text-xs text-muted-foreground">
            {platform.format} · {platform.architecture}
          </span>
        </div>
        <div className="flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
          {platform.sizeBytes !== null && <span>{formatBytes(platform.sizeBytes)}</span>}
          {platform.sha256 !== null && (
            <span className="inline-flex items-center gap-1 font-mono">
              SHA-256: {platform.sha256.slice(0, shortShaLength)}…
              <CopyButton
                value={platform.sha256}
                label={`Copy ${platform.name} SHA-256`}
                size="icon-xs"
                variant="ghost"
              />
            </span>
          )}
        </div>
      </div>
      {href !== null && (
        <ButtonLink href={href} variant={isThisPc ? "default" : "outline"} size="sm">
          <DownloadIcon aria-hidden="true" />
          <span>Download</span>
        </ButtonLink>
      )}
    </div>
  );
}

function DownloadSection({
  installedVersion,
}: {
  readonly installedVersion: string | null;
}): ReactElement | null {
  const manifest = useDownloadsManifest();
  const release = manifest.data?.data.release;
  const currentOs = detectOs();

  if (installedVersion !== null) {
    return (
      <section
        id="download"
        aria-label="Desktop app status"
        className="flex flex-wrap items-center justify-between gap-3 border-t border-edge pt-4 text-sm text-muted-foreground"
      >
        <span>
          Desktop app <span className="font-mono text-foreground">v{installedVersion}</span>{" "}
          connected
          {release !== null && release !== undefined ? ` · Latest release v${release.version}` : ""}
        </span>
        <TextLink render={<Link to="/help/$topic" params={{ topic: "getting-started" }} />}>
          Setup guide
        </TextLink>
      </section>
    );
  }

  if (release === null || release === undefined || release.platforms.length === 0) {
    return null;
  }

  return (
    <section id="download" aria-label="Download desktop app">
      <Card>
        <CardHeader variant="rule">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div>
              <CardTitle>Get Agent Plugins for your PC</CardTitle>
              <CardDescription>
                One-click installs, automatic updates, and MCP bridge sign-in (v{release.version}).
              </CardDescription>
            </div>
            <ButtonLink
              variant="outline"
              size="sm"
              render={<Link to="/help/$topic" params={{ topic: "getting-started" }} />}
            >
              Setup guide
            </ButtonLink>
          </div>
        </CardHeader>
        <CardContent>
          <div className="divide-y divide-edge">
            {release.platforms.map((platform) => (
              <PlatformRow key={platform.id} platform={platform} currentOs={currentOs} />
            ))}
          </div>
        </CardContent>
      </Card>
    </section>
  );
}

function HomePage(): ReactElement {
  const catalogQuery = useCatalog();
  const meQuery = useMe();
  const app = meQuery.data?.data.app ?? null;
  const installedIds = new Set(app?.installed);

  return (
    <Page
      eyebrow="Internal marketplace"
      title="Agent Plugins Marketplace"
      description="Discover, inspect, and install skills, MCP servers, and starter kits across the firm."
      actions={
        <div className="flex items-center gap-2">
          <ButtonLink variant="outline" size="sm" render={<Link to="/publish/mcp" />}>
            Publish MCP server
          </ButtonLink>
          <ButtonLink size="sm" render={<Link to="/publish" />}>
            Publish skill
          </ButtonLink>
        </div>
      }
    >
      <div className="space-y-10">
        {app === null && <DownloadSection installedVersion={null} />}
        <QueryState
          query={catalogQuery}
          isEmpty={(result) =>
            result.data.packages.length === 0 && result.data.bundles.length === 0
          }
          emptyTitle="The marketplace is empty"
          emptyDescription="Publish the first skill or MCP server to get started."
        >
          {(result) => {
            const doc = result.data;
            const kits = recommended(doc);
            const shared = doc.packages.filter((item) => item.sharedWithYou).slice(0, shelfLimit);
            const popularSkills = doc.packages
              .filter((item) => inSection(item, "skill") && item.deprecated === null)
              .toSorted((left, right) => right.activeUsers - left.activeUsers)
              .slice(0, shelfLimit);
            const popularMcp = doc.packages
              .filter((item) => inSection(item, "mcp") && item.deprecated === null)
              .toSorted((left, right) => right.activeUsers - left.activeUsers)
              .slice(0, shelfLimit);

            return (
              <div className="space-y-10">
                {kits.length > 0 && (
                  <section aria-label="Recommended starter kits" className="space-y-3">
                    <SectionHeader
                      title="Starter kits"
                      description="Curated bundles for your team and first-day onboarding."
                      actions={
                        <ButtonLink variant="link" size="sm" render={<Link to="/bundles" />}>
                          All bundles
                        </ButtonLink>
                      }
                    />
                    <div className="grid grid-cols-1 gap-4 md:grid-cols-2 lg:grid-cols-3">
                      {kits.map((kit) => (
                        <StarterKitCard
                          key={kit.bundle.id}
                          heading={kit.heading}
                          bundle={kit.bundle}
                        />
                      ))}
                    </div>
                  </section>
                )}

                {shared.length > 0 && (
                  <section aria-label="Shared with you" className="space-y-3">
                    <SectionHeader
                      title="Shared with you"
                      count={shared.length}
                      description="Restricted packages shared directly with you or your teams."
                    />
                    <div className="grid grid-cols-1 gap-4 md:grid-cols-2 lg:grid-cols-3">
                      {shared.map((item) => (
                        <PackageCard
                          key={item.id}
                          item={item}
                          installed={installedIds.has(item.id)}
                        />
                      ))}
                    </div>
                  </section>
                )}

                {popularSkills.length > 0 && (
                  <section aria-label="Popular skills" className="space-y-3">
                    <SectionHeader
                      title="Popular skills"
                      actions={
                        <ButtonLink variant="link" size="sm" render={<Link to="/skills" />}>
                          Browse all skills
                        </ButtonLink>
                      }
                    />
                    <div className="grid grid-cols-1 gap-4 md:grid-cols-2 lg:grid-cols-3">
                      {popularSkills.map((item) => (
                        <PackageCard
                          key={item.id}
                          item={item}
                          installed={installedIds.has(item.id)}
                        />
                      ))}
                    </div>
                  </section>
                )}

                {popularMcp.length > 0 && (
                  <section aria-label="Popular MCP servers" className="space-y-3">
                    <SectionHeader
                      title="Popular MCP servers"
                      actions={
                        <ButtonLink variant="link" size="sm" render={<Link to="/mcp" />}>
                          Browse all MCP servers
                        </ButtonLink>
                      }
                    />
                    <div className="grid grid-cols-1 gap-4 md:grid-cols-2 lg:grid-cols-3">
                      {popularMcp.map((item) => (
                        <PackageCard
                          key={item.id}
                          item={item}
                          installed={installedIds.has(item.id)}
                        />
                      ))}
                    </div>
                  </section>
                )}
              </div>
            );
          }}
        </QueryState>
        {app !== null && <DownloadSection installedVersion={app.version} />}
      </div>
    </Page>
  );
}

export { HomePage };
