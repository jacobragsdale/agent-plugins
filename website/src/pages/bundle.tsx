/* Bundle detail page (/b/$ns/$id): members list, Install all, Cowork .zip export, owner menu, and access warnings. */

import {
  Alert,
  AlertDescription,
  AlertTitle,
  Button,
  CopyButton,
  DateTime,
  DownloadIcon,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
  EllipsisIcon,
  ErrorAlert,
  Page,
  QueryState,
  TriangleExclamationPointIcon,
  TypedConfirmDialog,
} from "@basis/ui";
import { downloadBlob } from "@basis/ui/utils";
import { Link, useNavigate, useParams } from "@tanstack/react-router";
import { useState } from "react";
import type { ReactElement } from "react";

import {
  exportBundleCowork,
  useBundle,
  useBundleAccessCheck,
  useCatalog,
  useDeleteBundle,
  useMe,
} from "#api/client.ts";
import type { BundleView } from "#api/client.ts";
import { AccessBadge } from "#components/badges.tsx";
import { CliCommand } from "#components/cli-command.tsx";
import { InstallButton } from "#components/install-button.tsx";
import { PackageCard } from "#components/package-card.tsx";
import { ShareDialog } from "#components/share-dialog.tsx";
import { runAsync } from "#domain/async.ts";

function laneTitle(lane: string, namespace: string): string {
  if (lane === "official") {
    return "Official";
  }
  return lane === "team" ? namespace : "Personal";
}

function BundleHeaderActions({
  bundle,
  exportBusy,
  onExport,
  onShare,
  onDelete,
}: {
  readonly bundle: BundleView;
  readonly exportBusy: boolean;
  readonly onExport: () => void;
  readonly onShare: () => void;
  readonly onDelete: () => void;
}): ReactElement {
  return (
    <div className="flex flex-wrap items-center gap-2">
      <InstallButton target={bundle.id} covers={bundle.members} label="Install all" size="sm" />
      <Button type="button" variant="outline" size="sm" disabled={exportBusy} onClick={onExport}>
        <DownloadIcon aria-hidden="true" />
        <span>{exportBusy ? "Exporting…" : "Export Cowork (.zip)"}</span>
      </Button>
      {bundle.owned && (
        <DropdownMenu>
          <DropdownMenuTrigger
            render={
              <Button type="button" variant="ghost" size="icon-sm" aria-label="More actions">
                <EllipsisIcon aria-hidden="true" />
              </Button>
            }
          />
          <DropdownMenuContent align="end">
            <DropdownMenuItem
              render={
                <Link to="/b/$ns/$id/edit" params={{ id: bundle.bundleId, ns: bundle.namespace }} />
              }
            >
              Edit bundle
            </DropdownMenuItem>
            <DropdownMenuItem onClick={onShare}>Share</DropdownMenuItem>
            <DropdownMenuSeparator />
            <DropdownMenuItem variant="destructive" onClick={onDelete}>
              Delete bundle
            </DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
      )}
    </div>
  );
}

function useBundleDetailData(bundle: BundleView) {
  const catalogQuery = useCatalog();
  const meQuery = useMe();
  const accessCheck = useBundleAccessCheck(bundle.namespace, bundle.bundleId, undefined, {
    query: { enabled: bundle.owned },
  });
  const installedIds = new Set(meQuery.data?.data.app?.installed);
  const memberPackages = (catalogQuery.data?.data.packages ?? []).filter((pkg) =>
    bundle.members.includes(pkg.id),
  );
  const warnings = accessCheck.data?.data.warnings ?? [];
  return { installedIds, memberPackages, warnings };
}

function BundleDetailBody({ bundle }: { readonly bundle: BundleView }): ReactElement {
  const { installedIds, memberPackages, warnings } = useBundleDetailData(bundle);
  const removeBundle = useDeleteBundle();
  const navigate = useNavigate();
  const [dialog, setDialog] = useState<"none" | "share" | "delete">("none");
  const [exportState, setExportState] = useState<{
    readonly busy: boolean;
    readonly error: unknown;
  }>({ busy: false, error: null });

  const handleExport = async (): Promise<void> => {
    setExportState({ busy: true, error: null });
    try {
      const response = await exportBundleCowork(bundle.namespace, bundle.bundleId);
      downloadBlob(`${bundle.namespace}-${bundle.bundleId}-cowork.zip`, response.data);
      setExportState({ busy: false, error: null });
    } catch (error) {
      setExportState({ busy: false, error });
    }
  };

  return (
    <Page
      eyebrow={`Bundle · ${laneTitle(bundle.lane, bundle.namespace)}`}
      title={bundle.name}
      breadcrumb={bundle.name}
      description={bundle.description}
      meta={
        <div className="flex flex-wrap items-center gap-3 text-xs text-muted-foreground">
          <AccessBadge restricted={bundle.effective === "private"} />
          <span className="inline-flex items-center gap-1 font-mono">
            {bundle.id}
            <CopyButton value={bundle.id} label="Copy bundle ID" size="icon-xs" variant="ghost" />
          </span>
          <span>
            Updated <DateTime value={bundle.updatedAt} show="date" />
          </span>
        </div>
      }
      actions={
        <BundleHeaderActions
          bundle={bundle}
          exportBusy={exportState.busy}
          onExport={() => {
            runAsync(handleExport);
          }}
          onShare={() => {
            setDialog("share");
          }}
          onDelete={() => {
            setDialog("delete");
          }}
        />
      }
    >
      <div className="space-y-4">
        {exportState.error !== null && <ErrorAlert error={exportState.error} />}
        {warnings.length > 0 && (
          <Alert variant="warning">
            <TriangleExclamationPointIcon aria-hidden="true" />
            <AlertTitle>Some bundle members have tighter access than this bundle</AlertTitle>
            <AlertDescription>
              <ul className="list-disc pl-5 text-xs">
                {warnings.map((warning) => (
                  <li key={warning.member}>
                    <span className="font-mono">{warning.member}</span>: {warning.reason}
                  </li>
                ))}
              </ul>
            </AlertDescription>
          </Alert>
        )}
        {bundle.hiddenMembers > 0 && (
          <Alert variant="warning">
            <TriangleExclamationPointIcon aria-hidden="true" />
            <AlertTitle>
              {String(bundle.hiddenMembers)} private member(s) are not visible to your account
            </AlertTitle>
            <AlertDescription>
              Ask the bundle owner to grant access or enable team-item sharing.
            </AlertDescription>
          </Alert>
        )}
        <CliCommand command={`agent-plugins install ${bundle.id}`} label="Bundle install command" />
        <div className="grid grid-cols-1 gap-4 md:grid-cols-2 lg:grid-cols-3">
          {memberPackages.map((item) => (
            <PackageCard key={item.id} item={item} installed={installedIds.has(item.id)} />
          ))}
        </div>
      </div>

      <ShareDialog
        open={dialog === "share"}
        onOpenChange={(open) => {
          setDialog(open ? "share" : "none");
        }}
        ns={bundle.namespace}
        itemId={bundle.bundleId}
        title={bundle.name}
      />
      <TypedConfirmDialog
        open={dialog === "delete"}
        onOpenChange={(open) => {
          setDialog(open ? "delete" : "none");
        }}
        title={`Delete bundle ${bundle.id}?`}
        description="Deleting a bundle does not uninstall its member packages. This cannot be undone."
        confirmText={bundle.id}
        actionLabel="Delete bundle"
        onConfirm={() => {
          runAsync(async () => {
            try {
              await removeBundle.mutateAsync({ id: bundle.bundleId, ns: bundle.namespace });
              await navigate({ to: "/bundles" });
            } catch (error) {
              setExportState({ busy: false, error });
            }
          });
        }}
      />
    </Page>
  );
}

function BundlePage(): ReactElement {
  const { ns, id } = useParams({ strict: false });
  const namespace = typeof ns === "string" ? ns : "";
  const bundleId = typeof id === "string" ? id : "";
  const bundleQuery = useBundle(namespace, bundleId, {
    query: { enabled: namespace !== "" && bundleId !== "" },
  });

  return (
    <QueryState query={bundleQuery} isEmpty={() => false}>
      {(result) => <BundleDetailBody bundle={result.data} />}
    </QueryState>
  );
}

export { BundlePage };
