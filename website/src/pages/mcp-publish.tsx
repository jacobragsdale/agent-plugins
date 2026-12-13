/* Guided MCP server publisher (/publish/mcp and /p/$ns/$pkg/edit-mcp) with live compatibility & mcp.json preview. */

import {
  Alert,
  AlertDescription,
  AlertTitle,
  Button,
  Card,
  CardContent,
  CardHeader,
  CardTitle,
  ErrorAlert,
  Page,
  TriangleExclamationPointIcon,
  UnsavedChangesGuard,
} from "@basis/ui";
import { CodeView } from "@basis/ui/markdown";
import { useNavigate, useParams } from "@tanstack/react-router";
import { useState } from "react";
import type { ReactElement } from "react";

import { useMe, usePackage, usePublish } from "#api/client.ts";
import type { PackageDetail, PublishBody } from "#api/client.ts";
import { McpServerFactsView } from "#components/mcp-server-facts.tsx";
import { WorksInList } from "#components/works-in.tsx";
import { runAsync } from "#domain/async.ts";
import { nextVersion, packageIdFor } from "#domain/format.ts";
import { emptyServer, factsOf, mcpFormProblems, mcpJsonText, transportOf } from "#domain/mcp.ts";
import type { ServerForm } from "#domain/mcp.ts";

import { McpMetaCard } from "./mcp-publish-meta-card.tsx";
import type { McpMetaForm } from "./mcp-publish-meta-card.tsx";
import { ServerEditorCard } from "./mcp-publish-cards.tsx";

const initialMeta: McpMetaForm = {
  changelog: "",
  description: "",
  name: "",
  packageId: "",
  space: "",
  tags: "",
};

function resolveMcpTarget(options: {
  readonly existingNs: string;
  readonly existingPkg: string;
  readonly namespaces: readonly string[];
  readonly existingDetail: PackageDetail | undefined;
  readonly meta: McpMetaForm;
}) {
  const { existingDetail, existingNs, existingPkg, meta, namespaces } = options;
  const isUpdate = existingNs !== "" && existingPkg !== "";
  const existingVersions = existingDetail?.versions.map((ver) => ver.version) ?? [];
  const activeSpace = isUpdate ? existingNs : meta.space || (namespaces[0] ?? "");
  const activeName = isUpdate ? (existingDetail?.name ?? existingPkg) : meta.name;
  const activePkgId = isUpdate
    ? existingPkg
    : meta.packageId || packageIdFor(meta.name, activeSpace);
  return {
    activeName,
    activePkgId,
    activeSpace,
    isUpdate,
    namespaces,
    nextVer: nextVersion(existingVersions, "patch"),
  };
}

function useMcpFormState() {
  const params = useParams({ strict: false });
  const existingNs = typeof params.ns === "string" ? params.ns : "";
  const existingPkg = typeof params.pkg === "string" ? params.pkg : "";
  const meQuery = useMe();
  const pkgQuery = usePackage(existingNs, existingPkg, {
    query: { enabled: existingNs !== "" && existingPkg !== "" },
  });
  const [meta, setMeta] = useState<McpMetaForm>(initialMeta);
  const [server, setServer] = useState<ServerForm>(() => emptyServer("warehouse"));
  const [dirty, setDirty] = useState(false);

  const target = resolveMcpTarget({
    existingDetail: pkgQuery.data?.data,
    existingNs,
    existingPkg,
    meta,
    namespaces: meQuery.data?.data.namespaces ?? [],
  });
  return { dirty, existingNs, existingPkg, meta, server, setDirty, setMeta, setServer, target };
}

function McpPublishPage(): ReactElement {
  const { dirty, existingNs, existingPkg, meta, server, setDirty, setMeta, setServer, target } =
    useMcpFormState();
  const publishMutation = usePublish();
  const navigate = useNavigate();
  const [submitError, setSubmitError] = useState<unknown>(null);

  const problems = mcpFormProblems([server]);
  const jsonText = mcpJsonText([server]);

  const handlePublish = async (): Promise<void> => {
    setSubmitError(null);
    const data: PublishBody = {
      files: [new File([jsonText], "mcp.json", { type: "application/json" })],
      paths: ["mcp.json"],
      version: target.nextVer,
      ...(meta.changelog.trim() === "" ? {} : { changelog: meta.changelog.trim() }),
      ...(meta.description.trim() === "" ? {} : { description: meta.description.trim() }),
      ...(target.activeName === "" ? {} : { name: target.activeName }),
      ...(meta.tags.trim() === "" ? {} : { tags: meta.tags.trim() }),
    };
    try {
      await publishMutation.mutateAsync({
        data,
        ns: target.activeSpace,
        packageId: target.activePkgId,
      });
      setDirty(false);
      await navigate({
        params: { ns: target.activeSpace, pkg: target.activePkgId },
        to: "/p/$ns/$pkg",
      });
    } catch (error) {
      setSubmitError(error);
    }
  };

  return (
    <Page
      title={
        target.isUpdate ? `Edit MCP server ${existingNs}/${existingPkg}` : "Publish an MCP server"
      }
      description="Configure a remote HTTPS or local stdio MCP server with live compatibility and mcp.json preview."
    >
      <UnsavedChangesGuard when={dirty} />
      <div className="grid grid-cols-1 gap-6 lg:grid-cols-3">
        <div className="space-y-4 lg:col-span-2">
          {submitError !== null && <ErrorAlert error={submitError} />}
          {problems.length > 0 && (
            <Alert variant="warning">
              <TriangleExclamationPointIcon aria-hidden="true" />
              <AlertTitle>Complete the server details</AlertTitle>
              <AlertDescription>
                <ul className="list-disc pl-5 text-xs">
                  {problems.map((problem) => (
                    <li key={problem.path}>{problem.message}</li>
                  ))}
                </ul>
              </AlertDescription>
            </Alert>
          )}
          <McpMetaCard
            isUpdate={target.isUpdate}
            namespaces={target.namespaces}
            activeSpace={target.activeSpace}
            activePkgId={target.activePkgId}
            nextVer={target.nextVer}
            meta={meta}
            onPatch={(patch) => {
              setMeta((prev) => ({ ...prev, ...patch }));
              setDirty(true);
            }}
          />
          <ServerEditorCard
            server={server}
            onChange={(next) => {
              setServer(next);
              setDirty(true);
            }}
          />
        </div>
        <div className="space-y-4">
          <McpServerFactsView servers={[factsOf(server)]} />
          <Card>
            <CardHeader>
              <CardTitle>Works in</CardTitle>
            </CardHeader>
            <CardContent>
              <WorksInList hasSkills={false} transports={[transportOf(server)]} />
            </CardContent>
          </Card>
          <CodeView code={jsonText} language="json" label="Generated mcp.json preview" />
        </div>
      </div>
      <div className="sticky bottom-0 -mx-5 flex justify-end gap-2 border-t border-border bg-background px-5 py-3">
        <Button
          type="button"
          disabled={
            publishMutation.isPending ||
            problems.length > 0 ||
            target.activeSpace === "" ||
            target.activePkgId === ""
          }
          onClick={() => {
            runAsync(handlePublish);
          }}
        >
          {publishMutation.isPending ? "Publishing…" : `Publish MCP v${target.nextVer}`}
        </Button>
      </div>
    </Page>
  );
}

export { McpPublishPage };
