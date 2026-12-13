/* Catalog browsing page shared by /skills and /mcp with URL-synced filters and incremental Show-more paging. */

import { Button, ButtonLink, Page, QueryState, TypographyEyebrow } from "@basis/ui";
import { Link, useNavigate, useSearch } from "@tanstack/react-router";
import { useState } from "react";
import type { ReactElement } from "react";

import { useCatalog, useMe } from "#api/client.ts";
import { PackageCard } from "#components/package-card.tsx";
import { runAsync } from "#domain/async.ts";
import { isTransport, searchPackages, tagFacets, teamFacets } from "#domain/catalog.ts";
import type { CatalogQuery, Section } from "#domain/catalog.ts";

import { CatalogFilterBar } from "./catalog-filters.tsx";
import { catalogSearchSchema } from "./catalog-search.ts";
import type { CatalogSearch } from "./catalog-search.ts";

const pageSize = 60;

function toQuery(rawSearch: unknown): CatalogQuery {
  const parsed = catalogSearchSchema.safeParse(rawSearch);
  const search = parsed.success ? parsed.data : {};
  return {
    deprecated: search.deprecated ?? false,
    installed: search.installed ?? false,
    q: search.q ?? "",
    sort: search.sort ?? "popular",
    tag: search.tag ?? null,
    team: search.team ?? null,
    transport: isTransport(search.transport) ? search.transport : null,
  };
}

function resultCountLabel(section: Section, count: number): string {
  if (section === "mcp") {
    return count === 1 ? "MCP server" : "MCP servers";
  }
  return count === 1 ? "skill" : "skills";
}

function CatalogSectionPage({ section }: { readonly section: Section }): ReactElement {
  const catalogQuery = useCatalog();
  const meQuery = useMe();
  const query = toQuery(useSearch({ strict: false }));
  const navigate = useNavigate();
  const [limit, setLimit] = useState(pageSize);
  const installedList = meQuery.data?.data.app?.installed ?? null;
  const installedSet = new Set(installedList);

  const updateSearch = (patch: Partial<CatalogSearch>): void => {
    setLimit(pageSize);
    runAsync(async () =>
      navigate({
        replace: true,
        search: (prev: Record<string, unknown>) => ({ ...prev, ...patch }),
        to: section === "mcp" ? "/mcp" : "/skills",
      }),
    );
  };

  return (
    <Page
      title={section === "mcp" ? "MCP Servers" : "Skills"}
      description={
        section === "mcp"
          ? "Connect AI assistants to internal services and approved local tools."
          : "Reusable instructions, workflows, and domain expertise for AI coding assistants."
      }
      actions={
        <ButtonLink
          size="sm"
          render={<Link to={section === "mcp" ? "/publish/mcp" : "/publish"} />}
        >
          {section === "mcp" ? "Publish MCP server" : "Publish skill"}
        </ButtonLink>
      }
    >
      <QueryState
        query={catalogQuery}
        isEmpty={(result) => result.data.packages.length === 0}
        emptyTitle={section === "mcp" ? "No MCP servers yet" : "No skills yet"}
        emptyDescription="Publish the first package to populate this catalog."
      >
        {(result) => {
          const allPackages = result.data.packages;
          const matches = searchPackages({
            installed: installedList,
            packages: allPackages,
            query,
            section,
          });
          const visible = matches.slice(0, limit);

          return (
            <div className="space-y-4">
              <CatalogFilterBar
                section={section}
                query={query}
                teams={teamFacets(allPackages, section)}
                tags={tagFacets(allPackages, section)}
                hasApp={installedList !== null}
                onUpdate={updateSearch}
              />
              <TypographyEyebrow>
                {String(matches.length)} {resultCountLabel(section, matches.length)}
                {visible.length < matches.length ? ` · showing ${String(visible.length)}` : ""}
              </TypographyEyebrow>
              {visible.length === 0 ? (
                <p className="py-8 text-center text-sm text-muted-foreground">
                  No packages match your current filters.
                </p>
              ) : (
                <div className="grid grid-cols-1 gap-4 md:grid-cols-2 lg:grid-cols-3">
                  {visible.map((item) => (
                    <PackageCard key={item.id} item={item} installed={installedSet.has(item.id)} />
                  ))}
                </div>
              )}
              {matches.length > limit && (
                <div className="flex justify-center">
                  <Button
                    type="button"
                    variant="outline"
                    onClick={() => {
                      setLimit((current) => current + pageSize);
                    }}
                  >
                    Show more ({String(matches.length - limit)} remaining)
                  </Button>
                </div>
              )}
            </div>
          );
        }}
      </QueryState>
    </Page>
  );
}

function SkillsPage(): ReactElement {
  return <CatalogSectionPage section="skill" />;
}

function McpPage(): ReactElement {
  return <CatalogSectionPage section="mcp" />;
}

export { McpPage, SkillsPage };
