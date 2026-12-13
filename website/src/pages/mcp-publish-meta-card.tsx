/* Package metadata card for /publish/mcp and /p/$ns/$pkg/edit-mcp. */

import {
  Badge,
  Card,
  CardContent,
  CardHeader,
  CardTitle,
  Input,
  Label,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@basis/ui";
import type { ReactElement } from "react";

interface McpMetaForm {
  readonly space: string;
  readonly name: string;
  readonly packageId: string;
  readonly description: string;
  readonly tags: string;
  readonly changelog: string;
}

function McpMetaCard({
  isUpdate,
  namespaces,
  activeSpace,
  activePkgId,
  nextVer,
  meta,
  onPatch,
}: {
  readonly isUpdate: boolean;
  readonly namespaces: readonly string[];
  readonly activeSpace: string;
  readonly activePkgId: string;
  readonly nextVer: string;
  readonly meta: McpMetaForm;
  readonly onPatch: (patch: Partial<McpMetaForm>) => void;
}): ReactElement {
  const spaceItems = namespaces.map((ns) => ({ label: ns, value: ns }));

  return (
    <Card>
      <CardHeader>
        <div className="flex items-center justify-between">
          <CardTitle>Package details</CardTitle>
          <Badge variant="outline">v{nextVer}</Badge>
        </div>
      </CardHeader>
      <CardContent>
        <div className="grid grid-cols-1 gap-4 md:grid-cols-2">
          {!isUpdate && (
            <>
              <div className="space-y-2">
                <Label htmlFor="mcp-space">Space</Label>
                <Select
                  items={spaceItems}
                  value={activeSpace}
                  onValueChange={(next) => {
                    if (next !== null) {
                      onPatch({ space: next });
                    }
                  }}
                >
                  <SelectTrigger id="mcp-space" className="w-full">
                    <SelectValue placeholder="Choose space" />
                  </SelectTrigger>
                  <SelectContent>
                    {spaceItems.map((item) => (
                      <SelectItem key={item.value} value={item.value}>
                        {item.label}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              </div>
              <div className="space-y-2">
                <Label htmlFor="mcp-pkg-name">Display name</Label>
                <Input
                  id="mcp-pkg-name"
                  value={meta.name}
                  onChange={(event) => {
                    onPatch({ name: event.target.value });
                  }}
                  placeholder="Warehouse MCP"
                />
              </div>
              <div className="space-y-2">
                <Label htmlFor="mcp-pkg-id">Package ID</Label>
                <Input
                  id="mcp-pkg-id"
                  value={activePkgId}
                  onChange={(event) => {
                    onPatch({ packageId: event.target.value });
                  }}
                  placeholder="warehouse-mcp"
                />
              </div>
            </>
          )}
          <div className="space-y-2">
            <Label htmlFor="mcp-tags">Tags</Label>
            <Input
              id="mcp-tags"
              value={meta.tags}
              onChange={(event) => {
                onPatch({ tags: event.target.value });
              }}
              placeholder="warehouse, analytics, mcp"
            />
          </div>
          <div className="space-y-2 md:col-span-2">
            <Label htmlFor="mcp-desc">Description</Label>
            <Input
              id="mcp-desc"
              value={meta.description}
              onChange={(event) => {
                onPatch({ description: event.target.value });
              }}
              placeholder="What data or tools does this server expose?"
            />
          </div>
          <div className="space-y-2 md:col-span-2">
            <Label htmlFor="mcp-changelog">Changelog</Label>
            <Input
              id="mcp-changelog"
              value={meta.changelog}
              onChange={(event) => {
                onPatch({ changelog: event.target.value });
              }}
              placeholder="Optional release note"
            />
          </div>
        </div>
      </CardContent>
    </Card>
  );
}

export { McpMetaCard };
export type { McpMetaForm };
