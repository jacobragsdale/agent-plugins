/* Read-only archive file viewer: full-width Card with header-band file switcher, Rendered/Raw ToggleGroup,
 * labelled Copy Markdown, icon-only Download tooltip, and FileBody. */

import {
  Button,
  Card,
  CardContent,
  CardHeader,
  CopyButton,
  DownloadIcon,
  QueryState,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  Tabs,
  TabsList,
  TabsTrigger,
  ToggleGroup,
  ToggleGroupItem,
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from "@basis/ui";
import { downloadBlob } from "@basis/ui/utils";
import { useState } from "react";
import type { ReactElement } from "react";

import { usePackageFiles } from "#api/client.ts";
import type { PackageFile } from "#api/client.ts";
import { isMarkdownPath } from "#domain/file-types.ts";
import { formatBytes } from "#domain/format.ts";

import { FileBody } from "./file-viewer-body.tsx";

const maxTabFiles = 8;

function pickInitialFile(files: readonly PackageFile[]): string | null {
  const skill = files.find((file) => file.path === "SKILL.md" || file.path.endsWith("/SKILL.md"));
  if (skill !== undefined) {
    return skill.path;
  }
  const readme = files.find((file) => file.path.toLowerCase().endsWith("readme.md"));
  return readme?.path ?? files[0]?.path ?? null;
}

function commonDirPrefix(files: readonly PackageFile[]): string {
  if (files.length === 0) {
    return "";
  }
  const split = files.map((file) => file.path.split("/"));
  const first = split[0] ?? [];
  let shared = 0;
  while (
    shared < first.length - 1 &&
    split.every((parts) => parts.length > shared + 1 && parts[shared] === first[shared])
  ) {
    shared += 1;
  }
  return shared === 0 ? "" : `${first.slice(0, shared).join("/")}/`;
}

function displayPath(filePath: string, prefix: string): string {
  return prefix !== "" && filePath.startsWith(prefix) ? filePath.slice(prefix.length) : filePath;
}

function FileSwitcher({
  files,
  selected,
  onSelect,
}: {
  readonly files: readonly PackageFile[];
  readonly selected: string;
  readonly onSelect: (next: string) => void;
}): ReactElement {
  const prefix = commonDirPrefix(files);
  if (files.length <= maxTabFiles) {
    return (
      <Tabs
        value={selected}
        onValueChange={(next) => {
          if (typeof next === "string") {
            onSelect(next);
          }
        }}
      >
        <TabsList variant="line" aria-label="Package files">
          {files.map((file) => (
            <TabsTrigger key={file.path} value={file.path} title={file.path}>
              <span className="font-mono text-xs">{displayPath(file.path, prefix)}</span>
            </TabsTrigger>
          ))}
        </TabsList>
      </Tabs>
    );
  }
  const fileItems = files.map((file) => ({
    label: displayPath(file.path, prefix),
    value: file.path,
  }));
  return (
    <div className="w-72">
      <Select
        items={fileItems}
        value={selected}
        onValueChange={(next) => {
          if (typeof next === "string") {
            onSelect(next);
          }
        }}
      >
        <SelectTrigger className="w-full" aria-label="Package files">
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          {fileItems.map((item) => (
            <SelectItem key={item.value} value={item.value}>
              {item.label}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
    </div>
  );
}

function FileViewerHeader({
  files,
  selected,
  onSelect,
  isMd,
  mode,
  onMode,
  text,
  blob,
}: {
  readonly files: readonly PackageFile[];
  readonly selected: string;
  readonly onSelect: (next: string) => void;
  readonly isMd: boolean;
  readonly mode: "rendered" | "raw";
  readonly onMode: (next: "rendered" | "raw") => void;
  readonly text: string | null;
  readonly blob: Blob | null;
}): ReactElement {
  const fileName = selected.split("/").at(-1) ?? "download";
  return (
    <CardHeader variant="band">
      <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
        <div className="min-w-0 flex-1 overflow-x-auto">
          <FileSwitcher files={files} selected={selected} onSelect={onSelect} />
        </div>
        <div className="ms-auto flex flex-wrap items-center gap-2">
          {isMd && (
            <ToggleGroup
              variant="outline"
              size="sm"
              spacing={0}
              value={[mode]}
              onValueChange={(next) => {
                const [first] = next;
                if (first === "rendered" || first === "raw") {
                  onMode(first);
                }
              }}
              aria-label="View"
            >
              <ToggleGroupItem value="rendered">Rendered</ToggleGroupItem>
              <ToggleGroupItem value="raw">Raw</ToggleGroupItem>
            </ToggleGroup>
          )}
          {text !== null && (
            <CopyButton
              value={text}
              label={isMd ? "Copy Markdown" : "Copy file"}
              text={isMd ? "Copy Markdown" : "Copy"}
              variant="outline"
              size="sm"
            />
          )}
          {blob !== null && (
            <Tooltip>
              <TooltipTrigger
                render={
                  <Button
                    type="button"
                    variant="ghost"
                    size="icon-sm"
                    aria-label={`Download ${fileName}`}
                    onClick={() => {
                      downloadBlob(fileName, blob);
                    }}
                  >
                    <DownloadIcon aria-hidden="true" />
                  </Button>
                }
              />
              <TooltipContent>Download {fileName}</TooltipContent>
            </Tooltip>
          )}
        </div>
      </div>
    </CardHeader>
  );
}

interface FileViewerProps {
  readonly ns: string;
  readonly packageId: string;
  readonly version: string;
}

function FileViewer({ ns, packageId, version }: FileViewerProps): ReactElement {
  const filesQuery = usePackageFiles(ns, packageId, version);
  const [chosen, setChosen] = useState<string | null>(null);
  const [mode, setMode] = useState<"rendered" | "raw">("rendered");
  const [loaded, setLoaded] = useState<{
    readonly text: string | null;
    readonly blob: Blob | null;
  }>({ blob: null, text: null });

  const handleLoaded = (text: string | null, blob: Blob | null): void => {
    setLoaded({ blob, text });
  };

  return (
    <QueryState
      query={filesQuery}
      isEmpty={(result) => result.data.length === 0}
      emptyTitle="No files in this version"
      emptyDescription="This archive does not contain any inspectable files."
    >
      {(result) => {
        const files = result.data;
        const selected =
          chosen !== null && files.some((file) => file.path === chosen)
            ? chosen
            : pickInitialFile(files);
        if (selected === null) {
          return null;
        }
        const selectedFile = files.find((file) => file.path === selected);
        const isMd = isMarkdownPath(selected);

        return (
          <Card>
            <FileViewerHeader
              files={files}
              selected={selected}
              onSelect={(next) => {
                setChosen(next);
                setMode("rendered");
              }}
              isMd={isMd}
              mode={mode}
              onMode={setMode}
              text={loaded.text}
              blob={loaded.blob}
            />
            <CardContent>
              <p className="mb-3 font-mono text-xs text-muted-foreground">
                {selected}
                {selectedFile === undefined ? "" : ` · ${formatBytes(selectedFile.size)}`}
              </p>
              <FileBody
                ns={ns}
                packageId={packageId}
                version={version}
                filePath={selected}
                mode={mode}
                onOpenPath={(target) => {
                  if (files.some((file) => file.path === target)) {
                    setChosen(target);
                    setMode("rendered");
                  }
                }}
                onLoaded={handleLoaded}
              />
            </CardContent>
          </Card>
        );
      }}
    </QueryState>
  );
}

export { FileViewer };
export type { FileViewerProps };
