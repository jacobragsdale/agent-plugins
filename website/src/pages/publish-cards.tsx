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
} from "@basis/ui";
import type { ReactElement } from "react";

import type { Bump } from "#domain/format.ts";
import type { SkillUpload } from "#domain/skill-upload.ts";

interface PublishFormState {
  readonly space: string;
  readonly name: string;
  readonly packageId: string;
  readonly description: string;
  readonly visibility: string;
  readonly bump: Bump;
  readonly changelog: string;
  readonly tags: string;
  /** Upload a folder or a .zip, the default, or write SKILL.md in the browser. */
  readonly sourceMode: "write" | "upload";
  readonly skillBody: string;
  readonly upload: SkillUpload | null;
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

export { PublishMetadataCard };
export type { PublishFormState };
