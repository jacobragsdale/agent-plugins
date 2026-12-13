/* Body rendering subcomponents for FileViewer: Markdown (with frontmatter + Mermaid + authenticated images),
 * CodeView, raster image preview, and Blob helpers. */

import { DescriptionList, ErrorAlert, Skeleton, TypographyEyebrow } from "@basis/ui";
import { CodeView, Markdown, splitFrontmatter } from "@basis/ui/markdown";
import { useQuery } from "@tanstack/react-query";
import { useEffect, useState } from "react";
import type { ReactElement } from "react";

import { packageFileQuery, usePackageFileQuery } from "#api/client.ts";
import { noop, runAsync } from "#domain/async.ts";
import { isMarkdownPath, isRasterImagePath, parseFrontmatterEntries } from "#domain/file-types.ts";

const loadMermaid = async (): Promise<unknown> => import("mermaid");

function useDecodedText(key: string, blob: Blob | undefined, enabled: boolean): string | null {
  const decoded = useQuery({
    enabled: enabled && blob !== undefined,
    queryFn: async () => (blob === undefined ? null : blob.text()),
    queryKey: ["blob-text", key, blob?.size ?? 0],
    staleTime: Number.POSITIVE_INFINITY,
  });
  return decoded.data ?? null;
}

function useImageObjectUrl(blob: Blob | undefined, enabled: boolean): string | null {
  const [state, setState] = useState<{ readonly blob: Blob; readonly url: string } | null>(null);

  useEffect(() => {
    if (!enabled || blob === undefined) {
      return noop;
    }
    let cancelled = false;
    const url = URL.createObjectURL(blob);
    queueMicrotask(() => {
      if (!cancelled) {
        setState({ blob, url });
      }
    });
    return () => {
      cancelled = true;
      URL.revokeObjectURL(url);
    };
  }, [blob, enabled]);

  return enabled && state !== null && state.blob === blob ? state.url : null;
}

function MarkdownPreview({
  text,
  filePath,
  onOpenPath,
  loadImage,
  mode,
}: {
  readonly text: string;
  readonly filePath: string;
  readonly onOpenPath: (target: string) => void;
  readonly loadImage: (path: string, signal: AbortSignal) => Promise<Blob>;
  readonly mode: "rendered" | "raw";
}): ReactElement {
  if (mode === "raw") {
    return (
      <CodeView code={text} language="markdown" chrome="none" label={`Raw source of ${filePath}`} />
    );
  }
  const { body, frontmatter } = splitFrontmatter(text);
  const frontmatterEntries = parseFrontmatterEntries(frontmatter);

  return (
    <div className="space-y-4">
      {frontmatterEntries.length > 0 && (
        <div className="space-y-2 border-s-2 border-primary-rule ps-4">
          <TypographyEyebrow>Frontmatter</TypographyEyebrow>
          <DescriptionList items={frontmatterEntries} layout="grid" />
        </div>
      )}
      <Markdown
        content={body}
        basePath={filePath}
        onOpenPath={onOpenPath}
        loadImage={loadImage}
        diagrams={loadMermaid}
        headingStart="h2"
        leadingTitle="hide"
      />
    </div>
  );
}

function FileContentView({
  filePath,
  mode,
  text,
  imageUrl,
  onOpenPath,
  loadImage,
}: {
  readonly filePath: string;
  readonly mode: "rendered" | "raw";
  readonly text: string | null;
  readonly imageUrl: string | null;
  readonly onOpenPath: (target: string) => void;
  readonly loadImage: (path: string, signal: AbortSignal) => Promise<Blob>;
}): ReactElement {
  if (isRasterImagePath(filePath) && imageUrl !== null) {
    return (
      <div className="flex justify-center rounded-md border border-edge bg-muted p-4">
        <img src={imageUrl} alt={filePath} className="max-h-96 max-w-full rounded-sm" />
      </div>
    );
  }
  if (text === null) {
    return (
      <p className="text-sm text-muted-foreground">
        Binary file preview unavailable. Download the file to inspect it locally.
      </p>
    );
  }
  return isMarkdownPath(filePath) ? (
    <MarkdownPreview
      text={text}
      filePath={filePath}
      onOpenPath={onOpenPath}
      loadImage={loadImage}
      mode={mode}
    />
  ) : (
    <CodeView code={text} filename={filePath} chrome="none" label={`Contents of ${filePath}`} />
  );
}

interface FileBodyProps {
  readonly ns: string;
  readonly packageId: string;
  readonly version: string;
  readonly filePath: string;
  readonly mode: "rendered" | "raw";
  readonly onOpenPath: (target: string) => void;
  readonly onLoaded: (text: string | null, blob: Blob | null) => void;
}

function useLoadedFile(
  props: Pick<FileBodyProps, "ns" | "packageId" | "version" | "filePath" | "onLoaded">,
) {
  const { filePath, ns, onLoaded, packageId, version } = props;
  const query = usePackageFileQuery(ns, packageId, version, { path: filePath });
  const blob = query.data?.data;
  const isImage = isRasterImagePath(filePath);
  const text = useDecodedText(`${ns}/${packageId}@${version}:${filePath}`, blob, !isImage);
  const imageUrl = useImageObjectUrl(blob, isImage);

  useEffect(() => {
    onLoaded(text, blob ?? null);
  }, [blob, onLoaded, text]);

  return { imageUrl, query, text };
}

function FileBody({
  ns,
  packageId,
  version,
  filePath,
  mode,
  onOpenPath,
  onLoaded,
}: FileBodyProps): ReactElement {
  const { imageUrl, query, text } = useLoadedFile({ filePath, ns, onLoaded, packageId, version });

  if (query.isPending) {
    return <Skeleton className="h-48 w-full" />;
  }
  if (query.error !== null) {
    return (
      <ErrorAlert
        error={query.error}
        onRetry={() => {
          runAsync(async () => query.refetch());
        }}
      />
    );
  }
  return (
    <FileContentView
      filePath={filePath}
      mode={mode}
      text={text}
      imageUrl={imageUrl}
      onOpenPath={onOpenPath}
      loadImage={async (targetPath, signal) => {
        const result = await packageFileQuery(
          ns,
          packageId,
          version,
          { path: targetPath },
          { signal },
        );
        return result.data;
      }}
    />
  );
}

export { FileBody };
