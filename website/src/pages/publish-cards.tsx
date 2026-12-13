/* Form cards and body builder for /publish and /p/$ns/$pkg/upload. */

import {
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
  Tabs,
  TabsContent,
  TabsList,
  TabsTrigger,
  Textarea,
} from "@basis/ui";
import { Markdown } from "@basis/ui/markdown";
import type { ReactElement } from "react";

import type { Bump } from "#domain/format.ts";

const loadMermaid = async (): Promise<unknown> => import("mermaid");

interface PublishFormState {
  readonly space: string;
  readonly name: string;
  readonly packageId: string;
  readonly description: string;
  readonly visibility: string;
  readonly bump: Bump;
  readonly changelog: string;
  readonly tags: string;
  readonly sourceMode: "write" | "upload";
  readonly skillBody: string;
  readonly archiveFile: File | null;
}

const visibilityOptions = [
  { label: "Inherit from space", value: "inherit" },
  { label: "Everyone at the firm", value: "public" },
  { label: "Restricted", value: "private" },
] as const;

function PublishMetadataCard({
  isUpdate,
  namespaces,
  activeSpace,
  activePkgId,
  activeDescription,
  form,
  onPatch,
}: {
  readonly isUpdate: boolean;
  readonly namespaces: readonly string[];
  readonly activeSpace: string;
  readonly activePkgId: string;
  readonly activeDescription: string;
  readonly form: PublishFormState;
  readonly onPatch: (patch: Partial<PublishFormState>) => void;
}): ReactElement {
  const spaceItems = namespaces.map((ns) => ({ label: ns, value: ns }));

  return (
    <Card>
      <CardHeader>
        <CardTitle>Package details</CardTitle>
      </CardHeader>
      <CardContent>
        <div className="grid grid-cols-1 gap-4 md:grid-cols-2">
          {!isUpdate && (
            <>
              <div className="space-y-2">
                <Label htmlFor="pub-space">Space</Label>
                <Select
                  items={spaceItems}
                  value={activeSpace}
                  onValueChange={(next) => {
                    if (next !== null) {
                      onPatch({ space: next });
                    }
                  }}
                >
                  <SelectTrigger id="pub-space" className="w-full">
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
                <Label htmlFor="pub-name">Display name</Label>
                <Input
                  id="pub-name"
                  value={form.name}
                  onChange={(event) => {
                    onPatch({ name: event.target.value });
                  }}
                  placeholder="SQL Review"
                />
              </div>
              <div className="space-y-2">
                <Label htmlFor="pub-id">Package ID</Label>
                <Input
                  id="pub-id"
                  value={activePkgId}
                  onChange={(event) => {
                    onPatch({ packageId: event.target.value });
                  }}
                  placeholder="sql-review"
                />
              </div>
            </>
          )}
          <div className="space-y-2">
            <Label htmlFor="pub-visibility">Visibility</Label>
            <Select
              items={visibilityOptions}
              value={form.visibility}
              onValueChange={(next) => {
                if (next !== null) {
                  onPatch({ visibility: next });
                }
              }}
            >
              <SelectTrigger id="pub-visibility" className="w-full">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {visibilityOptions.map((opt) => (
                  <SelectItem key={opt.value} value={opt.value}>
                    {opt.label}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>
          <div className="space-y-2 md:col-span-2">
            <Label htmlFor="pub-desc">Short description</Label>
            <Input
              id="pub-desc"
              value={activeDescription}
              onChange={(event) => {
                onPatch({ description: event.target.value });
              }}
              placeholder="One sentence describing what this skill helps with."
            />
          </div>
        </div>
      </CardContent>
    </Card>
  );
}

function PublishContentCard({
  form,
  onPatch,
}: {
  readonly form: PublishFormState;
  readonly onPatch: (patch: Partial<PublishFormState>) => void;
}): ReactElement {
  return (
    <Card>
      <CardHeader>
        <CardTitle>Skill content</CardTitle>
      </CardHeader>
      <CardContent>
        <Tabs
          value={form.sourceMode}
          onValueChange={(next) => {
            if (next === "write" || next === "upload") {
              onPatch({ sourceMode: next });
            }
          }}
        >
          <TabsList>
            <TabsTrigger value="write">Write SKILL.md</TabsTrigger>
            <TabsTrigger value="upload">Upload .zip archive</TabsTrigger>
          </TabsList>

          <TabsContent value="write">
            <div className="mt-4">
              <Tabs defaultValue="edit">
                <TabsList variant="line">
                  <TabsTrigger value="edit">Markdown source</TabsTrigger>
                  <TabsTrigger value="preview">Preview</TabsTrigger>
                </TabsList>
                <TabsContent value="edit">
                  <div className="mt-3">
                    <Textarea
                      rows={12}
                      aria-label="SKILL.md Markdown body"
                      value={form.skillBody}
                      onChange={(event) => {
                        onPatch({ skillBody: event.target.value });
                      }}
                    />
                  </div>
                </TabsContent>
                <TabsContent value="preview">
                  <div className="mt-3 rounded-md border border-edge p-4">
                    <Markdown content={form.skillBody} diagrams={loadMermaid} headingStart="h2" />
                  </div>
                </TabsContent>
              </Tabs>
            </div>
          </TabsContent>

          <TabsContent value="upload">
            <div className="mt-4 space-y-3">
              <Label htmlFor="pub-archive">Package .zip archive</Label>
              <Input
                id="pub-archive"
                type="file"
                accept=".zip"
                onChange={(event) => {
                  onPatch({ archiveFile: event.target.files?.[0] ?? null });
                }}
              />
              {form.archiveFile !== null && (
                <p className="text-xs text-muted-foreground">Selected: {form.archiveFile.name}</p>
              )}
            </div>
          </TabsContent>
        </Tabs>
      </CardContent>
    </Card>
  );
}

export { PublishContentCard, PublishMetadataCard };
export type { PublishFormState };
