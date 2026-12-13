/* Bundles catalog page (/bundles): starter kits + deduplicated searchable bundles list. */

import {
  ButtonLink,
  InputGroup,
  InputGroupAddon,
  InputGroupInput,
  Page,
  QueryState,
  SearchIcon,
  SectionHeader,
} from "@basis/ui";
import { Link } from "@tanstack/react-router";
import { useState } from "react";
import type { ReactElement } from "react";

import { useCatalog } from "#api/client.ts";
import { BundleCard, StarterKitCard } from "#components/bundle-card.tsx";
import { DiscoverTabs } from "#components/discover-tabs.tsx";
import { recommended, searchBundles } from "#domain/catalog.ts";

function BundlesPage(): ReactElement {
  const catalogQuery = useCatalog();
  const [search, setSearch] = useState("");

  return (
    <Page
      title="Discover"
      description="Bundles install a curated group of skills and MCP servers in one click."
      actions={
        <ButtonLink variant="outline" size="sm" render={<Link to="/bundles/new" />}>
          New bundle
        </ButtonLink>
      }
    >
      <div className="mb-6">
        <DiscoverTabs current="bundles" />
      </div>
      <QueryState
        query={catalogQuery}
        isEmpty={(result) => result.data.bundles.length === 0}
        emptyTitle="No bundles yet"
        emptyDescription="Create a bundle to group skills and MCP servers for your team."
      >
        {(result) => {
          const kits = recommended(result.data);
          const kitIds = new Set(kits.map((kit) => kit.bundle.id));
          const searching = search.trim() !== "";
          const remaining = searching
            ? searchBundles(result.data.bundles, search)
            : result.data.bundles.filter((bundle) => !kitIds.has(bundle.id));

          return (
            <div className="space-y-10">
              {kits.length > 0 && !searching && (
                <section aria-label="Recommended starter kits" className="space-y-3">
                  <SectionHeader title="Starter kits" />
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

              {(remaining.length > 0 || searching) && (
                <section aria-label="All bundles" className="space-y-3">
                  <SectionHeader
                    title={kits.length > 0 && !searching ? "More bundles" : "All bundles"}
                    count={remaining.length}
                  />
                  <div className="max-w-md">
                    <InputGroup>
                      <InputGroupAddon>
                        <SearchIcon aria-hidden="true" />
                      </InputGroupAddon>
                      <InputGroupInput
                        type="search"
                        aria-label="Search bundles"
                        placeholder="Search bundles by name, description, or member…"
                        value={search}
                        onChange={(event) => {
                          setSearch(event.target.value);
                        }}
                      />
                    </InputGroup>
                  </div>
                  {remaining.length === 0 ? (
                    <p className="text-sm text-muted-foreground">No bundles match your search.</p>
                  ) : (
                    <div className="grid grid-cols-1 gap-4 md:grid-cols-2 lg:grid-cols-3">
                      {remaining.map((bundle) => (
                        <BundleCard key={bundle.id} bundle={bundle} />
                      ))}
                    </div>
                  )}
                </section>
              )}
            </div>
          );
        }}
      </QueryState>
    </Page>
  );
}

export { BundlesPage };
