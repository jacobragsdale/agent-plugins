import {
  Alert,
  AlertDescription,
  AlertTitle,
  Badge,
  Button,
  ButtonLink,
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
  CheckIcon,
  DateTime,
  Input,
  Label,
  Num,
  Pct,
  SearchIcon,
  Skeleton,
  StatCard,
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
  Tabs,
  TabsContent,
  TabsList,
  TabsTrigger,
  Trash2Icon,
  XIcon,
  toast,
} from "@basis/ui";
import { Link } from "@tanstack/react-router";
import { useEffect, useState } from "react";
import type { FormEvent, ReactElement } from "react";

import {
  useAdminAudit,
  useAdminOverview,
  useAdminPackages,
  useAdminRevokePackage,
  useAdminReviews,
  useAdminTaxonomy,
  useAdminTeams,
  useDecideReview,
  useDeleteTaxonomySystem,
  useMe,
  usePromoteOfficial,
  useUpsertTaxonomySystem,
  useVerifyTeam,
} from "#api/client.ts";
import type { AdminPackageRow, AdminTeamRow, PublicReview, QualityTier } from "#api/client.ts";
import { QualityTierBadge } from "#components/package-card.tsx";
import { formatAgentName } from "#components/setup-banner.tsx";

import { RefreshButton, confirmRemoval } from "#components/feedback.tsx";

function notifyError(err: unknown, fallback: string): void {
  toast.add({
    title: err instanceof Error ? err.message : fallback,
    type: "destructive",
  });
}

function asQualityTier(value: string): QualityTier {
  if (value === "official" || value === "team" || value === "community") return value;
  return "community";
}

function ReviewCard({ review }: { readonly review: PublicReview }): ReactElement {
  const decide = useDecideReview();
  const [note, setNote] = useState("");

  async function submit(decision: "approve" | "reject") {
    const trimmed = note.trim();
    if (decision === "reject" && !trimmed) {
      toast.add({
        title: `Explain why you’re rejecting ${review.id} v${review.version}.`,
        type: "destructive",
      });
      return;
    }
    const request = {
      decision,
      version: review.version,
      note: trimmed || undefined,
    };
    const doneMessage =
      decision === "approve"
        ? `Approved ${review.id} v${review.version}.`
        : `Rejected ${review.id} v${review.version}.`;
    try {
      await decide.mutateAsync({
        ns: review.namespace,
        pkg: review.packageId,
        request,
      });
      toast.add({ title: doneMessage, type: "success" });
    } catch (err) {
      notifyError(err, "Could not record review decision.");
    }
  }

  return (
    <Card>
      <CardHeader className="pb-3">
        <div className="flex flex-wrap items-start justify-between gap-3">
          <div className="space-y-1">
            <div className="flex flex-wrap items-center gap-2">
              <CardTitle className="text-base">
                <Link
                  to="/p/$ns/$pkg"
                  params={{ ns: review.namespace, pkg: review.packageId }}
                  className="hover:underline"
                >
                  {review.name}
                </Link>
              </CardTitle>
              <Badge variant="outline" className="font-mono">
                v{review.version}
              </Badge>
              {review.liveVersion && (
                <Badge variant="ghost" className="font-mono">
                  live v{review.liveVersion}
                </Badge>
              )}
              {review.trustTier && <Badge variant="warning">{review.trustTier}</Badge>}
            </div>
            <CardDescription>
              <span className="font-mono">{review.id}</span> · Published by {review.publishedBy} ·{" "}
              <DateTime value={review.publishedAt} /> · Audience: {review.audience} ·{" "}
              {review.installedBase} installed
            </CardDescription>
          </div>
          <ButtonLink
            size="sm"
            variant="outline"
            render={
              <Link to="/p/$ns/$pkg" params={{ ns: review.namespace, pkg: review.packageId }} />
            }
          >
            Inspect package
          </ButtonLink>
        </div>
      </CardHeader>
      <CardContent className="space-y-4 text-sm">
        {(review.sideEffects?.length ?? 0) > 0 && (
          <div className="flex flex-wrap items-center gap-1.5 text-xs">
            <span className="font-medium text-muted-foreground">Declared side effects:</span>
            {review.sideEffects?.map((effect) => (
              <Badge
                key={effect}
                variant={
                  effect === "delete" || effect === "execute"
                    ? "destructive"
                    : effect === "write" || effect === "unknown"
                      ? "warning"
                      : "secondary"
                }
              >
                {effect}
              </Badge>
            ))}
          </div>
        )}
        {(review.contradictions?.length ?? 0) > 0 && (
          <Alert variant="destructive">
            <AlertTitle>Declared vs observed contradictions</AlertTitle>
            <AlertDescription>
              <ul className="list-disc pl-4 text-xs">
                {review.contradictions?.map((c) => (
                  <li key={c}>{c}</li>
                ))}
              </ul>
            </AlertDescription>
          </Alert>
        )}
        {review.changelog && (
          <p className="rounded-md bg-muted/40 px-3 py-2 text-xs text-muted-foreground">
            {review.changelog}
          </p>
        )}

        {review.mcpServers.length > 0 && (
          <div className="space-y-2">
            <h3 className="text-xs font-semibold uppercase tracking-wide text-muted-foreground">
              MCP servers ({review.mcpServers.length})
            </h3>
            <div className="space-y-2">
              {review.mcpServers.map((server) => (
                <div
                  key={server.name}
                  className="rounded-lg border border-border/70 bg-muted/20 p-3 text-xs"
                >
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="font-semibold text-foreground">{server.name}</span>
                    <Badge variant="secondary">{server.transport}</Badge>
                    {server.auth && <Badge variant="outline">auth: {server.auth}</Badge>}
                    {server.runtime && <Badge variant="ghost">{server.runtime}</Badge>}
                  </div>
                  {server.url && (
                    <p className="mt-1.5 font-mono text-muted-foreground wrap-anywhere">
                      {server.url}
                    </p>
                  )}
                  {server.command && (
                    <p className="mt-1.5 font-mono text-muted-foreground wrap-anywhere">
                      {server.command} {(server.args ?? []).join(" ")}
                    </p>
                  )}
                  {server.env.length > 0 && (
                    <p className="mt-1.5 text-muted-foreground">
                      Env vars: {server.env.map((e) => e.name).join(", ")}
                    </p>
                  )}
                </div>
              ))}
            </div>
          </div>
        )}

        <div className="flex flex-wrap items-center gap-3 border-t border-border/60 pt-3">
          <Input
            aria-label={`Review note for ${review.id}`}
            placeholder="Explain a rejection. Optional for approval."
            value={note}
            onChange={(e) => setNote(e.target.value)}
            className="min-w-[240px] flex-1"
          />
          <div className="flex items-center gap-2">
            <Button
              type="button"
              size="sm"
              disabled={decide.isPending}
              onClick={() => void submit("approve")}
            >
              <CheckIcon data-icon="inline-start" aria-hidden="true" />
              {decide.isPending && decide.variables.request.decision === "approve"
                ? "Approving…"
                : `Approve v${review.version}`}
            </Button>
            <Button
              type="button"
              size="sm"
              variant="destructive"
              disabled={decide.isPending}
              onClick={() => void submit("reject")}
            >
              <XIcon data-icon="inline-start" aria-hidden="true" />
              {decide.isPending && decide.variables.request.decision === "reject"
                ? "Rejecting…"
                : `Reject v${review.version}`}
            </Button>
          </div>
        </div>
      </CardContent>
    </Card>
  );
}

function GovernanceRow({ row }: { readonly row: AdminPackageRow }): ReactElement {
  const promote = usePromoteOfficial();
  const revoke = useAdminRevokePackage();
  const nativeOfficial = row.namespace === "official" && !row.officialOverride;

  async function toggleOfficial() {
    const next = !row.officialOverride;
    const doneMessage = next
      ? `Promoted ${row.name} to Official.`
      : `Removed Official override from ${row.name}.`;
    try {
      await promote.mutateAsync({ ns: row.namespace, pkg: row.packageId, official: next });
      toast.add({ title: doneMessage, type: "success" });
    } catch (err) {
      notifyError(err, "Could not update Official status.");
    }
  }

  async function toggleRevoke() {
    const next = !row.revoked;
    if (
      next &&
      !window.confirm(`Revoke ${row.name}? This removes it from users’ agents on their next sync.`)
    )
      return;
    const doneMessage = next ? `Revoked ${row.name}.` : `Restored ${row.name}.`;
    try {
      await revoke.mutateAsync({ ns: row.namespace, pkg: row.packageId, revoke: next });
      toast.add({ title: doneMessage, type: "success" });
    } catch (err) {
      notifyError(err, "Could not update revocation status.");
    }
  }

  return (
    <TableRow>
      <TableCell>
        <div className="space-y-0.5">
          <Link
            to="/p/$ns/$pkg"
            params={{ ns: row.namespace, pkg: row.packageId }}
            className="font-medium hover:underline"
          >
            {row.name}
          </Link>
          <div className="flex items-center gap-1.5 font-mono text-xs text-muted-foreground">
            <span>{row.id}</span>
            <span>·</span>
            <span>{row.kind === "mcp" ? "MCP" : "Skill"}</span>
          </div>
        </div>
      </TableCell>
      <TableCell>
        <div className="flex flex-wrap items-center gap-1.5">
          <QualityTierBadge tier={row.qualityTier} teamVerified={row.teamVerified} />
          {row.officialOverride && (
            <span className="text-[11px] text-muted-foreground">override</span>
          )}
        </div>
      </TableCell>
      <TableCell className="text-xs capitalize text-muted-foreground">
        {row.effectiveVisibility}
      </TableCell>
      <TableCell className="text-right">
        <Num value={row.activeUsers} />
      </TableCell>
      <TableCell>
        {row.revoked ? (
          <Badge variant="destructive">Revoked</Badge>
        ) : row.liveVersion ? (
          <span className="font-mono text-xs text-muted-foreground">v{row.liveVersion}</span>
        ) : (
          <Badge variant="outline">Unpublished</Badge>
        )}
      </TableCell>
      <TableCell className="text-right">
        <div className="flex flex-wrap justify-end gap-1.5">
          {nativeOfficial ? (
            <span className="self-center px-2 text-xs text-muted-foreground">Official lane</span>
          ) : (
            <Button
              type="button"
              size="sm"
              variant="outline"
              disabled={promote.isPending}
              onClick={() => void toggleOfficial()}
            >
              {row.officialOverride ? "Remove Official" : "Promote to Official"}
            </Button>
          )}
          <Button
            type="button"
            size="sm"
            variant={row.revoked ? "outline" : "destructive"}
            disabled={revoke.isPending}
            onClick={() => void toggleRevoke()}
          >
            {row.revoked ? "Restore" : "Revoke"}
          </Button>
          <ButtonLink
            size="sm"
            variant="ghost"
            render={
              <Link
                to="/p/$ns/$pkg"
                hash="access"
                params={{ ns: row.namespace, pkg: row.packageId }}
              />
            }
          >
            Access
          </ButtonLink>
        </div>
      </TableCell>
    </TableRow>
  );
}

export function AdminPage(): ReactElement {
  const me = useMe();
  const isAdmin = Boolean(me.data?.admin);
  const [pkgQuery, setPkgQuery] = useState("");
  const [debouncedPkgQuery, setDebouncedPkgQuery] = useState("");

  useEffect(() => {
    const timer = window.setTimeout(() => setDebouncedPkgQuery(pkgQuery.trim()), 150);
    return () => window.clearTimeout(timer);
  }, [pkgQuery]);

  const overview = useAdminOverview(isAdmin);
  const reviews = useAdminReviews(isAdmin);
  const packages = useAdminPackages(debouncedPkgQuery, isAdmin);
  const audit = useAdminAudit(100, isAdmin);
  const adminTeams = useAdminTeams(isAdmin);
  const verifyTeam = useVerifyTeam();
  const taxonomy = useAdminTaxonomy(isAdmin);
  const upsertSystem = useUpsertTaxonomySystem();
  const deleteSystem = useDeleteTaxonomySystem();

  const [editing, setEditing] = useState(false);
  const [sysId, setSysId] = useState("");
  const [sysName, setSysName] = useState("");
  const [sysAliases, setSysAliases] = useState("");
  const [sysOwningTeam, setSysOwningTeam] = useState("");
  const [sysGroups, setSysGroups] = useState("");

  if (me.isLoading) {
    return (
      <div className="space-y-4">
        <Skeleton className="h-10 w-64" />
        <div className="grid gap-4 sm:grid-cols-2 lg:grid-cols-4">
          {[1, 2, 3, 4].map((n) => (
            <Skeleton key={n} className="h-28 rounded-xl" />
          ))}
        </div>
      </div>
    );
  }

  if (me.isError)
    return (
      <div role="alert">
        Couldn’t check your admin access.
        <RefreshButton checks={{ account: me.refetch }} />
      </div>
    );
  if (!isAdmin) {
    return (
      <Alert variant="destructive">
        <AlertTitle>Admin access required</AlertTitle>
        <AlertDescription>
          You need administrator permissions to view this dashboard.{" "}
          <Link to="/" className="underline">
            Return to Discover
          </Link>
        </AlertDescription>
      </Alert>
    );
  }

  const agentEntries = Object.entries(overview.data?.agentMix ?? {}).sort((a, b) => b[1] - a[1]);
  const totalAgentUsers = agentEntries.reduce((sum, [, count]) => sum + count, 0);
  const pendingCount = reviews.data?.length ?? overview.data?.pendingReviews;

  async function toggleVerifyTeam(team: AdminTeamRow) {
    const next = !team.verified;
    if (
      !next &&
      !window.confirm(`Remove verification from ${team.displayName}? This affects recommendations.`)
    )
      return;
    const note = next ? "Verified by admin in portal" : undefined;
    const doneMessage = next
      ? `Verified ${team.displayName} (${team.namespace}).`
      : `Removed verification from ${team.displayName}.`;
    try {
      await verifyTeam.mutateAsync({
        ns: team.namespace,
        verified: next,
        note,
      });
      toast.add({
        title: doneMessage,
        type: "success",
      });
    } catch (err) {
      notifyError(err, "Could not update team verification.");
    }
  }

  async function handleSaveSystem(e: FormEvent) {
    e.preventDefault();
    const id = sysId.trim().toLowerCase();
    const name = sysName.trim();
    if (!id || !name) return;
    if (!editing && taxonomy.data?.systems.some((system) => system.id === id)) {
      toast.add({
        title: "This system already exists. Choose Edit on its row to change it.",
        type: "warning",
      });
      return;
    }
    const splitCsv = (raw: string) =>
      raw
        .split(",")
        .map((s) => s.trim())
        .filter(Boolean);
    const aliases = splitCsv(sysAliases);
    const owningTeam = sysOwningTeam.trim() || undefined;
    const approvedGroups = splitCsv(sysGroups);
    try {
      await upsertSystem.mutateAsync({
        id,
        name,
        aliases,
        owningTeam,
        approvedGroups,
      });
      setEditing(false);
      setSysId("");
      setSysName("");
      setSysAliases("");
      setSysOwningTeam("");
      setSysGroups("");
      toast.add({ title: `Saved taxonomy system ${id}.`, type: "success" });
    } catch (err) {
      notifyError(err, "Could not save taxonomy system.");
    }
  }

  return (
    <div className="space-y-6">
      <div className="flex flex-wrap items-center justify-between gap-4">
        <div>
          <h1 className="text-2xl font-bold tracking-heading">Admin dashboard</h1>
          <p className="mt-1 text-sm text-muted-foreground">
            Track usage, review submissions and manage access.
          </p>
        </div>
        <RefreshButton
          success="Dashboard refreshed"
          checks={{
            overview: overview.refetch,
            reviews: reviews.refetch,
            plugins: packages.refetch,
            audit: audit.refetch,
            teams: adminTeams.refetch,
            taxonomy: taxonomy.refetch,
          }}
        />
      </div>

      <Tabs defaultValue="adoption">
        <TabsList className="h-auto max-w-full flex-wrap justify-start">
          <TabsTrigger value="adoption">Adoption</TabsTrigger>
          <TabsTrigger value="reviews" className="gap-2">
            Reviews
            <span className="inline-flex min-w-8 justify-center tabular-nums">
              {pendingCount ? (
                <Badge variant="warning">{pendingCount}</Badge>
              ) : (
                "(" + (pendingCount ?? "…") + ")"
              )}
            </span>
          </TabsTrigger>
          <TabsTrigger value="teams">
            Teams <span className="min-w-8 tabular-nums">({adminTeams.data?.length ?? "…"})</span>
          </TabsTrigger>
          <TabsTrigger value="taxonomy">Taxonomy</TabsTrigger>
          <TabsTrigger value="governance">Plugins &amp; audit</TabsTrigger>
        </TabsList>

        {/* 1. Adoption & Health */}
        <TabsContent value="adoption" className="mt-6 space-y-6">
          {overview.isError ? (
            <Alert variant="destructive">
              <AlertTitle>Could not load overview</AlertTitle>
              <AlertDescription>
                {overview.error instanceof Error
                  ? overview.error.message
                  : "Check your connection and try again."}
              </AlertDescription>
            </Alert>
          ) : (
            <>
              <div className="grid gap-4 sm:grid-cols-2 lg:grid-cols-4">
                <StatCard
                  label="Active users (7d)"
                  value={<Num value={overview.data?.activeUsers7d ?? 0} />}
                  loading={overview.isLoading}
                />
                <StatCard
                  label="Active users (30d)"
                  value={<Num value={overview.data?.activeUsers30d ?? 0} />}
                  loading={overview.isLoading}
                />
                <StatCard
                  label="Official plugins"
                  value={<Num value={overview.data?.officialPackages ?? 0} />}
                  footnote={
                    overview.data
                      ? `of ${String(overview.data.totalPackages)} total · ${String(overview.data.revokedPackages)} revoked`
                      : undefined
                  }
                  loading={overview.isLoading}
                />
                <StatCard
                  label="Pending reviews"
                  value={<Num value={overview.data?.pendingReviews ?? 0} />}
                  footnote={overview.data ? `${String(overview.data.totalTeams)} teams` : undefined}
                  loading={overview.isLoading}
                />
              </div>

              <div className="grid gap-6 lg:grid-cols-2">
                <Card>
                  <CardHeader>
                    <CardTitle className="text-base">AI agent usage</CardTitle>
                    <CardDescription>Connected assistants across active users.</CardDescription>
                  </CardHeader>
                  <CardContent>
                    {overview.isLoading ? (
                      <Skeleton className="h-32" />
                    ) : agentEntries.length === 0 ? (
                      <p className="text-sm text-muted-foreground">No active agent reports yet.</p>
                    ) : (
                      <ul className="space-y-3 text-sm">
                        {agentEntries.map(([agent, count]) => {
                          const share = totalAgentUsers > 0 ? (count / totalAgentUsers) * 100 : 0;
                          return (
                            <li key={agent} className="space-y-1">
                              <div className="flex items-center justify-between gap-2">
                                <span className="font-medium">{formatAgentName(agent)}</span>
                                <span className="text-muted-foreground">
                                  <Num value={count} />
                                </span>
                              </div>
                              <div className="h-1.5 overflow-hidden rounded-full bg-muted">
                                <div
                                  className="h-full rounded-full bg-primary/70"
                                  style={{ width: `${String(Math.max(4, Math.round(share)))}%` }}
                                />
                              </div>
                            </li>
                          );
                        })}
                      </ul>
                    )}
                  </CardContent>
                </Card>

                <Card>
                  <CardHeader>
                    <CardTitle className="text-base">Departments</CardTitle>
                    <CardDescription>
                      Departments with at least 5 active users (privacy floor).
                    </CardDescription>
                  </CardHeader>
                  <CardContent>
                    {overview.isLoading ? (
                      <Skeleton className="h-32" />
                    ) : (overview.data?.departments.length ?? 0) === 0 ? (
                      <p className="text-sm text-muted-foreground">
                        No departments meet the 5-user reporting threshold yet.
                      </p>
                    ) : (
                      <ul className="divide-y divide-border/60 text-sm">
                        {overview.data?.departments.map((dept) => (
                          <li
                            key={dept.department}
                            className="flex items-center justify-between py-2.5 first:pt-0 last:pb-0"
                          >
                            <span className="font-medium">{dept.department}</span>
                            <span className="text-muted-foreground">
                              <Num value={dept.users} /> users
                            </span>
                          </li>
                        ))}
                      </ul>
                    )}
                  </CardContent>
                </Card>
              </div>

              <Card>
                <CardHeader>
                  <CardTitle className="text-base">Top plugins</CardTitle>
                  <CardDescription>Most used plugins by active users.</CardDescription>
                </CardHeader>
                <CardContent>
                  {overview.isLoading ? (
                    <Skeleton className="h-40" />
                  ) : (overview.data?.topPackages.length ?? 0) === 0 ? (
                    <p className="text-sm text-muted-foreground">No plugin usage recorded yet.</p>
                  ) : (
                    <Table>
                      <TableHeader>
                        <TableRow>
                          <TableHead>Plugin</TableHead>
                          <TableHead>Quality</TableHead>
                          <TableHead className="text-right">Active users</TableHead>
                          <TableHead className="text-right">Installs</TableHead>
                        </TableRow>
                      </TableHeader>
                      <TableBody>
                        {overview.data?.topPackages.map((item) => {
                          const [ns, pkgId] = item.id.split("/");
                          return (
                            <TableRow key={item.id}>
                              <TableCell>
                                {ns && pkgId ? (
                                  <Link
                                    to="/p/$ns/$pkg"
                                    params={{ ns, pkg: pkgId }}
                                    className="font-medium hover:underline"
                                  >
                                    {item.name}
                                  </Link>
                                ) : (
                                  item.name
                                )}
                                <div className="font-mono text-xs text-muted-foreground">
                                  {item.id}
                                </div>
                              </TableCell>
                              <TableCell>
                                <QualityTierBadge tier={asQualityTier(item.qualityTier)} />
                              </TableCell>
                              <TableCell className="text-right">
                                <Num value={item.activeUsers} />
                              </TableCell>
                              <TableCell className="text-right">
                                <Num value={item.installs} />
                              </TableCell>
                            </TableRow>
                          );
                        })}
                      </TableBody>
                    </Table>
                  )}
                </CardContent>
              </Card>

              <Card>
                <CardHeader>
                  <CardTitle className="text-base">Top MCP servers (30d)</CardTitle>
                  <CardDescription>Tool calls, error rates, and p95 latency.</CardDescription>
                </CardHeader>
                <CardContent>
                  {overview.isLoading ? (
                    <Skeleton className="h-40" />
                  ) : (overview.data?.topMcpServers.length ?? 0) === 0 ? (
                    <p className="text-sm text-muted-foreground">
                      No MCP server calls recorded in the last 30 days.
                    </p>
                  ) : (
                    <Table>
                      <TableHeader>
                        <TableRow>
                          <TableHead>Server</TableHead>
                          <TableHead className="text-right">Calls (30d)</TableHead>
                          <TableHead className="text-right">Errors (30d)</TableHead>
                          <TableHead className="text-right">Error rate</TableHead>
                          <TableHead className="text-right">p95 latency</TableHead>
                        </TableRow>
                      </TableHeader>
                      <TableBody>
                        {overview.data?.topMcpServers.map((row) => {
                          const errorRate = row.calls30d > 0 ? row.errors30d / row.calls30d : 0;
                          return (
                            <TableRow key={row.server}>
                              <TableCell className="font-mono text-xs font-medium">
                                {row.server}
                              </TableCell>
                              <TableCell className="text-right">
                                <Num value={row.calls30d} />
                              </TableCell>
                              <TableCell className="text-right">
                                <Num value={row.errors30d} />
                              </TableCell>
                              <TableCell className="text-right">
                                <Pct value={errorRate} decimals={1} />
                              </TableCell>
                              <TableCell className="text-right font-mono text-xs text-muted-foreground">
                                {row.p95Ms != null ? `${String(Math.round(row.p95Ms))} ms` : "—"}
                              </TableCell>
                            </TableRow>
                          );
                        })}
                      </TableBody>
                    </Table>
                  )}
                </CardContent>
              </Card>
            </>
          )}
        </TabsContent>

        {/* 2. Reviews */}
        <TabsContent value="reviews" className="mt-6 space-y-4">
          {reviews.isLoading ? (
            <div className="space-y-4">
              <Skeleton className="h-44 rounded-xl" />
              <Skeleton className="h-44 rounded-xl" />
            </div>
          ) : reviews.isError ? (
            <Alert variant="destructive">
              <AlertTitle>Could not load pending reviews</AlertTitle>
              <AlertDescription>
                {reviews.error instanceof Error
                  ? reviews.error.message
                  : "Check your connection and try again."}
              </AlertDescription>
            </Alert>
          ) : (reviews.data?.length ?? 0) === 0 ? (
            <Card className="p-8 text-center text-sm text-muted-foreground">
              No MCP servers are waiting for review.
            </Card>
          ) : (
            <div className="space-y-4">
              {reviews.data?.map((review) => (
                <ReviewCard key={`${review.id}@${review.version}`} review={review} />
              ))}
            </div>
          )}
        </TabsContent>

        {/* 3. Team Verification */}
        <TabsContent value="teams" className="mt-6 space-y-4">
          <Card>
            <CardHeader>
              <CardTitle className="text-base">Team verification</CardTitle>
              <CardDescription>
                Directory group bindings show as “Directory linked.” Admin verification is recorded
                independently before a team’s packages qualify for recommendations.
              </CardDescription>
            </CardHeader>
            <CardContent>
              {adminTeams.isError ? (
                <p role="alert">Couldn’t load teams. Refresh to retry.</p>
              ) : adminTeams.isLoading ? (
                <Skeleton className="h-48" />
              ) : (adminTeams.data?.length ?? 0) === 0 ? (
                <p className="py-6 text-center text-sm text-muted-foreground">No teams found.</p>
              ) : (
                <Table>
                  <TableHeader>
                    <TableRow>
                      <TableHead>Team</TableHead>
                      <TableHead>Directory</TableHead>
                      <TableHead>Admin verification</TableHead>

                      <TableHead className="text-right">Action</TableHead>
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {adminTeams.data?.map((team) => (
                      <TableRow key={team.namespace}>
                        <TableCell>
                          <Link to="/teams/$ns" params={{ ns: team.namespace }}>
                            {team.displayName}
                          </Link>
                          <div className="font-mono text-xs text-muted-foreground">
                            {team.namespace}
                          </div>
                        </TableCell>
                        <TableCell>
                          {team.directoryLinked ? (
                            <Badge variant="outline">Directory linked</Badge>
                          ) : (
                            <span className="text-xs text-muted-foreground">Manual only</span>
                          )}
                        </TableCell>
                        <TableCell>
                          {team.verified ? (
                            <div className="space-y-0.5">
                              <Badge variant="info">Verified</Badge>
                              {team.verifiedBy && (
                                <div className="text-xs text-muted-foreground">
                                  by {team.verifiedBy}
                                </div>
                              )}
                            </div>
                          ) : (
                            <span className="text-xs text-muted-foreground">Not verified</span>
                          )}
                        </TableCell>

                        <TableCell className="text-right">
                          <Button
                            type="button"
                            size="sm"
                            variant={team.verified ? "outline" : "default"}
                            disabled={verifyTeam.isPending}
                            onClick={() => void toggleVerifyTeam(team)}
                          >
                            {team.verified ? "Revoke verification" : "Verify team"}
                          </Button>
                        </TableCell>
                      </TableRow>
                    ))}
                  </TableBody>
                </Table>
              )}
            </CardContent>
          </Card>
        </TabsContent>

        {/* 4. Curated Taxonomy Directory */}
        <TabsContent value="taxonomy" className="mt-6 space-y-4">
          <Card>
            <CardHeader>
              <CardTitle className="text-base">
                Curated system taxonomy{" "}
                {taxonomy.data && (
                  <Badge variant="outline" className="ml-2 font-mono">
                    {taxonomy.data.revision}
                  </Badge>
                )}
              </CardTitle>
              <CardDescription>
                Map stable system IDs to aliases, owning teams, and approved AD/Entra groups. Raw
                group IDs remain server-side and are never returned by public taxonomy or packages.
              </CardDescription>
            </CardHeader>
            <CardContent className="space-y-5">
              <form
                onSubmit={handleSaveSystem}
                className="grid gap-3 sm:grid-cols-2 lg:grid-cols-3"
              >
                <div className="space-y-1">
                  <Label htmlFor="tax-id">System ID</Label>
                  <Input
                    id="tax-id"
                    required
                    readOnly={editing}
                    pattern="[a-z0-9]+(-[a-z0-9]+)*"
                    placeholder="batch-processing"
                    value={sysId}
                    onChange={(e) => setSysId(e.target.value.toLowerCase())}
                  />
                </div>
                <div className="space-y-1">
                  <Label htmlFor="tax-name">Display name</Label>
                  <Input
                    id="tax-name"
                    required
                    pattern=".*\S.*"
                    placeholder="Batch Processing"
                    value={sysName}
                    onChange={(e) => setSysName(e.target.value)}
                  />
                </div>
                <div className="space-y-1">
                  <Label htmlFor="tax-aliases">Aliases (comma-separated)</Label>
                  <Input
                    id="tax-aliases"
                    placeholder="nightly-batch, settlement"
                    value={sysAliases}
                    onChange={(e) => setSysAliases(e.target.value)}
                  />
                </div>
                <div className="space-y-1">
                  <Label htmlFor="tax-owner">Owning team</Label>
                  <Input
                    id="tax-owner"
                    placeholder="operations"
                    value={sysOwningTeam}
                    onChange={(e) => setSysOwningTeam(e.target.value)}
                  />
                </div>
                <div className="flex flex-wrap items-end gap-2 sm:col-span-2">
                  <div className="flex-1 space-y-1">
                    <Label htmlFor="tax-groups">Approved AD groups</Label>
                    <Input
                      id="tax-groups"
                      placeholder="SG-Ops-Batch"
                      value={sysGroups}
                      onChange={(e) => setSysGroups(e.target.value)}
                    />
                  </div>
                  {editing && (
                    <Button
                      type="button"
                      variant="ghost"
                      onClick={() => {
                        setEditing(false);
                        setSysId("");
                        setSysName("");
                        setSysAliases("");
                        setSysOwningTeam("");
                        setSysGroups("");
                      }}
                    >
                      Cancel
                    </Button>
                  )}
                  <Button type="submit" disabled={upsertSystem.isPending || taxonomy.isError}>
                    {upsertSystem.isPending ? "Saving…" : editing ? `Save ${sysId}` : "Add system"}
                  </Button>
                </div>
              </form>

              {taxonomy.isError ? (
                <p role="alert">Couldn’t load systems. Refresh to retry.</p>
              ) : taxonomy.isLoading ? (
                <Skeleton className="h-44" />
              ) : (
                <Table>
                  <TableHeader>
                    <TableRow>
                      <TableHead>System ID</TableHead>
                      <TableHead>Name</TableHead>
                      <TableHead>Aliases</TableHead>
                      <TableHead>Owning team</TableHead>
                      <TableHead>Approved AD groups</TableHead>
                      <TableHead className="text-right">Action</TableHead>
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {(taxonomy.data?.systems.length ?? 0) === 0 ? (
                      <TableRow>
                        <TableCell
                          colSpan={6}
                          className="text-center text-xs text-muted-foreground"
                        >
                          No systems registered yet.
                        </TableCell>
                      </TableRow>
                    ) : (
                      taxonomy.data?.systems.map((sys) => (
                        <TableRow key={sys.id}>
                          <TableCell className="font-mono text-xs">{sys.id}</TableCell>
                          <TableCell className="text-sm font-medium">{sys.name}</TableCell>
                          <TableCell className="text-xs text-muted-foreground">
                            {sys.aliases.join(", ") || "—"}
                          </TableCell>
                          <TableCell className="font-mono text-xs">
                            {sys.owningTeam ?? "—"}
                          </TableCell>
                          <TableCell className="font-mono text-xs text-muted-foreground">
                            {sys.approvedGroups.join(", ") || "—"}
                          </TableCell>
                          <TableCell className="text-right">
                            <Button
                              size="sm"
                              variant="outline"
                              aria-label={`Edit ${sys.name}`}
                              disabled={upsertSystem.isPending}
                              onClick={() => {
                                setEditing(true);
                                setSysId(sys.id);
                                setSysName(sys.name);
                                setSysAliases(sys.aliases.join(", "));
                                setSysOwningTeam(sys.owningTeam ?? "");
                                setSysGroups(sys.approvedGroups.join(", "));
                                document.getElementById("tax-name")?.focus();
                              }}
                            >
                              Edit
                            </Button>
                            <Button
                              type="button"
                              size="sm"
                              variant="ghost"
                              aria-label={`Delete ${sys.id}`}
                              disabled={deleteSystem.isPending || (editing && sysId === sys.id)}
                              onClick={() =>
                                void confirmRemoval(
                                  `Delete ${sys.name} and its aliases?`,
                                  () => deleteSystem.mutateAsync(sys.id),
                                  `Deleted ${sys.name}.`,
                                )
                              }
                            >
                              <Trash2Icon className="size-3.5" />
                            </Button>
                          </TableCell>
                        </TableRow>
                      ))
                    )}
                  </TableBody>
                </Table>
              )}
            </CardContent>
          </Card>
        </TabsContent>

        {/* 5. Catalog Governance & Audit Log */}
        <TabsContent value="governance" className="mt-6 space-y-6">
          <Card>
            <CardHeader>
              <div className="flex flex-wrap items-center justify-between gap-4">
                <div>
                  <CardTitle className="text-base">Catalog governance</CardTitle>
                  <CardDescription>
                    Promote plugins to Official, revoke or restore packages, or edit access rules.
                  </CardDescription>
                </div>
                <div className="relative w-full sm:w-72">
                  <SearchIcon
                    className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-muted-foreground"
                    aria-hidden="true"
                  />
                  <Input
                    aria-label="Filter catalog packages"
                    placeholder="Filter by name, id, or team…"
                    value={pkgQuery}
                    onChange={(e) => setPkgQuery(e.target.value)}
                    className="pl-9"
                  />
                </div>
              </div>
            </CardHeader>
            <CardContent>
              {pkgQuery.trim() !== debouncedPkgQuery || packages.isLoading ? (
                <Skeleton className="h-52" />
              ) : packages.isError ? (
                <Alert variant="destructive">
                  <AlertTitle>Could not load catalog packages</AlertTitle>
                  <AlertDescription>
                    {packages.error instanceof Error
                      ? packages.error.message
                      : "Check your connection and try again."}
                  </AlertDescription>
                </Alert>
              ) : (packages.data?.length ?? 0) === 0 ? (
                <p className="py-6 text-center text-sm text-muted-foreground">
                  No packages match this filter.
                </p>
              ) : (
                <Table>
                  <TableHeader>
                    <TableRow>
                      <TableHead>Plugin</TableHead>
                      <TableHead>Quality</TableHead>
                      <TableHead>Visibility</TableHead>
                      <TableHead className="text-right">Active users</TableHead>
                      <TableHead>Status</TableHead>
                      <TableHead className="text-right">Actions</TableHead>
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {packages.data?.map((row) => (
                      <GovernanceRow key={row.id} row={row} />
                    ))}
                  </TableBody>
                </Table>
              )}
            </CardContent>
          </Card>

          <Card>
            <CardHeader>
              <CardTitle className="text-base">Recent audit log</CardTitle>
              <CardDescription>Latest 100 governance and publishing events.</CardDescription>
            </CardHeader>
            <CardContent>
              {audit.isLoading ? (
                <Skeleton className="h-52" />
              ) : audit.isError ? (
                <Alert variant="destructive">
                  <AlertTitle>Could not load audit log</AlertTitle>
                  <AlertDescription>
                    {audit.error instanceof Error
                      ? audit.error.message
                      : "Check your connection and try again."}
                  </AlertDescription>
                </Alert>
              ) : (audit.data?.length ?? 0) === 0 ? (
                <p className="py-6 text-center text-sm text-muted-foreground">
                  No audit events recorded yet.
                </p>
              ) : (
                <Table>
                  <TableHeader>
                    <TableRow>
                      <TableHead>Time</TableHead>
                      <TableHead>Actor</TableHead>
                      <TableHead>Action</TableHead>
                      <TableHead>Target</TableHead>
                      <TableHead>Detail</TableHead>
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {audit.data?.map((event) => (
                      <TableRow key={event.id}>
                        <TableCell className="whitespace-nowrap text-xs text-muted-foreground">
                          <DateTime value={event.at} />
                        </TableCell>
                        <TableCell className="font-mono text-xs">{event.actor}</TableCell>
                        <TableCell>
                          <Badge variant="outline">{event.action}</Badge>
                        </TableCell>
                        <TableCell className="font-mono text-xs">{event.target}</TableCell>
                        <TableCell className="max-w-xs truncate text-xs text-muted-foreground">
                          {event.detail ?? "—"}
                        </TableCell>
                      </TableRow>
                    ))}
                  </TableBody>
                </Table>
              )}
            </CardContent>
          </Card>
        </TabsContent>
      </Tabs>
    </div>
  );
}
