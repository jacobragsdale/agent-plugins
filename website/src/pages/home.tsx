/* Discover's For you tab, the start page: the desktop app's setup when it is not connected, the starter kit
 * recommended for you beside what is shared with you, then a row each of the most used skills and MCP servers. */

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
import type { CatalogPackage, DownloadPlatformView } from "#api/client.ts";
import { StarterKitCard } from "#components/bundle-card.tsx";
import { DiscoverTabs } from "#components/discover-tabs.tsx";
import { PackageCard } from "#components/package-card.tsx";
import { kindLabel, inSection, recommended } from "#domain/catalog.ts";
import { formatBytes } from "#domain/format.ts";

const shelfLimit = 3;
const sharedLimit = 5;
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

/** What is shared with you, as a short list of links: restricted packages a team or a person gave you. */
function SharedList({ items }: { readonly items: readonly CatalogPackage[] }): ReactElement {
  return (
    <Card>
      <CardHeader variant="rule">
        <CardTitle>Shared with you</CardTitle>
        <CardDescription>
          {items.length > sharedLimit
            ? `${String(sharedLimit)} of ${String(items.length)} restricted packages shared with you or your teams`
            : "Restricted packages shared with you or your teams"}
        </CardDescription>
      </CardHeader>
      <CardContent>
        <ul className="divide-y divide-edge">
          {items.slice(0, sharedLimit).map((item) => (
            <li key={item.id} className="flex items-baseline justify-between gap-3 py-2">
              <TextLink
                variant="quiet"
                render={
                  <Link to="/p/$ns/$pkg" params={{ ns: item.namespace, pkg: item.packageId }} />
                }
              >
                {item.name}
              </TextLink>
              <span className="truncate text-xs text-muted-foreground">
                {kindLabel(item)} · {item.teamName ?? item.publisher.displayName}
              </span>
            </li>
          ))}
        </ul>
      </CardContent>
    </Card>
  );
}

function HomePage(): ReactElement {
  const catalogQuery = useCatalog();
  const meQuery = useMe();
  const app = meQuery.data?.data.app ?? null;
  const installedIds = new Set(app?.installed);

  return (
    <Page title="Discover" description="Skills, MCP servers and starter kits from across the firm.">
      <div className="space-y-8">
        <DiscoverTabs current="for-you" />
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
            const shared = doc.packages.filter((item) => item.sharedWithYou);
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
                {(kits.length > 0 || shared.length > 0) && (
                  <div className="grid grid-cols-1 gap-4 lg:grid-cols-3">
                    {kits.slice(0, 1).map((kit) => (
                      <section key={kit.bundle.id} aria-label="Recommended starter kit">
                        <StarterKitCard heading={kit.heading} bundle={kit.bundle} />
                      </section>
                    ))}
                    {shared.length > 0 && (
                      <div className={kits.length > 0 ? "lg:col-span-2" : "lg:col-span-3"}>
                        <SharedList items={shared} />
                      </div>
                    )}
                  </div>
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
