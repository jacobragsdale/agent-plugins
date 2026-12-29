import { agentList, connectedAgents, pluginAgents } from "#agent-choices.ts";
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
  DateTime,
  ExternalLinkIcon,
  NativeSelect,
  NativeSelectOption,
  Page,
  Skeleton,
  Table,
  TextLink,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
  UsersIcon,
  toast,
} from "@basis/ui";
import { CodeEditor } from "@basis/ui/editor";
import { Markdown, splitFrontmatter } from "@basis/ui/markdown";
import { Link, useLocation, useNavigate } from "@tanstack/react-router";
import { useEffect, useState, useRef } from "react";
import type { ReactElement } from "react";

import {
  canManageNamespace,
  useAdoptGit,
  useDeletePackage,
  useDetachGit,
  useMe,
  usePackage,
  useRevokePackage,
  useTeamBindings,
  useYankVersion,
} from "#api/client.ts";
import type { Provenance } from "#api/client.ts";
import { hasSkill, isMcpServer, isMixedPackage, qualityTierOf } from "#catalog.ts";
import { AccessPanel } from "#components/access-panel.tsx";
import { notifyError } from "#components/feedback.tsx";
import { PluginIcon, QualityTierBadge } from "#components/package-card.tsx";
import { PluginUsage, SlashCommandPill } from "#components/plugin-usage.tsx";
import {
  allInstalledIds,
  deviceDisplayLabel,
  devicesWithPackage,
  appNames,
  openingHelper,
  hasApps,
  InstallAction,
  needsUpgrade,
  primaryDevice,
  SetupDialog,
  UninstallAction,
} from "#components/setup-banner.tsx";
import { SkillFileExplorer } from "#components/skill-file-explorer.tsx";

function buildGitBrowseUrl(
  provenance: Provenance | null | undefined,
  refKind: "commit" | "branch",
): string | null {
  const repo = provenance?.sourceRepoUrl
    ?.trim()
    .replace(/\/+$/u, "")
    .replace(/\.git$/u, "");
  if (!repo || !/^https?:\/\//iu.test(repo)) return null;
  const gitRef =
    refKind === "commit"
      ? provenance?.sourceCommit?.trim()
      : provenance?.sourceBranch?.trim() || "main";
  if (!gitRef) return null;
  const parts = [provenance?.sourceRoot, provenance?.sourcePath]
    .map((p) => p?.trim().replace(/^\/+|\/+$/gu, ""))
    .filter((p): p is string => Boolean(p && p !== "."));
  const relPath = parts.join("/");

  // Azure DevOps (_git) URL format vs GitHub / GitLab tree format.
  if (repo.includes("/_git/")) {
    const qs = new URLSearchParams();
    qs.set("version", refKind === "commit" ? `GC${gitRef}` : `GB${gitRef}`);
    if (relPath) qs.set("path", `/${relPath}`);
    return `${repo}?${qs.toString()}`;
  }
  const encodedPath = relPath ? `/${relPath.split("/").map(encodeURIComponent).join("/")}` : "";
  return `${repo}/tree/${encodeURIComponent(gitRef)}${encodedPath}`;
}

function MoveToGit({ ns, pkg }: { readonly ns: string; readonly pkg: string }) {
  const bindings = useTeamBindings(ns).data?.filter((b) => !b.revokedAt) ?? [];
  const adoptGit = useAdoptGit(ns, pkg);
  const [chosen, setChosen] = useState("");
  const binding =
    bindings.length === 1 ? bindings[0] : bindings.find((b) => String(b.id) === chosen);
  if (!bindings.length) return null;

  const handleAdoptGit = async () => {
    if (
      !binding ||
      !window.confirm(
        `Move ${ns}/${pkg} to Git?\n\nRepository: ${binding.repoUrl}\nBranch: ${binding.protectedRef}\nFolder: ${binding.sourceRoot}\n\nFrom then on only this repository’s pipeline can publish it. Direct publishing stops.`,
      )
    ) {
      return;
    }
    try {
      await adoptGit.mutateAsync(binding.id);
      toast.add({
        title: `Moved ${ns}/${pkg} to Git. Only its pipeline can publish it now.`,
        type: "success",
      });
    } catch (err) {
      notifyError(err, "Could not move package to Git.");
    }
  };

  return (
    <>
      {bindings.length > 1 && (
        <NativeSelect
          aria-label="Repository"
          value={chosen}
          onChange={(e) => setChosen(e.target.value)}
        >
          <NativeSelectOption value="">Choose a repository</NativeSelectOption>
          {bindings.map((b) => (
            <NativeSelectOption key={b.id} value={String(b.id)}>
              {b.repoUrl}: {b.sourceRoot} ({b.protectedRef})
            </NativeSelectOption>
          ))}
        </NativeSelect>
      )}
      <Button
        type="button"
        size="sm"
        variant="outline"
        onClick={() => void handleAdoptGit()}
        disabled={!binding || adoptGit.isPending}
      >
        Move to Git
      </Button>
    </>
  );
}

export function PackagePage({
  ns,
  pkg,
}: {
  readonly ns: string;
  readonly pkg: string;
}): ReactElement {
  const { data: me, isLoading: setupLoading } = useMe();
  const { data: detail, isLoading, error } = usePackage(ns, pkg);
  const yank = useYankVersion(ns, pkg);
  const revoke = useRevokePackage(ns, pkg);
  const detachGit = useDetachGit(ns, pkg);
  const del = useDeletePackage(ns, pkg);
  const navigate = useNavigate();
  const [connecting, setConnecting] = useState(false);
  const [selectedVersion, setSelectedVersion] = useState<string | null>(null);

  const [showSettings, setShowSettings] = useState(false);
  const [showFiles, setShowFiles] = useState(false);
  const preview = useRef<HTMLDetailsElement>(null);
  const hash = useLocation({ select: (loc) => loc.hash });
  const access = useRef<HTMLDetailsElement>(null);
  useEffect(() => {
    if (!setupLoading && hash === "access" && detail?.id && access.current) {
      access.current.open = true;
      access.current.scrollIntoView({ block: "center" });
    }
  }, [hash, detail?.id, setupLoading]);

  if (isLoading || setupLoading) {
    return (
      <Page title={`${ns}/${pkg}`}>
        <title>{`${ns}/${pkg} · Agent Plugins`}</title>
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
        <title>{`${ns}/${pkg} · Agent Plugins`}</title>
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

  const installedAnywhere = allInstalledIds(me).has(detail.id);
  const primary = primaryDevice(me);
  const multiDevice = (me?.devices.length ?? 0) > 1;
  const installedHere = primary ? (primary.installed ?? []).includes(detail.id) : installedAnywhere;
  const installedDevices = devicesWithPackage(me, detail.id);
  const otherDevices = primary ? installedDevices.filter((d) => d.device !== primary.device) : [];
  const installed = installedHere;
  const isMcp = isMcpServer(detail);
  const pkgHasSkill = hasSkill(detail);
  const isMixed = isMixedPackage(detail);
  const tier = qualityTierOf(detail);
  const publisherName = detail.teamName ?? detail.publisher?.displayName ?? detail.namespace;
  const peerCount =
    detail.peerUsersInDepartment != null && detail.peerUsersInDepartment >= 5
      ? detail.peerUsersInDepartment
      : null;
  const activeVersion =
    selectedVersion ?? detail.version ?? detail.versions.find((v) => !v.purged)?.version ?? null;
  const canPublish = detail.owned || Boolean(me?.admin);
  const canManage = detail.canManage ?? canManageNamespace(me, ns);
  const gitCommitUrl = detail.managedByGit ? buildGitBrowseUrl(detail.provenance, "commit") : null;
  const gitBranchUrl = detail.managedByGit ? buildGitBrowseUrl(detail.provenance, "branch") : null;
  const sideEffects = detail.listing?.sideEffects ?? detail.sideEffects ?? [];
  const capabilities = detail.listing?.capabilities ?? detail.capabilities ?? [];
  const systems = detail.listing?.systems ?? detail.systems ?? [];
  const roles = detail.listing?.roles ?? detail.roles ?? [];
  const summary = detail.listing?.summary ?? detail.summary;
  const approvalRecords = detail.approvalRecords ?? [];
  // Only the publishing team sees versions whose MCP servers nobody approved yet.
  const awaitingReview = detail.versions.find((v) => v.approval === "pending" && !v.yanked);
  const installable =
    !detail.revoked &&
    detail.versions.some(
      (v) => v.version === detail.version && ["approved", "not-required"].includes(v.approval),
    );
  const upgrade = needsUpgrade(me);
  const connected = hasApps(me) ? connectedAgents(primary) : [];
  const single = connected.length === 1 ? agentList(connected) : "";
  const connectorTargets =
    installed && !upgrade && isMcp ? pluginAgents(primary, detail.id, true, false) : [];
  const targets =
    installed && !upgrade ? pluginAgents(primary, detail.id, isMcp, pkgHasSkill) : connected;

  const readmeBody = detail.readme ? splitFrontmatter(detail.readme).body.trim() : "";

  const requirements = detail.mcpServers.flatMap((server) => server.env);
  const mcpPreviewJson = showSettings
    ? JSON.stringify(
        {
          mcpServers: Object.fromEntries(
            detail.mcpServers.map((s) => [
              s.name,
              {
                type: s.transport,
                url: s.url ?? undefined,
                headers: s.headers && Object.keys(s.headers).length > 0 ? s.headers : undefined,
              },
            ]),
          ),
        },
        null,
        2,
      )
    : null;

  const handleYank = async (version: string, currentlyYanked: boolean) => {
    if (
      !currentlyYanked &&
      !window.confirm(`Withdraw v${version} of ${detail.name} from installation?`)
    )
      return;
    const doneMessage = currentlyYanked ? `Restored v${version}.` : `Withdrew v${version}.`;
    try {
      await yank.mutateAsync({ version, yank: !currentlyYanked });
      toast.add({ title: doneMessage, type: "success" });
    } catch (err) {
      notifyError(err, "Could not update version.");
    }
  };

  const handleRevoke = async () => {
    const nextRevoked = !detail.revoked;
    if (
      nextRevoked &&
      !window.confirm(
        `Revoke ${detail.name}? This removes it from users’ agents on their next sync.`,
      )
    )
      return;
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

  const handleDetachGit = async () => {
    if (
      !window.confirm(
        `Detach ${detail.id} from Git? Outstanding CI preview plans will be invalidated and the pipeline will not be able to reclaim it without owner re-adoption.`,
      )
    ) {
      return;
    }
    try {
      await detachGit.mutateAsync();
      toast.add({
        title: `Detached ${detail.id} from Git. Direct publishing is enabled again.`,
        type: "success",
      });
    } catch (err) {
      notifyError(err, "Could not detach package from Git.");
    }
  };

  return (
    <div className="space-y-7">
      <title>{`${detail.name} · Agent Plugins`}</title>
      <div className="flex flex-wrap items-center gap-5">
        <PluginIcon pkg={detail} />
        <div className="min-w-[200px] flex-1">
          <div className="flex flex-wrap items-center gap-2.5">
            <h1 className="text-2xl font-bold tracking-heading wrap-anywhere">{detail.name}</h1>
            <QualityTierBadge
              tier={tier}
              teamVerified={detail.teamVerified}
              directoryLinked={detail.directoryLinked}
              verbose
            />
            {detail.managedByGit && <Badge variant="outline">Git-managed</Badge>}
          </div>
          <p className="mt-1.5 flex flex-wrap items-center gap-x-2 gap-y-1 text-sm text-muted-foreground">
            <span>{isMixed ? "Skill + MCP" : isMcp ? "MCP server" : "Skill"}</span>
            <span aria-hidden="true">·</span>
            <TextLink render={<Link to="/explore" search={{ team: detail.namespace }} />}>
              {publisherName}
            </TextLink>
            {detail.restricted && (
              <>
                <span aria-hidden="true">·</span>
                <span>Limited access</span>
              </>
            )}
            {peerCount !== null && (
              <>
                <span aria-hidden="true">·</span>
                <span className="inline-flex items-center gap-1">
                  <UsersIcon className="size-3.5" aria-hidden="true" />
                  Used by {peerCount} in {me?.department ?? "your department"}
                </span>
              </>
            )}
          </p>
        </div>
        {installedHere ? (
          <div className="flex flex-wrap items-center gap-3">
            <div className="flex flex-col items-end gap-0.5">
              <span className="flex items-center gap-1 text-sm text-success">
                <CheckIcon aria-hidden="true" className="size-5" />
                {multiDevice && primary
                  ? `Installed on ${deviceDisplayLabel(primary)}`
                  : targets.length > 0 && single
                    ? "Installed for " + single
                    : "Installed"}
              </span>
              {otherDevices.length > 0 && (
                <span className="text-xs text-muted-foreground">
                  Also on {otherDevices.map(deviceDisplayLabel).join(", ")}
                </span>
              )}
            </div>
            {upgrade ? (
              <SetupDialog trigger={<Button variant="outline">Update Agent Plugins</Button>} />
            ) : (
              <UninstallAction id={detail.id} name={detail.name} device={primary?.device} />
            )}
          </div>
        ) : (
          <div className="flex flex-wrap items-center gap-3">
            {otherDevices.length > 0 && (
              <span className="text-xs text-muted-foreground">
                Installed on another device ({otherDevices.map(deviceDisplayLabel).join(", ")})
              </span>
            )}
            {installable && (
              <InstallAction
                id={detail.id}
                name={detail.name}
                label={single ? "Install for " + single : "Install"}
              />
            )}
          </div>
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

          {awaitingReview && (
            <Alert variant="warning">
              <AlertTitle>Waiting for review</AlertTitle>
              <AlertDescription>
                Nobody can install v{awaitingReview.version} until an admin approves its MCP
                servers.
              </AlertDescription>
            </Alert>
          )}

          {detail.deprecated && (
            <Alert>
              <AlertTitle>Deprecated</AlertTitle>
              <AlertDescription>
                {detail.deprecated.message ||
                  "This plugin is deprecated and hidden from discovery."}
                {detail.deprecated.replacedBy &&
                  (() => {
                    const [repNs, repPkg] = detail.deprecated.replacedBy.split("/");
                    return repNs && repPkg ? (
                      <>
                        {" "}
                        Use{" "}
                        <TextLink
                          render={<Link to="/p/$ns/$pkg" params={{ ns: repNs, pkg: repPkg }} />}
                        >
                          {detail.deprecated.replacedBy}
                        </TextLink>{" "}
                        instead.
                      </>
                    ) : null;
                  })()}
              </AlertDescription>
            </Alert>
          )}

          {/* Plain-English overview visible by default */}
          <section className="space-y-4 rounded-[16px] border border-edge bg-card p-6">
            <h2 className="text-base font-semibold">What this plugin does</h2>
            {readmeBody ? (
              <Markdown
                content={detail.readme ?? ""}
                frontmatter="strip"
                headingStart="h3"
                leadingTitle="hide"
                width="full"
                // A readme brings its own HTML. Keep it inside this box.
                className="contain-paint"
              />
            ) : (
              <div className="space-y-3 text-sm leading-relaxed text-muted-foreground">
                <p>{detail.description}</p>
                {detail.components.length > 0 && (
                  <ul className="space-y-1.5">
                    {detail.components.map((component) => (
                      <li
                        key={`${component.kind}:${component.name}`}
                        className="flex flex-wrap items-center gap-2"
                      >
                        <Badge variant="neutral" className="text-[11px]">
                          {component.kind === "skill" ? "Skill" : "MCP server"}
                        </Badge>
                        <span className="font-mono text-xs font-medium text-foreground">
                          {component.name}
                        </span>
                        {component.description && (
                          <span className="text-muted-foreground">— {component.description}</span>
                        )}
                      </li>
                    ))}
                  </ul>
                )}
              </div>
            )}

            {installable && (
              <div className="space-y-3 border-t border-border/60 pt-4">
                <PluginUsage
                  pkg={detail}
                  installed={installed && !upgrade}
                  targets={targets}
                  connected={connected}
                  connector={isMcp}
                  connectorActive={connectorTargets.length > 0}
                  surface="detail"
                />
                {detail.managedByGit && (gitBranchUrl || gitCommitUrl) && (
                  <div className="flex flex-wrap items-center gap-2 pt-1 text-xs">
                    {gitBranchUrl && (
                      <ButtonLink
                        size="sm"
                        variant="outline"
                        render={<a href={gitBranchUrl} target="_blank" rel="noreferrer" />}
                      >
                        Edit in Git ({detail.provenance?.sourceBranch ?? "main"})
                        <ExternalLinkIcon className="ml-1.5 size-3" aria-hidden="true" />
                      </ButtonLink>
                    )}
                    {gitCommitUrl && (
                      <ButtonLink
                        size="sm"
                        variant="ghost"
                        render={<a href={gitCommitUrl} target="_blank" rel="noreferrer" />}
                      >
                        View exact revision ({detail.provenance?.sourceCommit?.slice(0, 8)})
                        <ExternalLinkIcon className="ml-1.5 size-3" aria-hidden="true" />
                      </ButtonLink>
                    )}
                  </div>
                )}
              </div>
            )}
          </section>

          {(sideEffects.length > 0 ||
            capabilities.length > 0 ||
            systems.length > 0 ||
            roles.length > 0 ||
            approvalRecords.length > 0) && (
            <section className="space-y-3 rounded-[16px] border border-edge bg-card p-6 text-sm">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <h2 className="text-base font-semibold">Listing &amp; review facts</h2>
                {detail.listingRevision != null && (
                  <Badge variant="outline" className="font-mono">
                    listing rev {detail.listingRevision}
                  </Badge>
                )}
              </div>
              {summary && <p className="text-muted-foreground">{summary}</p>}
              <div className="grid gap-3 sm:grid-cols-2">
                {sideEffects.length > 0 && (
                  <div className="space-y-1">
                    <div className="text-xs font-medium text-muted-foreground">
                      Declared side effects
                    </div>
                    <div className="flex flex-wrap gap-1.5">
                      {sideEffects.map((effect) => (
                        <Badge
                          key={effect}
                          variant={
                            effect === "delete" || effect === "execute"
                              ? "destructive"
                              : effect === "write" || effect === "unknown"
                                ? "warning"
                                : "neutral"
                          }
                        >
                          {effect}
                        </Badge>
                      ))}
                    </div>
                  </div>
                )}
                {systems.length > 0 && (
                  <div className="space-y-1">
                    <div className="text-xs font-medium text-muted-foreground">Systems</div>
                    <div className="flex flex-wrap gap-1.5">
                      {systems.map((sys) => (
                        <Badge key={sys} variant="outline" className="font-mono">
                          {sys}
                        </Badge>
                      ))}
                    </div>
                  </div>
                )}
                {capabilities.length > 0 && (
                  <div className="space-y-1">
                    <div className="text-xs font-medium text-muted-foreground">Capabilities</div>
                    <div className="flex flex-wrap gap-1.5">
                      {capabilities.map((cap) => (
                        <Badge key={cap} variant="neutral" className="font-mono">
                          {cap}
                        </Badge>
                      ))}
                    </div>
                  </div>
                )}
                {roles.length > 0 && (
                  <div className="space-y-1">
                    <div className="text-xs font-medium text-muted-foreground">Audience roles</div>
                    <div className="flex flex-wrap gap-1.5">
                      {roles.map((role) => (
                        <Badge key={role} variant="ghost">
                          {role}
                        </Badge>
                      ))}
                    </div>
                  </div>
                )}
              </div>
              {approvalRecords.length > 0 && (
                <div className="space-y-1.5 border-t border-border/60 pt-3">
                  <div className="text-xs font-medium text-muted-foreground">Review records</div>
                  <ul className="space-y-1 text-xs text-muted-foreground">
                    {approvalRecords.slice(0, 5).map((rec) => (
                      <li key={rec.id} className="flex flex-wrap items-center gap-1.5">
                        <Badge variant={rec.decision === "approved" ? "info" : "warning"}>
                          {rec.scope}: {rec.decision}
                        </Badge>
                        <span>
                          v{rec.version} (rev {rec.listingRevision}) by {rec.reviewer}
                        </span>
                        {rec.evidence && <span>· {rec.evidence}</span>}
                      </li>
                    ))}
                  </ul>
                </div>
              )}
            </section>
          )}

          {requirements.length > 0 && (
            <section className="space-y-3 rounded-[16px] border border-edge bg-card p-6 text-sm">
              <h2 className="text-base font-semibold">What you’ll need</h2>
              <ul className="space-y-2 text-muted-foreground">
                {requirements.map((field, index) => (
                  <li
                    key={index}
                    className="flex flex-wrap items-center gap-x-2 gap-y-1 wrap-anywhere"
                  >
                    <CheckIcon aria-hidden="true" className="size-4 shrink-0 text-primary" />
                    <span>
                      {field.description || field.name}
                      {!field.required && " (optional)"}
                    </span>
                    {field.helpUrl && (
                      <a
                        href={field.helpUrl}
                        target="_blank"
                        rel="noreferrer"
                        className="inline-flex items-center gap-1 font-medium text-primary hover:underline"
                      >
                        Get key <ExternalLinkIcon className="size-3" aria-hidden="true" />
                      </a>
                    )}
                  </li>
                ))}
              </ul>
              {installed && !upgrade && requirements.some((field) => field.required) && (
                <div className="pt-1">
                  <ButtonLink
                    size="sm"
                    variant="outline"
                    render={
                      <a onClick={openingHelper} href={`agent-plugins://configure/${detail.id}`} />
                    }
                  >
                    Check local settings
                  </ButtonLink>
                </div>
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
              ref={preview}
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
                    {canPublish && <TableHead className="text-right">Actions</TableHead>}
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {detail.versions.map((v) => (
                    <TableRow key={v.version}>
                      <TableCell className="font-mono text-xs">
                        {v.purged ? (
                          <span className="text-muted-foreground">v{v.version}</span>
                        ) : (
                          <button
                            type="button"
                            onClick={() => {
                              setSelectedVersion(v.version);
                              setShowFiles(true);
                              requestAnimationFrame(() =>
                                preview.current?.scrollIntoView({ block: "start" }),
                              );
                            }}
                            className={`hover:underline ${activeVersion === v.version ? "font-bold text-primary" : ""}`}
                          >
                            v{v.version}
                          </button>
                        )}
                        {v.purged && (
                          <Badge variant="destructive" className="ml-2">
                            Purged
                          </Badge>
                        )}
                        {v.yanked && (
                          <Badge variant="warning" className="ml-2">
                            Withdrawn
                          </Badge>
                        )}
                        {(v.approval === "pending" || v.approval === "rejected") && (
                          <Badge variant="warning" className="ml-2">
                            {v.approval === "pending" ? "In review" : "Rejected"}
                          </Badge>
                        )}
                      </TableCell>
                      <TableCell className="text-xs text-muted-foreground">
                        <DateTime value={v.publishedAt} />
                      </TableCell>
                      <TableCell className="text-xs text-muted-foreground">
                        {v.changelog ?? "—"}
                      </TableCell>
                      {canPublish && (
                        <TableCell className="text-right">
                          <Button
                            type="button"
                            size="sm"
                            variant="ghost"
                            disabled={v.purged || yank.isPending}
                            title={v.purged ? "Purged versions cannot be restored" : undefined}
                            onClick={() => handleYank(v.version, v.yanked)}
                          >
                            {v.yanked ? "Restore" : "Withdraw"}
                          </Button>
                        </TableCell>
                      )}
                    </TableRow>
                  ))}
                </TableBody>
              </Table>
            </details>
          )}
        </div>

        <div className="min-w-0 space-y-4">
          <section className="space-y-3 rounded-xl border border-edge bg-card p-5">
            <h2 className="font-semibold">{single ? "Your AI agent" : "Your AI agents"}</h2>
            <p className="text-sm text-muted-foreground">
              {upgrade
                ? "Update Agent Plugins to manage your skills here."
                : connected.length
                  ? `Connected to ${appNames(primary, "conjunction")}.`
                  : primary?.setup
                    ? "Scan for AI agents in My setup."
                    : "Connect an AI agent like GitHub Copilot or Cursor before your first install."}
            </p>
            {(connected.length > 0 || primary?.setup) && !connecting ? (
              <ButtonLink variant="outline" render={<Link to="/installed" />}>
                {single ? "Manage " + single : "Manage my AI agents"}
              </ButtonLink>
            ) : (
              <SetupDialog
                onOpenChange={setConnecting}
                id={!installed && !detail.revoked && detail.version ? detail.id : undefined}
                name={detail.name}
                trigger={
                  <Button variant="outline">
                    {upgrade ? "Update Agent Plugins" : "Connect my AI agents"}
                  </Button>
                }
              />
            )}
          </section>

          <details id="access" ref={access} className="space-y-4">
            <summary className="cursor-pointer text-sm font-medium">About this plugin</summary>
            <AccessPanel
              ns={ns}
              pkg={pkg}
              canEdit={canManage}
              canRead={canPublish}
              restricted={detail.restricted}
            />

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
                  <span className="text-muted-foreground">Quality tier</span>
                  <span className="capitalize">{tier}</span>
                </div>
                <div className="flex justify-between">
                  <span className="text-muted-foreground">Publisher</span>
                  <TextLink render={<Link to="/explore" search={{ team: detail.namespace }} />}>
                    {publisherName}
                  </TextLink>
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

                {(canPublish || canManage) && (
                  <div className="flex flex-col gap-2 border-t border-border/60 pt-3">
                    {canPublish && (
                      <div className="space-y-1.5">
                        <span className="block text-muted-foreground">Update in chat</span>
                        <SlashCommandPill command={`/publish update ${detail.id}`} />
                      </div>
                    )}
                    {canManage && detail.managedByGit && (
                      <Button
                        type="button"
                        size="sm"
                        variant="outline"
                        onClick={() => void handleDetachGit()}
                        disabled={detachGit.isPending}
                      >
                        Detach from Git
                      </Button>
                    )}
                    {/* Only a team can register a repository. */}
                    {canManage && !detail.managedByGit && ns !== me?.namespace && (
                      <MoveToGit ns={ns} pkg={pkg} />
                    )}
                    {canManage && (
                      <Button
                        type="button"
                        size="sm"
                        variant="outline"
                        onClick={handleRevoke}
                        disabled={revoke.isPending}
                      >
                        {detail.revoked ? "Restore Package" : "Revoke Package"}
                      </Button>
                    )}
                    {canManage && (
                      <Button
                        type="button"
                        size="sm"
                        variant="destructive"
                        onClick={handleDelete}
                        disabled={del.isPending}
                      >
                        Delete Package
                      </Button>
                    )}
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
