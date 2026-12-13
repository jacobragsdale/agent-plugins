/* Flat editorial filter rows for /skills and /mcp catalog browsing pages. */

import {
  Button,
  Checkbox,
  InputGroup,
  InputGroupAddon,
  InputGroupInput,
  Label,
  SearchIcon,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  ToggleGroup,
  ToggleGroupItem,
} from "@basis/ui";
import type { ReactElement } from "react";

import type { CatalogQuery, Facet, Section } from "#domain/catalog.ts";

import type { CatalogSearch } from "./catalog-search.ts";

const transportItems = [
  { label: "All transports", value: "__all__" },
  { label: "Streamable HTTP", value: "streamable-http" },
  { label: "Local (stdio)", value: "stdio" },
  { label: "Legacy SSE", value: "sse" },
] as const;

const sortItems = [
  { label: "Most popular", value: "popular" },
  { label: "Recently updated", value: "updated" },
  { label: "Name (A–Z)", value: "name" },
] as const;

function CatalogFilterBar({
  section,
  query,
  teams,
  tags,
  hasApp,
  onUpdate,
}: {
  readonly section: Section;
  readonly query: CatalogQuery;
  readonly teams: readonly Facet[];
  readonly tags: readonly Facet[];
  readonly hasApp: boolean;
  readonly onUpdate: (patch: Partial<CatalogSearch>) => void;
}): ReactElement {
  const teamItems = [
    { label: "All spaces", value: "__all__" },
    ...teams.map((team) => ({ label: `${team.label} (${String(team.count)})`, value: team.value })),
  ];
  const hasActiveFilters =
    query.q !== "" ||
    query.team !== null ||
    query.tag !== null ||
    query.transport !== null ||
    query.installed ||
    query.deprecated;

  return (
    <div className="space-y-3 border-b border-edge pb-4">
      <InputGroup>
        <InputGroupAddon>
          <SearchIcon aria-hidden="true" />
        </InputGroupAddon>
        <InputGroupInput
          type="search"
          aria-label={`Search ${section === "mcp" ? "MCP servers" : "skills"}`}
          placeholder={`Search ${section === "mcp" ? "MCP servers" : "skills"} by name, tag, or team…`}
          value={query.q}
          onChange={(event) => {
            const val = event.target.value;
            onUpdate({ q: val === "" ? undefined : val });
          }}
        />
      </InputGroup>

      <div className="flex flex-wrap items-center gap-3">
        <div className="w-48">
          <Select
            items={teamItems}
            value={query.team ?? "__all__"}
            onValueChange={(val) => {
              onUpdate({ team: val === "__all__" || val === null ? undefined : val });
            }}
          >
            <SelectTrigger className="w-full" aria-label="Filter by space or team">
              <SelectValue placeholder="All spaces" />
            </SelectTrigger>
            <SelectContent>
              {teamItems.map((item) => (
                <SelectItem key={item.value} value={item.value}>
                  {item.label}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>

        {section === "mcp" && (
          <div className="w-48">
            <Select
              items={transportItems}
              value={query.transport ?? "__all__"}
              onValueChange={(val) => {
                onUpdate({
                  transport:
                    val === "stdio" || val === "streamable-http" || val === "sse" ? val : undefined,
                });
              }}
            >
              <SelectTrigger className="w-full" aria-label="Filter by MCP transport">
                <SelectValue placeholder="All transports" />
              </SelectTrigger>
              <SelectContent>
                {transportItems.map((item) => (
                  <SelectItem key={item.value} value={item.value}>
                    {item.label}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>
        )}

        {hasApp && (
          <div className="flex items-center gap-2 text-sm">
            <Checkbox
              id="filter-installed"
              checked={query.installed}
              onCheckedChange={(checked) => {
                onUpdate({ installed: checked ? true : undefined });
              }}
            />
            <Label htmlFor="filter-installed">Installed on my PC</Label>
          </div>
        )}

        <div className="flex items-center gap-2 text-sm">
          <Checkbox
            id="filter-deprecated"
            checked={query.deprecated}
            onCheckedChange={(checked) => {
              onUpdate({ deprecated: checked ? true : undefined });
            }}
          />
          <Label htmlFor="filter-deprecated">Show deprecated</Label>
        </div>

        {hasActiveFilters && (
          <Button
            type="button"
            variant="ghost"
            size="xs"
            onClick={() => {
              onUpdate({
                deprecated: undefined,
                installed: undefined,
                q: undefined,
                sort: undefined,
                tag: undefined,
                team: undefined,
                transport: undefined,
              });
            }}
          >
            Clear filters
          </Button>
        )}

        <div className="ms-auto flex items-center gap-2">
          <Label htmlFor="catalog-sort">Sort</Label>
          <div className="w-44">
            <Select
              items={sortItems}
              value={query.sort}
              onValueChange={(val) => {
                if (val === "popular" || val === "updated" || val === "name") {
                  onUpdate({ sort: val === "popular" ? undefined : val });
                }
              }}
            >
              <SelectTrigger id="catalog-sort" className="w-full" aria-label="Sort packages">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {sortItems.map((item) => (
                  <SelectItem key={item.value} value={item.value}>
                    {item.label}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>
        </div>
      </div>

      {tags.length > 0 && (
        <ToggleGroup
          variant="outline"
          size="sm"
          spacing={1}
          value={query.tag === null ? [] : [query.tag]}
          onValueChange={(next) => {
            const [first] = next;
            onUpdate({ tag: typeof first === "string" ? first : undefined });
          }}
          aria-label="Filter by tag"
          className="flex-wrap"
        >
          {tags.map((tag) => (
            <ToggleGroupItem key={tag.value} value={tag.value}>
              <span>{tag.label}</span>
              <span className="text-muted-foreground tabular-nums">{tag.count}</span>
            </ToggleGroupItem>
          ))}
        </ToggleGroup>
      )}
    </div>
  );
}

export { CatalogFilterBar };
