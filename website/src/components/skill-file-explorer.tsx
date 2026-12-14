import { Badge, Card, ChevronDownIcon, ChevronRightIcon, CopyButton, Skeleton } from "@basis/ui";
import { CodeEditor, MarkdownPreview } from "@basis/ui/editor";
import type { EditorLanguage } from "@basis/ui/editor";
import { useMemo, useState } from "react";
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

function detectLanguage(path: string): EditorLanguage {
  const ext = path.split(".").pop()?.toLowerCase() ?? "";
  switch (ext) {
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

function isImage(path: string): boolean {
  const ext = path.split(".").pop()?.toLowerCase() ?? "";
  return ["png", "jpg", "jpeg", "gif", "webp"].includes(ext);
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
  const md = files.find((f) => f.path.toLowerCase().endsWith(".md"));
  if (md) return md.path;
  return files[0]?.path ?? null;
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
  const { data: files, isLoading: filesLoading } = usePackageFiles(ns, pkg, version);
  const [chosenPath, setChosenPath] = useState<string | null>(null);
  const [collapsed, setCollapsed] = useState<ReadonlySet<string>>(() => new Set());

  const tree = useMemo(() => buildTree(files ?? []), [files]);
  const activePath = chosenPath ?? (files ? pickDefaultFile(files) : null);
  const activeEntry = files?.find((f) => f.path === activePath);
  const activeIsImage = activePath ? isImage(activePath) : false;

  const { data: content, isLoading: contentLoading } = usePackageFile(
    ns,
    pkg,
    version,
    activeIsImage ? null : activePath,
  );

  const toggleDir = (dirPath: string) => {
    setCollapsed((prev) => {
      const next = new Set(prev);
      if (next.has(dirPath)) next.delete(dirPath);
      else next.add(dirPath);
      return next;
    });
  };

  if (filesLoading) {
    return <Skeleton className="h-[520px] w-full rounded-md" />;
  }

  if (!files || files.length === 0) {
    return (
      <Card className="p-6 text-sm text-muted-foreground">
        No files found in version {version}.
      </Card>
    );
  }

  const lang = activePath ? detectLanguage(activePath) : "plaintext";
  const isMarkdown = lang === "markdown";
  const markdown = content?.replace(/^---\r?\n[\s\S]*?\r?\n---(?:\r?\n|$)/u, "");
  const imageUrl =
    activeIsImage && activePath
      ? `/api/v2/packages/${encodeURIComponent(ns)}/${encodeURIComponent(pkg)}/versions/${encodeURIComponent(version)}/file?path=${encodeURIComponent(activePath)}`
      : null;

  return (
    <Card className="overflow-hidden">
      <div className="grid  grid-cols-1 md:grid-cols-[220px_minmax(0,1fr)]">
        {/* Left pane: Skill folder tree */}
        <div className="border-b border-border bg-muted/20 md:border-r md:border-b-0">
          <div className="flex items-center justify-between border-b border-border px-3 py-2">
            <span className="text-xs font-semibold uppercase tracking-wide text-muted-foreground">
              Files
            </span>
            <Badge variant="outline">{files.length}</Badge>
          </div>
          <div className="max-h-[520px] overflow-y-auto py-1">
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

        {/* Right pane: Markdown Preview or Monaco CodeEditor */}
        <div className="flex min-w-0 flex-col bg-card">
          <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border bg-muted/30 px-3 py-2">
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
                {lang}
              </Badge>
            </div>

            <div className="flex items-center gap-1.5">
              {content && <CopyButton value={content} label="Copy file content" size="sm" />}
            </div>
          </div>

          <div className="flex-1 overflow-auto">
            {activeIsImage && imageUrl ? (
              <div className="flex items-center justify-center p-6">
                <img
                  src={imageUrl}
                  alt={activePath ?? "Asset"}
                  className="max-h-[480px] rounded border border-border object-contain"
                />
              </div>
            ) : contentLoading ? (
              <div className="space-y-3 p-5">
                <Skeleton className="h-5 w-1/3" />
                <Skeleton className="h-4 w-full" />
                <Skeleton className="h-4 w-5/6" />
                <Skeleton className="h-4 w-2/3" />
              </div>
            ) : isMarkdown ? (
              <div
                tabIndex={0}
                role="region"
                aria-label="File preview"
                className="max-h-[540px] overflow-y-auto p-5"
              >
                <MarkdownPreview content={markdown ?? ""} />
              </div>
            ) : (
              <CodeEditor
                value={content ?? ""}
                language={lang}
                readOnly
                chrome="flush"
                height={540}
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
