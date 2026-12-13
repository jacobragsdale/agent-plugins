/* The skill's files on /publish: a folder or a .zip, dropped or picked, with writing SKILL.md in the browser as the
 * fallback for someone with no files yet. */

import {
  Alert,
  AlertDescription,
  AlertTitle,
  Button,
  Card,
  CardContent,
  CardHeader,
  CardTitle,
  Empty,
  EmptyContent,
  EmptyDescription,
  EmptyHeader,
  EmptyMedia,
  EmptyTitle,
  Tabs,
  TabsContent,
  TabsList,
  TabsTrigger,
  Textarea,
  UploadIcon,
} from "@basis/ui";
import { Markdown } from "@basis/ui/markdown";
import { useRef, useState } from "react";
import type { DragEvent, ReactElement } from "react";

import { runAsync } from "#domain/async.ts";
import { formatBytes, parseSkillMd } from "#domain/format.ts";
import { droppedUpload, folderUpload, skillMdOf, totalBytes } from "#domain/skill-upload.ts";
import type { SkillUpload } from "#domain/skill-upload.ts";

import type { PublishFormState } from "./publish-cards.tsx";

const loadMermaid = async (): Promise<unknown> => import("mermaid");
const listedFiles = 12;

/** "sql-review" as "Sql review", the display name a folder's SKILL.md suggests. */
function displayNameOf(slug: string): string {
  const words = slug.replaceAll(/[-_]+/gu, " ").trim();
  return words.charAt(0).toUpperCase() + words.slice(1);
}

function UploadSummary({
  upload,
  onClear,
}: {
  readonly upload: SkillUpload;
  readonly onClear: () => void;
}): ReactElement {
  const missingSkillMd = upload.kind === "folder" && skillMdOf(upload.files) === undefined;
  const title = upload.kind === "folder" ? `${upload.folder}/` : upload.file.name;
  const count = upload.kind === "folder" ? `${String(upload.files.length)} files · ` : "";
  return (
    <div className="space-y-3">
      <div className="flex items-center justify-between gap-3 rounded-md border border-edge p-3">
        <div className="min-w-0">
          <p className="truncate text-sm font-medium">{title}</p>
          <p className="text-xs text-muted-foreground">
            {count}
            {formatBytes(totalBytes(upload))}
            {upload.kind === "zip" && " · run a dry-run check to see its files"}
          </p>
        </div>
        <Button type="button" variant="outline" size="sm" onClick={onClear}>
          Choose another
        </Button>
      </div>
      {missingSkillMd && (
        <Alert variant="destructive">
          <AlertTitle>No SKILL.md in this folder</AlertTitle>
          <AlertDescription>
            Pick the skill&apos;s own folder, with SKILL.md at its top, or a package folder holding
            skills/NAME/SKILL.md.
          </AlertDescription>
        </Alert>
      )}
      {upload.kind === "folder" && (
        <ul className="space-y-1 font-mono text-xs text-muted-foreground">
          {upload.files.slice(0, listedFiles).map(({ file, path }) => (
            <li key={path} className="flex justify-between gap-4">
              <span className="truncate">{path}</span>
              <span>{formatBytes(file.size)}</span>
            </li>
          ))}
          {upload.files.length > listedFiles && (
            <li>and {String(upload.files.length - listedFiles)} more</li>
          )}
        </ul>
      )}
    </div>
  );
}

function DropZone({ onPick }: { readonly onPick: (upload: SkillUpload) => void }): ReactElement {
  const folderInput = useRef<HTMLInputElement>(null);
  const zipInput = useRef<HTMLInputElement>(null);
  const [problem, setProblem] = useState<string | null>(null);

  const onDrop = (event: DragEvent<HTMLDivElement>): void => {
    event.preventDefault();
    const { items } = event.dataTransfer;
    runAsync(async () => {
      const upload = await droppedUpload(items);
      setProblem(upload === null ? "Drop one folder or one .zip file." : null);
      if (upload !== null) {
        onPick(upload);
      }
    });
  };

  return (
    <div
      onDragOver={(event) => {
        event.preventDefault();
      }}
      onDrop={onDrop}
    >
      <Empty variant="outline">
        <EmptyHeader>
          <EmptyMedia>
            <UploadIcon aria-hidden="true" />
          </EmptyMedia>
          <EmptyTitle>Drop your skill&apos;s folder or .zip here</EmptyTitle>
          <EmptyDescription>
            The folder with SKILL.md at its top, and any scripts, references or examples beside it.
          </EmptyDescription>
        </EmptyHeader>
        <EmptyContent>
          <div className="flex gap-2">
            <Button type="button" onClick={() => folderInput.current?.click()}>
              Choose folder
            </Button>
            <Button type="button" variant="outline" onClick={() => zipInput.current?.click()}>
              Choose .zip
            </Button>
          </div>
          {problem !== null && <p className="text-sm text-destructive">{problem}</p>}
        </EmptyContent>
      </Empty>
      <input
        ref={(input) => {
          folderInput.current = input;
          input?.setAttribute("webkitdirectory", "");
        }}
        type="file"
        hidden
        aria-label="Skill folder"
        onChange={(event) => {
          const files = [...(event.target.files ?? [])];
          const upload = folderUpload(
            files.map((file) => ({ file, path: file.webkitRelativePath })),
          );
          setProblem(upload === null ? "That folder holds no files." : null);
          if (upload !== null) {
            onPick(upload);
          }
          event.target.value = "";
        }}
      />
      <input
        ref={zipInput}
        type="file"
        accept=".zip"
        hidden
        aria-label="Skill .zip archive"
        onChange={(event) => {
          const file = event.target.files?.[0];
          if (file !== undefined) {
            setProblem(null);
            onPick({ file, kind: "zip" });
          }
          event.target.value = "";
        }}
      />
    </div>
  );
}

function WriteSkill({
  form,
  onPatch,
}: {
  readonly form: PublishFormState;
  readonly onPatch: (patch: Partial<PublishFormState>) => void;
}): ReactElement {
  return (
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
  );
}

function SourceBody({
  form,
  onPatch,
  onPick,
}: {
  readonly form: PublishFormState;
  readonly onPatch: (patch: Partial<PublishFormState>) => void;
  readonly onPick: (upload: SkillUpload) => void;
}): ReactElement {
  if (form.sourceMode === "write") {
    return <WriteSkill form={form} onPatch={onPatch} />;
  }
  if (form.upload === null) {
    return <DropZone onPick={onPick} />;
  }
  return (
    <UploadSummary
      upload={form.upload}
      onClear={() => {
        onPatch({ upload: null });
      }}
    />
  );
}

function PublishSourceCard({
  form,
  onPatch,
}: {
  readonly form: PublishFormState;
  readonly onPatch: (patch: Partial<PublishFormState>) => void;
}): ReactElement {
  const pick = (upload: SkillUpload): void => {
    const skill = upload.kind === "folder" ? skillMdOf(upload.files) : undefined;
    if (skill === undefined) {
      onPatch({ upload });
      return;
    }
    runAsync(async () => {
      const parsed = parseSkillMd(await skill.file.text());
      onPatch({
        upload,
        ...(form.name === "" && parsed !== null && parsed.name !== ""
          ? { name: displayNameOf(parsed.name), packageId: parsed.name }
          : {}),
        ...(form.description === "" && parsed !== null && parsed.description !== ""
          ? { description: parsed.description }
          : {}),
      });
    });
  };

  const writing = form.sourceMode === "write";
  return (
    <Card>
      <CardHeader>
        <CardTitle>{writing ? "Write SKILL.md" : "Skill files"}</CardTitle>
      </CardHeader>
      <CardContent>
        <div className="space-y-4">
          <SourceBody form={form} onPatch={onPatch} onPick={pick} />
          <Button
            type="button"
            variant="link"
            size="sm"
            onClick={() => {
              onPatch({ sourceMode: writing ? "upload" : "write" });
            }}
          >
            {writing ? "Upload a folder or .zip instead" : "No files yet? Write a SKILL.md here"}
          </Button>
        </div>
      </CardContent>
    </Card>
  );
}

export { PublishSourceCard };
