/* Versions tab panel for PackagePage (/p/$ns/$pkg). */

import {
  Badge,
  Button,
  DateTime,
  DownloadIcon,
  ErrorAlert,
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
  TypedConfirmDialog,
} from "@basis/ui";
import { downloadBlob } from "@basis/ui/utils";
import { useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import type { ReactElement } from "react";

import {
  getPackageQueryKey,
  usePurgeVersion,
  useUnyank,
  useYank,
  versionArchive,
} from "#api/client.ts";
import type { PackageDetail, VersionView } from "#api/client.ts";
import { runAsync } from "#domain/async.ts";
import { formatBytes } from "#domain/format.ts";

function versionBadge(ver: VersionView): {
  readonly label: string;
  readonly variant: "success" | "warning" | "destructive" | "secondary";
} {
  if (ver.purged) {
    return { label: "Purged", variant: "destructive" };
  }
  if (ver.yanked) {
    return { label: "Withdrawn", variant: "secondary" };
  }
  if (ver.approval === "pending") {
    return { label: "Pending review", variant: "warning" };
  }
  if (ver.approval === "rejected") {
    return { label: "Rejected", variant: "destructive" };
  }
  return { label: "Live", variant: "success" };
}

function VersionActions({
  ver,
  owned,
  isAdmin,
  onDownload,
  onToggleYank,
  onPurge,
}: {
  readonly ver: VersionView;
  readonly owned: boolean;
  readonly isAdmin: boolean;
  readonly onDownload: () => void;
  readonly onToggleYank: () => void;
  readonly onPurge: () => void;
}): ReactElement {
  return (
    <div className="flex items-center gap-1.5">
      {!ver.purged && (
        <Button type="button" variant="ghost" size="xs" onClick={onDownload}>
          <DownloadIcon aria-hidden="true" />
          <span>.zip</span>
        </Button>
      )}
      {owned && !ver.purged && (
        <Button type="button" variant="outline" size="xs" onClick={onToggleYank}>
          {ver.yanked ? "Restore" : "Withdraw"}
        </Button>
      )}
      {isAdmin && !ver.purged && (
        <Button type="button" variant="destructive" size="xs" onClick={onPurge}>
          Purge
        </Button>
      )}
    </div>
  );
}

function useVersionMutations(detail: PackageDetail, onError: (error: unknown) => void) {
  const queryClient = useQueryClient();
  const yank = useYank();
  const unyank = useUnyank();
  const purge = usePurgeVersion();

  const refresh = async (): Promise<void> => {
    await queryClient.invalidateQueries({
      queryKey: getPackageQueryKey(detail.namespace, detail.packageId),
    });
  };

  const run = async (task: () => Promise<void>): Promise<void> => {
    onError(null);
    try {
      await task();
    } catch (error) {
      onError(error);
    }
  };

  return {
    download: (ver: VersionView): void => {
      runAsync(async () =>
        run(async () => {
          const response = await versionArchive(detail.namespace, detail.packageId, ver.version);
          downloadBlob(`${detail.namespace}-${detail.packageId}-${ver.version}.zip`, response.data);
        }),
      );
    },
    purgeVersion: (version: string): void => {
      runAsync(async () =>
        run(async () => {
          await purge.mutateAsync({ ns: detail.namespace, packageId: detail.packageId, version });
          await refresh();
        }),
      );
    },
    toggleYank: (ver: VersionView): void => {
      runAsync(async () =>
        run(async () => {
          const mutation = ver.yanked ? unyank : yank;
          await mutation.mutateAsync({
            ns: detail.namespace,
            packageId: detail.packageId,
            version: ver.version,
          });
          await refresh();
        }),
      );
    },
  };
}

function VersionsTab({
  detail,
  isAdmin,
}: {
  readonly detail: PackageDetail;
  readonly isAdmin: boolean;
}): ReactElement {
  const [purgeTarget, setPurgeTarget] = useState<string | null>(null);
  const [actionError, setActionError] = useState<unknown>(null);
  const actions = useVersionMutations(detail, setActionError);

  return (
    <div className="space-y-3">
      {actionError !== null && <ErrorAlert error={actionError} />}
      <Table>
        <TableHeader>
          <TableRow>
            <TableHead>Version</TableHead>
            <TableHead>Status</TableHead>
            <TableHead>Published</TableHead>
            <TableHead>Size</TableHead>
            <TableHead>Notes</TableHead>
            <TableHead>Actions</TableHead>
          </TableRow>
        </TableHeader>
        <TableBody>
          {detail.versions.map((ver) => {
            const status = versionBadge(ver);
            return (
              <TableRow key={ver.version}>
                <TableCell>
                  <span className="font-mono font-medium">v{ver.version}</span>
                </TableCell>
                <TableCell>
                  <Badge variant={status.variant} dot>
                    {status.label}
                  </Badge>
                </TableCell>
                <TableCell>
                  <DateTime value={ver.publishedAt} show="date" />
                </TableCell>
                <TableCell>{formatBytes(ver.sizeBytes)}</TableCell>
                <TableCell>
                  <span className="text-xs text-muted-foreground">
                    {ver.changelog ?? ver.reviewNote ?? "—"}
                  </span>
                </TableCell>
                <TableCell>
                  <VersionActions
                    ver={ver}
                    owned={detail.owned}
                    isAdmin={isAdmin}
                    onDownload={() => {
                      actions.download(ver);
                    }}
                    onToggleYank={() => {
                      actions.toggleYank(ver);
                    }}
                    onPurge={() => {
                      setPurgeTarget(ver.version);
                    }}
                  />
                </TableCell>
              </TableRow>
            );
          })}
        </TableBody>
      </Table>
      <TypedConfirmDialog
        open={purgeTarget !== null}
        onOpenChange={(open) => {
          if (!open) {
            setPurgeTarget(null);
          }
        }}
        title={`Purge ${detail.id} v${purgeTarget ?? ""}?`}
        description="This permanently deletes the stored archive from Artifact Keeper. This cannot be undone."
        confirmText={purgeTarget ?? ""}
        actionLabel="Purge version"
        onConfirm={() => {
          if (purgeTarget !== null) {
            actions.purgeVersion(purgeTarget);
          }
        }}
      />
    </div>
  );
}

export { VersionsTab };
