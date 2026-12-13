/* Package detail page (/p/$ns/$pkg): header-slotted line tabs, read-only FileViewer, MCP facts, and sidebar. */

import {
  Badge,
  ErrorAlert,
  Page,
  QueryState,
  Tabs,
  TabsList,
  TabsTrigger,
  TypedConfirmDialog,
} from "@basis/ui";
import { useQueryClient } from "@tanstack/react-query";
import { useNavigate, useParams } from "@tanstack/react-router";
import { useState } from "react";
import type { ReactElement } from "react";

import {
  getPackageQueryKey,
  useDeletePackage,
  useDetachGit,
  useMe,
  usePackage,
  useRevoke,
  useUnrevoke,
} from "#api/client.ts";
import type { PackageDetail } from "#api/client.ts";
import { AccessBadge } from "#components/badges.tsx";
import { FileViewer } from "#components/file-viewer.tsx";
import { McpServerFactsView } from "#components/mcp-server-facts.tsx";
import { ShareDialog } from "#components/share-dialog.tsx";
import { runAsync } from "#domain/async.ts";
import { isTransport, kindLabel } from "#domain/catalog.ts";
import type { Transport } from "#domain/catalog.ts";

import { PackageBanners, PackageOwnerActions } from "./package-header.tsx";
import { PackageSidebar } from "./package-sidebar.tsx";
import { FeedbackTab, ReportsTab, UsageTab } from "./package-tabs.tsx";
import { VersionsTab } from "./package-versions-tab.tsx";

type PackageTab = "overview" | "versions" | "feedback" | "reports" | "usage";

function laneTitle(detail: PackageDetail): string {
  if (detail.lane === "official") {
    return "Official";
  }
  return detail.lane === "team" ? (detail.teamName ?? detail.namespace) : "Personal";
}

function detailTransports(detail: PackageDetail): Transport[] {
  const raw = [
    ...detail.mcpServers.map((server) => server.transport),
    ...detail.components.flatMap((comp) => (comp.transport === null ? [] : [comp.transport])),
  ];
  return [...new Set(raw.filter((item) => isTransport(item)))];
}

function usePackageMutations(detail: PackageDetail, onError: (error: unknown) => void) {
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const detachGit = useDetachGit();
  const revoke = useRevoke();
  const unrevoke = useUnrevoke();
  const removePackage = useDeletePackage();

  const runAndRefresh = async (task: () => Promise<unknown>): Promise<void> => {
    onError(null);
    try {
      await task();
      await queryClient.invalidateQueries({
        queryKey: getPackageQueryKey(detail.namespace, detail.packageId),
      });
    } catch (error) {
      onError(error);
    }
  };

  return {
    handleDetach: (): void => {
      runAsync(async () =>
        runAndRefresh(async () =>
          detachGit.mutateAsync({ ns: detail.namespace, packageId: detail.packageId }),
        ),
      );
    },
    handleRemove: (): void => {
      runAsync(async () => {
        onError(null);
        try {
          await removePackage.mutateAsync({ ns: detail.namespace, packageId: detail.packageId });
          await navigate({ to: "/library" });
        } catch (error) {
          onError(error);
        }
      });
    },
    handleToggleRevoke: (): void => {
      runAsync(async () =>
        runAndRefresh(async () => {
          const mutation = detail.revoked ? unrevoke : revoke;
          await mutation.mutateAsync({ ns: detail.namespace, packageId: detail.packageId });
        }),
      );
    },
  };
}

function PackageTabPanel({
  activeTab,
  activeVersion,
  detail,
  isAdmin,
}: {
  readonly activeTab: PackageTab;
  readonly activeVersion: string | null;
  readonly detail: PackageDetail;
  readonly isAdmin: boolean;
}): ReactElement {
  if (activeTab === "versions") {
    return <VersionsTab detail={detail} isAdmin={isAdmin} />;
  }
  if (activeTab === "feedback") {
    return <FeedbackTab detail={detail} />;
  }
  if (activeTab === "reports" && (detail.owned || isAdmin)) {
    return <ReportsTab detail={detail} />;
  }
  if (activeTab === "usage") {
    return <UsageTab detail={detail} />;
  }
  return (
    <div className="space-y-4">
      <McpServerFactsView servers={detail.mcpServers} trustTier={detail.trustTier} />
      {activeVersion !== null && (
        <FileViewer ns={detail.namespace} packageId={detail.packageId} version={activeVersion} />
      )}
    </div>
  );
}

function PackageContent({
  detail,
  isAdmin,
}: {
  readonly detail: PackageDetail;
  readonly isAdmin: boolean;
}): ReactElement {
  const [activeTab, setActiveTab] = useState<PackageTab>("overview");
  const [dialog, setDialog] = useState<"none" | "share" | "delete">("none");
  const [actionError, setActionError] = useState<unknown>(null);
  const actions = usePackageMutations(detail, setActionError);
  const activeVersion = detail.version ?? detail.versions[0]?.version ?? null;
  const hasMeta = detail.restricted || detail.deprecated !== null || detail.revoked;

  return (
    <Page
      eyebrow={`${kindLabel(detail)} · ${laneTitle(detail)}`}
      title={detail.name}
      breadcrumb={detail.name}
      description={detail.description}
      meta={
        hasMeta ? (
          <div className="flex flex-wrap items-center gap-2">
            <AccessBadge restricted={detail.restricted} sharedWithYou={detail.sharedWithYou} />
            {detail.deprecated !== null && <Badge variant="warning">Deprecated</Badge>}
            {detail.revoked && <Badge variant="destructive">Revoked</Badge>}
          </div>
        ) : undefined
      }
      tabs={
        <Tabs
          value={activeTab}
          onValueChange={(next) => {
            if (
              next === "overview" ||
              next === "versions" ||
              next === "feedback" ||
              next === "reports" ||
              next === "usage"
            ) {
              setActiveTab(next);
            }
          }}
        >
          <TabsList variant="line" aria-label="Package sections">
            <TabsTrigger value="overview">What it does</TabsTrigger>
            <TabsTrigger value="versions">Versions ({String(detail.versions.length)})</TabsTrigger>
            <TabsTrigger value="feedback">Feedback ({String(detail.feedback.open)})</TabsTrigger>
            {(detail.owned || isAdmin) && <TabsTrigger value="reports">Reports</TabsTrigger>}
            <TabsTrigger value="usage">Usage</TabsTrigger>
          </TabsList>
        </Tabs>
      }
      actions={
        <PackageOwnerActions
          detail={detail}
          onShare={() => {
            setDialog("share");
          }}
          onDetachGit={actions.handleDetach}
          onToggleRevoke={actions.handleToggleRevoke}
          onDelete={() => {
            setDialog("delete");
          }}
        />
      }
    >
      <div className="space-y-4">
        {actionError !== null && <ErrorAlert error={actionError} />}
        <PackageBanners detail={detail} />
        <div className="grid grid-cols-1 gap-6 lg:grid-cols-3">
          <div className="lg:col-span-2">
            <PackageTabPanel
              activeTab={activeTab}
              activeVersion={activeVersion}
              detail={detail}
              isAdmin={isAdmin}
            />
          </div>
          <PackageSidebar detail={detail} transports={detailTransports(detail)} />
        </div>
      </div>

      <ShareDialog
        open={dialog === "share"}
        onOpenChange={(open) => {
          setDialog(open ? "share" : "none");
        }}
        ns={detail.namespace}
        itemId={detail.packageId}
        title={detail.name}
      />
      <TypedConfirmDialog
        open={dialog === "delete"}
        onOpenChange={(open) => {
          setDialog(open ? "delete" : "none");
        }}
        title={`Delete ${detail.id}?`}
        description="This permanently deletes the package and its metadata. This cannot be undone."
        confirmText={detail.id}
        actionLabel="Delete package"
        onConfirm={actions.handleRemove}
      />
    </Page>
  );
}

function PackagePage(): ReactElement {
  const { ns, pkg } = useParams({ strict: false });
  const namespace = typeof ns === "string" ? ns : "";
  const packageId = typeof pkg === "string" ? pkg : "";
  const packageQuery = usePackage(namespace, packageId, {
    query: { enabled: namespace !== "" && packageId !== "" },
  });
  const meQuery = useMe();

  return (
    <QueryState query={packageQuery} isEmpty={() => false}>
      {(result) => (
        <PackageContent detail={result.data} isAdmin={meQuery.data?.data.admin ?? false} />
      )}
    </QueryState>
  );
}

export { PackagePage };
