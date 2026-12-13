/* Header status alerts and owner actions menu for PackagePage (/p/$ns/$pkg). */

import {
  Alert,
  AlertDescription,
  AlertTitle,
  Button,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
  EllipsisIcon,
  OctagonXIcon,
  TriangleExclamationPointIcon,
} from "@basis/ui";
import { Link } from "@tanstack/react-router";
import type { ReactElement } from "react";

import type { PackageDetail } from "#api/client.ts";

function PackageBanners({ detail }: { readonly detail: PackageDetail }): ReactElement | null {
  if (!detail.revoked && detail.deprecated === null) {
    return null;
  }

  return (
    <div className="space-y-3">
      {detail.revoked && (
        <Alert variant="destructive">
          <OctagonXIcon aria-hidden="true" />
          <AlertTitle>This package has been revoked</AlertTitle>
          <AlertDescription>
            {detail.revokedByAdmin
              ? "An admin revoked this package. Contact the marketplace admins for details."
              : "The publisher revoked this package; it is hidden from the catalog."}
          </AlertDescription>
        </Alert>
      )}
      {detail.deprecated !== null && (
        <Alert variant="warning">
          <TriangleExclamationPointIcon aria-hidden="true" />
          <AlertTitle>Deprecated package</AlertTitle>
          <AlertDescription>
            {detail.deprecated.message ?? "This package is deprecated."}
            {detail.deprecated.replacedBy !== null &&
              ` Replacement: ${detail.deprecated.replacedBy}.`}
          </AlertDescription>
        </Alert>
      )}
    </div>
  );
}

function PackageOwnerActions({
  detail,
  onShare,
  onDetachGit,
  onToggleRevoke,
  onDelete,
}: {
  readonly detail: PackageDetail;
  readonly onShare: () => void;
  readonly onDetachGit: () => void;
  readonly onToggleRevoke: () => void;
  readonly onDelete: () => void;
}): ReactElement | null {
  if (!detail.owned) {
    return null;
  }
  const uploadTo = detail.kind === "mcp" ? "/p/$ns/$pkg/edit-mcp" : "/p/$ns/$pkg/upload";

  return (
    <div className="flex flex-wrap items-center gap-2">
      <Button type="button" variant="outline" size="sm" onClick={onShare}>
        Share
      </Button>
      <DropdownMenu>
        <DropdownMenuTrigger
          render={
            <Button type="button" variant="ghost" size="icon-sm" aria-label="More actions">
              <EllipsisIcon aria-hidden="true" />
            </Button>
          }
        />
        <DropdownMenuContent align="end">
          {!detail.managedByGit && (
            <DropdownMenuItem
              render={
                <Link to={uploadTo} params={{ ns: detail.namespace, pkg: detail.packageId }} />
              }
            >
              {detail.kind === "mcp" ? "Edit MCP" : "New version"}
            </DropdownMenuItem>
          )}
          {detail.managedByGit && (
            <DropdownMenuItem onClick={onDetachGit}>Detach from Git</DropdownMenuItem>
          )}
          <DropdownMenuItem onClick={onToggleRevoke}>
            {detail.revoked ? "Restore package" : "Revoke package"}
          </DropdownMenuItem>
          <DropdownMenuSeparator />
          <DropdownMenuItem variant="destructive" onClick={onDelete}>
            Delete package
          </DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
    </div>
  );
}

export { PackageBanners, PackageOwnerActions };
