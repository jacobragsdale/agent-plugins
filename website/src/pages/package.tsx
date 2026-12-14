import {
  Alert,
  AlertDescription,
  AlertTitle,
  Badge,
  Button,
  ButtonLink,
  Card,
  CardContent,
  CardHeader,
  CardTitle,
  CheckIcon,
  CopyButton,
  DateTime,
  ExternalLinkIcon,
  Page,
  Skeleton,
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
  toast,
} from "@basis/ui";
import { CodeEditor } from "@basis/ui/editor";
import { useNavigate } from "@tanstack/react-router";
import { useState } from "react";
import type { ReactElement } from "react";

import {
  useDeletePackage,
  useMe,
  usePackage,
  useRevokePackage,
  useYankVersion,
} from "#api/client.ts";
import {
  InstallAction,
  SetupDialog,
  hasApps,
  needsUpgrade,
  formatAgentName,
} from "#components/setup-banner.tsx";
import { PluginIcon } from "#components/package-card.tsx";
import { AccessPanel } from "#components/access-panel.tsx";
import { SkillFileExplorer } from "#components/skill-file-explorer.tsx";

const AUTH_LABELS: Readonly<Record<string, string>> = {
  entra: "your Microsoft work account",
  negotiate: "your Windows sign-in",
};

function notifyError(err: unknown, fallback: string): void {
  toast.add({
    title: err instanceof Error ? err.message : fallback,
    type: "destructive",
  });
}

export function PackagePage({
  ns,
  pkg,
}: {
  readonly ns: string;
  readonly pkg: string;
}): ReactElement {
  const { data: me } = useMe();
  const { data: detail, isLoading, error } = usePackage(ns, pkg);
  const yank = useYankVersion(ns, pkg);
  const revoke = useRevokePackage(ns, pkg);
  const del = useDeletePackage(ns, pkg);
  const navigate = useNavigate();
  const [selectedVersion, setSelectedVersion] = useState<string | null>(null);

  const [showSettings, setShowSettings] = useState(false);
  const [showFiles, setShowFiles] = useState(false);

  if (isLoading) {
    return (
      <Page title={`${ns}/${pkg}`}>
        <div className="space-y-4">
          <Skeleton className="h-24 rounded-md" />
          <Skeleton className="h-[520px] rounded-md" />
        </div>
      </Page>
    );
  }

  if (error || !detail) {
    return (
      <Page title={`${ns}/${pkg}`}>
        <Alert variant="destructive">
          <AlertTitle>Package unavailable</AlertTitle>
          <AlertDescription>
            {error instanceof Error
              ? error.message
              : "This package does not exist or your role does not grant access to it."}
          </AlertDescription>
        </Alert>
      </Page>
    );
  }

  const installed = (me?.app?.installed ?? []).includes(detail.id);
  const isMcp = detail.kind === "mcp" || detail.mcpServers.length > 0;
  const activeVersion = selectedVersion ?? detail.version ?? detail.versions[0]?.version ?? null;
  const canEdit = detail.owned || Boolean(me?.admin);
  const agentPrompt = installed
    ? `Help me get started with ${detail.name}. What can I ask you to do, and what do you need from me?`
    : `Find ${detail.name} in the company marketplace and show me an example of how I could use it.`;
  const upgrade = needsUpgrade(me);
  const apps = hasApps(me) ? me?.app?.agents?.map(formatAgentName).join(", ") : undefined;

  const requirements = detail.mcpServers.flatMap((server) => server.env);
  const signIns = [
    ...new Set(detail.mcpServers.map((server) => AUTH_LABELS[server.auth ?? ""]).filter(Boolean)),
  ];
  const mcpPreviewJson = showSettings
    ? JSON.stringify(
        {
          mcpServers: Object.fromEntries(
            detail.mcpServers.map((s) => [
              s.name,
              {
                auth: s.auth ?? undefined,
                type: s.transport,
                url: s.url ?? undefined,
              },
            ]),
          ),
        },
        null,
        2,
      )
    : null;

  const handleYank = async (version: string, currentlyYanked: boolean) => {
    const doneMessage = currentlyYanked ? `Restored v${version}.` : `Yanked v${version}.`;
    try {
      await yank.mutateAsync({ version, yank: !currentlyYanked });
      toast.add({ title: doneMessage, type: "success" });
    } catch (err) {
      notifyError(err, "Could not update version.");
    }
  };

  const handleRevoke = async () => {
    const nextRevoked = !detail.revoked;
    const doneMessage = detail.revoked ? "Package restored." : "Package revoked.";
    try {
      await revoke.mutateAsync(nextRevoked);
      toast.add({ title: doneMessage, type: "success" });
    } catch (err) {
      notifyError(err, "Could not update revocation.");
    }
  };

  const handleDelete = async () => {
    if (!window.confirm(`Permanently delete ${detail.id} and all its versions?`)) return;
    try {
      await del.mutateAsync();
      toast.add({ title: `Deleted ${detail.id}.`, type: "success" });
      void navigate({ to: "/" });
    } catch (err) {
      notifyError(err, "Could not delete package.");
    }
  };

  return (
    <div className="space-y-7">
      <div className="flex flex-wrap items-center gap-5">
        <PluginIcon pkg={detail} />
        <div className="min-w-[200px] flex-1">
          <h1 className="text-2xl font-bold tracking-heading wrap-anywhere">{detail.name}</h1>
          <p className="mt-1 text-sm text-muted-foreground">
            {isMcp ? "MCP server" : "Skill"} ·{" "}
            {detail.teamName ?? detail.publisher?.displayName ?? detail.namespace}{" "}
            {detail.restricted && "· Limited access"}
          </p>
        </div>
        {installed ? (
          <div className="flex items-center gap-3">
            <span className="flex items-center gap-1 text-sm text-success">
              <CheckIcon aria-hidden="true" className="size-5" />
              Installed
            </span>
            {upgrade ? (
              <SetupDialog trigger={<Button variant="outline">Update Agent Plugins</Button>} />
            ) : (
              <ButtonLink
                variant="outline"
                render={<a href={`agent-plugins://uninstall/${detail.id}`} />}
              >
                Uninstall
              </ButtonLink>
            )}
          </div>
        ) : (
          !detail.revoked && detail.version && <InstallAction id={detail.id} name={detail.name} />
        )}
      </div>
      <p className="max-w-3xl text-base leading-relaxed text-muted-foreground">
        {detail.description}
      </p>
      <div className="grid gap-6 lg:grid-cols-[minmax(0,1fr)_300px]">
        <div className="min-w-0 space-y-6">
          {detail.revoked && (
            <Alert variant="destructive">
              <AlertTitle>Revoked</AlertTitle>
              <AlertDescription>
                This package has been revoked and will be removed on the next sync.
              </AlertDescription>
            </Alert>
          )}

          {!detail.revoked && detail.version && (
            <section className="space-y-3 rounded-[16px] border border-edge bg-card p-6">
              <h2 className="font-semibold">
                {installed ? "Try it in a new chat" : "How to use this plugin"}
              </h2>
              <p className="text-sm text-muted-foreground">
                {installed
                  ? "Restart your AI app after installing."
                  : "Select Install and confirm the details on your computer. Then restart your AI app."}{" "}
                {isMcp
                  ? "Ask your assistant to use this tool."
                  : "Describe your task and ask your assistant to use this skill."}
              </p>
              {hasApps(me) && (
                <div className="flex items-start gap-3 rounded-xl bg-primary/5 p-4 text-sm wrap-anywhere">
                  <span>“{agentPrompt}”</span>
                  <CopyButton value={agentPrompt} label="Copy prompt" />
                </div>
              )}
            </section>
          )}
          {(signIns.length > 0 || requirements.length > 0) && (
            <section className="space-y-3 rounded-[16px] border border-edge bg-card p-6 text-sm">
              <h2 className="text-base font-semibold">What you’ll need</h2>
              {signIns.map((signIn) => (
                <p key={signIn}>This plugin uses {signIn}.</p>
              ))}
              {requirements.map((field, index) => (
                <p key={index} className="wrap-anywhere">
                  {field.description || field.name}
                  {!field.required && " (optional)"}
                  {field.helpUrl && (
                    <a
                      href={field.helpUrl}
                      target="_blank"
                      rel="noreferrer"
                      className="ml-2 inline-flex items-center gap-1 text-primary underline"
                    >
                      Get key <ExternalLinkIcon className="size-3" />
                    </a>
                  )}
                </p>
              ))}
              {installed && !upgrade && requirements.some((field) => field.required) && (
                <ButtonLink
                  variant="outline"
                  render={<a href={`agent-plugins://configure/${detail.id}`} />}
                >
                  Finish setup
                </ButtonLink>
              )}
            </section>
          )}

          {detail.mcpServers.length > 0 && (
            <details
              className="space-y-4"
              onToggle={(event) => setShowSettings(event.currentTarget.open)}
            >
              <summary className="cursor-pointer font-semibold">Preview server settings</summary>
              {mcpPreviewJson && (
                <CodeEditor
                  value={mcpPreviewJson}
                  language="json"
                  readOnly
                  height={220}
                  label="mcp.json"
                  showCopy
                />
              )}
            </details>
          )}

          {activeVersion && (
            <details
              className="space-y-4"
              open={showFiles}
              onToggle={(event) => setShowFiles(event.currentTarget.open)}
            >
              <summary className="cursor-pointer text-base font-semibold">
                Preview files · {activeVersion}
              </summary>
              {showFiles && (
                <SkillFileExplorer key={activeVersion} ns={ns} pkg={pkg} version={activeVersion} />
              )}
            </details>
          )}

          {/* Version History */}
          {detail.versions.length > 0 && (
            <details>
              <summary className="mb-3 cursor-pointer font-semibold">Version history</summary>
              <Table>
                <TableHeader>
                  <TableRow>
                    <TableHead>Version</TableHead>
                    <TableHead>Published</TableHead>
                    <TableHead>Changelog</TableHead>
                    <TableHead className="text-right">Actions</TableHead>
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {detail.versions.map((v) => (
                    <TableRow key={v.version}>
                      <TableCell className="font-mono text-xs">
                        <button
                          type="button"
                          onClick={() => {
                            setSelectedVersion(v.version);
                            setShowFiles(true);
                          }}
                          className={`hover:underline ${activeVersion === v.version ? "font-bold text-primary" : ""}`}
                        >
                          v{v.version}
                        </button>
                        {v.yanked && (
                          <Badge variant="warning" className="ml-2">
                            Yanked
                          </Badge>
                        )}
                      </TableCell>
                      <TableCell className="text-xs text-muted-foreground">
                        <DateTime value={v.publishedAt} />
                      </TableCell>
                      <TableCell className="text-xs text-muted-foreground">
                        {v.changelog ?? "—"}
                      </TableCell>
                      <TableCell className="text-right">
                        {canEdit && (
                          <Button
                            type="button"
                            size="sm"
                            variant="ghost"
                            onClick={() => handleYank(v.version, v.yanked)}
                          >
                            {v.yanked ? "Restore" : "Yank"}
                          </Button>
                        )}
                      </TableCell>
                    </TableRow>
                  ))}
                </TableBody>
              </Table>
            </details>
          )}
        </div>
        <div className="min-w-0 space-y-4">
          <section className="space-y-3 rounded-xl border border-edge bg-card p-5">
            <h2 className="font-semibold">Your AI apps</h2>
            <p className="text-sm text-muted-foreground">
              {upgrade
                ? "Update Agent Plugins to manage your skills here."
                : apps
                  ? `Last connected to ${apps}.`
                  : "Connect an app like Copilot or Cursor before your first install."}
            </p>
            <SetupDialog
              trigger={
                <Button variant="outline">
                  {upgrade
                    ? "Update Agent Plugins"
                    : apps
                      ? "Set up another computer"
                      : "Connect my apps"}
                </Button>
              }
            />
          </section>
          <details className="space-y-4">
            <summary className="cursor-pointer text-sm font-medium">About this plugin</summary>
            <AccessPanel ns={ns} pkg={pkg} canEdit={canEdit} restricted={detail.restricted} />

            {/* Metadata & Owner Actions */}
            <Card>
              <CardHeader className="pb-2">
                <CardTitle className="text-sm font-semibold">Details</CardTitle>
              </CardHeader>
              <CardContent className="space-y-2 text-xs">
                <div className="flex justify-between">
                  <span className="text-muted-foreground">Package ID</span>
                  <span className="font-mono">{detail.id}</span>
                </div>
                <div className="flex justify-between">
                  <span className="text-muted-foreground">Publisher</span>
                  <span>
                    {detail.teamName ?? detail.publisher?.displayName ?? detail.namespace}
                  </span>
                </div>
                <div className="flex justify-between">
                  <span className="text-muted-foreground">Active Users</span>
                  <span>{detail.activeUsers}</span>
                </div>
                {detail.tags.length > 0 && (
                  <div className="flex flex-wrap gap-1 pt-1">
                    {detail.tags.map((t) => (
                      <Badge key={t} variant="ghost">
                        #{t}
                      </Badge>
                    ))}
                  </div>
                )}

                {canEdit && (
                  <div className="flex flex-col gap-1.5 border-t border-border/60 pt-3">
                    <Button
                      type="button"
                      size="sm"
                      variant="outline"
                      onClick={handleRevoke}
                      disabled={revoke.isPending}
                    >
                      {detail.revoked ? "Restore Package" : "Revoke Package"}
                    </Button>
                    <Button
                      type="button"
                      size="sm"
                      variant="destructive"
                      onClick={handleDelete}
                      disabled={del.isPending}
                    >
                      Delete Package
                    </Button>
                  </div>
                )}
              </CardContent>
            </Card>
          </details>
        </div>
      </div>
    </div>
  );
}
