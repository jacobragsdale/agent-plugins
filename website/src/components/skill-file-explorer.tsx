import {
  Button,
  Badge,
  Card,
  ChevronDownIcon,
  ChevronRightIcon,
  CopyButton,
  DownloadIcon,
  Skeleton,
} from "@basis/ui";
import { CodeEditor, MarkdownPreview } from "@basis/ui/editor";
import type { EditorLanguage } from "@basis/ui/editor";
import { splitFrontmatter } from "@basis/ui/markdown";
import { useEffect, useMemo, useState } from "react";
import type { ReactElement } from "react";

import { usePackageFile, usePackageFiles } from "#api/client.ts";
import type { ArchiveFileEntry } from "#api/client.ts";

interface TreeNode {
  readonly name: string;
  readonly path: string;
  readonly isDir: boolean;
  readonly size: number | undefined;
  readonly children: TreeNode[];
}

function buildTree(files: readonly ArchiveFileEntry[]): TreeNode[] {
  const root: TreeNode[] = [];
  for (const file of files) {
    const parts = file.path.split("/").filter(Boolean);
    let level = root;
    let currentPath = "";
    parts.forEach((part, idx) => {
      currentPath = currentPath ? `${currentPath}/${part}` : part;
      const isDir = idx < parts.length - 1;
      let node = level.find((n) => n.name === part && n.isDir === isDir);
      if (!node) {
        const created: TreeNode = {
          children: [],
          isDir,
          name: part,
          path: currentPath,
          size: isDir ? undefined : file.size,
        };
        level.push(created);
        node = created;
      }
      level = node.children;
    });
  }
  const sortNodes = (nodes: TreeNode[]): TreeNode[] =>
    nodes
      .map((n) => ({ ...n, children: sortNodes(n.children) }))
      .sort((a, b) => {
        if (a.isDir !== b.isDir) return a.isDir ? -1 : 1;
        if (a.name.toUpperCase() === "SKILL.MD") return -1;
        if (b.name.toUpperCase() === "SKILL.MD") return 1;
        return a.name.localeCompare(b.name);
      });
  return sortNodes(root);
}

export function fileExtension(path: string): string {
  const base = path.split("/").pop() ?? "";
  const dot = base.lastIndexOf(".");
  if (dot <= 0 || dot === base.length - 1) return "";
  return base.slice(dot + 1).toLowerCase();
}

export function detectLanguage(path: string): EditorLanguage {
  switch (fileExtension(path)) {
    case "md":
    case "markdown":
      return "markdown";
    case "json":
      return "json";
    case "py":
      return "python";
    case "sh":
    case "bash":
    case "zsh":
      return "shell";
    case "ps1":
      return "powershell";
    case "sql":
      return "sql";
    case "yml":
    case "yaml":
      return "yaml";
    default:
      return "plaintext";
  }
}

export function stripMarkdownFrontmatter(content: string): string {
  const { frontmatter, body } = splitFrontmatter(content);
  if (frontmatter === undefined) return content;
  const firstLine = frontmatter
    .split(/\r?\n/u)
    .map((line) => line.trim())
    .find((line) => line.length > 0 && !line.startsWith("#"));
  if (firstLine === undefined || /^[A-Za-z_][A-Za-z0-9_.-]*\s*:/u.test(firstLine)) {
    return body;
  }
  return content;
}

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${String(bytes)} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

function pickDefaultFile(files: readonly ArchiveFileEntry[]): string | null {
  const skill = files.find((f) => f.path === "SKILL.md" || f.path.endsWith("/SKILL.md"));
  if (skill) return skill.path;
  const readme = files.find((f) => f.path.toLowerCase().endsWith("readme.md"));
  if (readme) return readme.path;
  const md = files.find((f) => fileExtension(f.path) === "md");
  if (md) return md.path;
  return files[0]?.path ?? null;
}

function downloadBlob(blob: Blob, filename: string): void {
  const url = URL.createObjectURL(blob);
  const link = document.createElement("a");
  link.href = url;
  link.download = filename;
  link.style.display = "none";
  document.body.appendChild(link);
  link.click();
  link.remove();
  window.setTimeout(() => URL.revokeObjectURL(url), 1000);
}

function BlobImage({
  blob,
  alt,
  retrying,
  onRetry,
}: {
  readonly blob: Blob;
  readonly alt: string;
  readonly retrying: boolean;
  readonly onRetry: () => void;
}): ReactElement {
  const [url, setUrl] = useState<string | null>(null);
  const [decodeFailed, setDecodeFailed] = useState(false);

  useEffect(() => {
    setDecodeFailed(false);
    const nextUrl = URL.createObjectURL(blob);
    setUrl(nextUrl);
    return () => {
      URL.revokeObjectURL(nextUrl);
    };
  }, [blob]);

  if (decodeFailed) {
    return (
      <div className="flex h-full items-center justify-center p-6">
        <p role="alert" className="text-sm">
          Couldn’t display this image.{" "}
          <Button size="sm" variant="outline" disabled={retrying} onClick={onRetry}>
            Try again
          </Button>
        </p>
      </div>
    );
  }

  return (
    <div className="flex h-full items-center justify-center p-6">
      {url ? (
        <img
          src={url}
          alt={alt}
          onError={() => setDecodeFailed(true)}
          className="max-h-full rounded-md border border-border object-contain"
        />
      ) : (
        <Skeleton className="h-48 w-64" />
      )}
    </div>
  );
}

function TreeRow({
  node,
  depth,
  selected,
  collapsed,
  onToggleDir,
  onSelectFile,
}: {
  readonly node: TreeNode;
  readonly depth: number;
  readonly selected: string | null;
  readonly collapsed: ReadonlySet<string>;
  readonly onToggleDir: (path: string) => void;
  readonly onSelectFile: (path: string) => void;
}): ReactElement {
  const isClosed = collapsed.has(node.path);
  const pad = { paddingLeft: `${String(depth * 14 + 10)}px` };

  if (node.isDir) {
    return (
      <div>
        <button
          type="button"
          aria-expanded={!isClosed}
          onClick={() => onToggleDir(node.path)}
          style={pad}
          className="flex w-full items-center gap-1.5 py-1.5 pr-2 text-left text-xs font-medium text-muted-foreground hover:bg-muted/60 hover:text-foreground"
        >
          {isClosed ? (
            <ChevronRightIcon className="size-3.5 shrink-0" aria-hidden="true" />
          ) : (
            <ChevronDownIcon className="size-3.5 shrink-0" aria-hidden="true" />
          )}
          <span className="truncate">{node.name}/</span>
        </button>
        {!isClosed &&
          node.children.map((child) => (
            <TreeRow
              key={child.path}
              node={child}
              depth={depth + 1}
              selected={selected}
              collapsed={collapsed}
              onToggleDir={onToggleDir}
              onSelectFile={onSelectFile}
            />
          ))}
      </div>
    );
  }

  const active = selected === node.path;
  return (
    <button
      type="button"
      aria-current={active ? "true" : undefined}
      onClick={() => onSelectFile(node.path)}
      style={pad}
      className={`flex w-full items-center justify-between gap-2 py-1.5 pr-2.5 text-left font-mono text-xs transition-colors ${
        active ? "bg-primary/10 font-medium text-primary" : "text-foreground/85 hover:bg-muted/60"
      }`}
    >
      <span className="truncate">{node.name}</span>
      {node.size !== undefined && (
        <span className="shrink-0 text-[10px] text-muted-foreground">{formatBytes(node.size)}</span>
      )}
    </button>
  );
}

export function SkillFileExplorer({
  ns,
  pkg,
  version,
}: {
  readonly ns: string;
  readonly pkg: string;
  readonly version: string;
}): ReactElement {
  const {
    data: files,
    isLoading: filesLoading,
    isError: filesFailed,
    refetch: retryFiles,
    isFetching: fetchingFiles,
  } = usePackageFiles(ns, pkg, version);
  const [chosenPath, setChosenPath] = useState<string | null>(null);
  const [collapsed, setCollapsed] = useState<ReadonlySet<string>>(() => new Set());

  const tree = useMemo(() => buildTree(files ?? []), [files]);
  const activePath = chosenPath ?? (files ? pickDefaultFile(files) : null);
  const activeEntry = files?.find((f) => f.path === activePath);

  const {
    data: content,
    isLoading: contentLoading,
    isError: contentFailed,
    refetch: retryContent,
    isFetching: fetchingContent,
  } = usePackageFile(ns, pkg, version, activePath);

  const toggleDir = (dirPath: string) => {
    setCollapsed((prev) => {
      const next = new Set(prev);
      if (next.has(dirPath)) next.delete(dirPath);
      else next.add(dirPath);
      return next;
    });
  };

  if (filesLoading) {
    return <Skeleton className="h-112 w-full md:h-144" />;
  }

  if (filesFailed)
    return (
      <p role="alert">
        Couldn’t load files.{" "}
        <Button disabled={fetchingFiles} onClick={() => void retryFiles()}>
          Try again
        </Button>
      </p>
    );
  if (!files || files.length === 0) {
    return (
      <Card className="p-6 text-sm text-muted-foreground">
        No files found in version {version}.
      </Card>
    );
  }

  const lang = activePath ? detectLanguage(activePath) : "plaintext";
  const textContent = typeof content === "string" ? content : null;
  const binaryFile = content && typeof content !== "string" ? content : null;
  const isMarkdown = textContent !== null && lang === "markdown";
  const markdown = textContent !== null ? stripMarkdownFrontmatter(textContent) : null;
  const badgeLabel = binaryFile?.kind === "image" ? "image" : binaryFile?.kind === "binary" ? "binary" : lang;
  const fileName = activePath?.split("/").pop() || "download";

  return (
    <Card className="h-112 overflow-hidden md:h-144">
      <div className="flex h-full min-h-0 flex-col md:flex-row">
        {/* Left pane: Skill folder tree */}
        <div className="flex h-32 shrink-0 flex-col md:h-full md:w-56 border-b border-border bg-muted/20 md:border-r md:border-b-0">
          <div className="flex items-center justify-between border-b border-border px-3 py-2">
            <span className="text-xs font-semibold uppercase tracking-wide text-muted-foreground">
              Files
            </span>
            <Badge variant="outline">{files.length}</Badge>
          </div>
          <div className="min-h-0 flex-1 overflow-y-auto py-1">
            {tree.map((node) => (
              <TreeRow
                key={node.path}
                node={node}
                depth={0}
                selected={activePath}
                collapsed={collapsed}
                onToggleDir={toggleDir}
                onSelectFile={setChosenPath}
              />
            ))}
          </div>
        </div>

        {/* Right pane: Markdown Preview, Image Preview, Binary Download, or Monaco CodeEditor */}
        <div className="flex min-h-0 min-w-0 flex-1 flex-col bg-card">
          <div className="flex h-14 shrink-0 items-center justify-between gap-2 border-b border-border bg-muted/30 px-3 py-2">
            <div className="flex min-w-0 items-center gap-2">
              <span className="truncate font-mono text-xs font-medium text-foreground">
                {activePath}
              </span>
              {activeEntry && (
                <span className="shrink-0 text-xs text-muted-foreground">
                  {formatBytes(activeEntry.size)}
                </span>
              )}
              <Badge variant="secondary" className="text-[10px]">
                {badgeLabel}
              </Badge>
            </div>

            <div className="flex shrink-0 items-center gap-1.5">
              {contentLoading ? (
                <Skeleton className="h-8 w-8" />
              ) : (
                textContent && <CopyButton value={textContent} label="Copy file content" size="sm" />
              )}
            </div>
          </div>

          <div aria-busy={contentLoading} className="min-h-0 flex-1 overflow-auto">
            {contentFailed ? (
              <div className="flex h-full items-center justify-center p-6">
                <p role="alert" className="text-sm">
                  Couldn’t open this file.{" "}
                  <Button
                    size="sm"
                    variant="outline"
                    disabled={fetchingContent}
                    onClick={() => void retryContent()}
                  >
                    Try again
                  </Button>
                </p>
              </div>
            ) : contentLoading ? (
              <div className="space-y-3 p-5">
                <Skeleton className="h-5 w-1/3" />
                <Skeleton className="h-4 w-full" />
                <Skeleton className="h-4 w-5/6" />
                <Skeleton className="h-4 w-2/3" />
              </div>
            ) : binaryFile?.kind === "image" ? (
              <BlobImage
                blob={binaryFile.blob}
                alt={activePath ?? "Asset"}
                retrying={fetchingContent}
                onRetry={() => void retryContent()}
              />
            ) : binaryFile?.kind === "binary" ? (
              <div className="flex h-full flex-col items-center justify-center gap-3 p-6 text-center text-sm">
                <p className="text-muted-foreground">
                  This file is binary or too large to preview inline.
                </p>
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  onClick={() => downloadBlob(binaryFile.blob, fileName)}
                >
                  <DownloadIcon data-icon="inline-start" aria-hidden="true" />
                  Download {fileName}
                </Button>
              </div>
            ) : isMarkdown ? (
              <div
                tabIndex={0}
                role="region"
                aria-label="File preview"
                className="h-full overflow-y-auto p-5"
              >
                <MarkdownPreview content={markdown ?? ""} />
              </div>
            ) : (
              <CodeEditor
                value={textContent ?? ""}
                language={lang}
                readOnly
                chrome="flush"
                className="h-full"
                height="100%"
                showCopy={false}
                wordWrap="on"
              />
            )}
          </div>
        </div>
      </div>
    </Card>
  );
}
