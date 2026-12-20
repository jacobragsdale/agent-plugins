/* Team Detail page (/teams/$ns): Members, AD/Entra RBAC Group Bindings, and Scoped API Tokens. */

import {
  Alert,
  AlertDescription,
  AlertTitle,
  Badge,
  Button,
  Card,
  CardContent,
  CardHeader,
  CardTitle,
  CopyButton,
  DateTime,
  Input,
  Label,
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
  Tabs,
  TabsContent,
  TabsList,
  TabsTrigger,
  toast,
  Trash2Icon,
} from "@basis/ui";
import { useState } from "react";
import type { FormEvent, ReactElement } from "react";

import {
  useMe,
  getAccess,
  useSaveAccess,
  useTeam,
  useTeamBindingMutations,
  useTeamBindings,
  useTeamGroupMutations,
  useTeamMemberMutations,
  useTokenMutations,
  useTokens,
} from "#api/client.ts";
import type { CreatedApiToken, Visibility } from "#api/client.ts";

import { confirmRemoval, RefreshButton } from "#components/feedback.tsx";
import { Link } from "@tanstack/react-router";

export function TeamPage({ ns }: { readonly ns: string }): ReactElement {
  const { data: me, isLoading: loadingRole } = useMe();
  const { data: team, isLoading, error } = useTeam(ns);
  const isOwner = team?.role.toLowerCase() === "owner" || Boolean(me?.admin);
  const tokenQuery = useTokens(ns, isOwner);
  const tokens = tokenQuery.data;
  const bindingQuery = useTeamBindings(ns, isOwner);
  const bindings = bindingQuery.data;
  const activeBindings = bindings?.filter((b) => !b.revokedAt) ?? [];

  const memberMut = useTeamMemberMutations(ns);
  const groupMut = useTeamGroupMutations(ns);
  const bindingMut = useTeamBindingMutations(ns);
  const tokenMut = useTokenMutations(ns);
  const saveNsAccess = useSaveAccess(ns);

  const [newMember, setNewMember] = useState("");
  const [newMemberRole, setNewMemberRole] = useState("member");

  const [newGroup, setNewGroup] = useState("");
  const [newGroupRole, setNewGroupRole] = useState("member");

  const [repoUrl, setRepoUrl] = useState("");
  const [protectedRef, setProtectedRef] = useState("main");
  const [sourceRoot, setSourceRoot] = useState("plugins");
  const [bindingVisibility, setBindingVisibility] = useState<"private" | "public">("private");
  const [savingVisibility, setSavingVisibility] = useState(false);

  const [tokenName, setTokenName] = useState("");
  const [tokenScope, setTokenScope] = useState<"publish" | "read">("read");
  const [tokenBindingId, setTokenBindingId] = useState<string>("");
  const [createdToken, setCreatedToken] = useState<CreatedApiToken | null>(null);

  if (isLoading || loadingRole) {
    return (
      <Page title={ns}>
        <Skeleton className="h-64 rounded-md" />
      </Page>
    );
  }

  if (error || !team) {
    return (
      <Page title={ns}>
        <Alert variant="destructive">
          <AlertTitle>Team unavailable</AlertTitle>
          <AlertDescription>
            {error instanceof Error ? error.message : "Could not load this team."}
          </AlertDescription>
        </Alert>
      </Page>
    );
  }

  const member = team.members.find(
    (m) => m.account.toLowerCase() === newMember.trim().toLowerCase(),
  );
  const group = team.groups.find((g) => g.group.toLowerCase() === newGroup.trim().toLowerCase());
  const handleAddMember = async (e: FormEvent) => {
    e.preventDefault();
    if (!newMember.trim()) return;
    const title = `${member ? "Updated" : "Added"} ${newMember.trim()} as ${newMemberRole} in ${team.displayName}.`;
    try {
      await memberMut.addOrUpdate.mutateAsync({ account: newMember.trim(), role: newMemberRole });
      toast.add({
        title,
        type: "success",
      });
      setNewMember("");
      setNewMemberRole("member");
    } catch (err) {
      toast.add({
        title: err instanceof Error ? err.message : "Could not add member.",
        type: "destructive",
      });
    }
  };

  const handleAddGroup = async (e: FormEvent) => {
    e.preventDefault();
    if (!newGroup.trim()) return;
    const title = `${group ? "Updated" : "Linked"} ${newGroup.trim()} as ${newGroupRole} in ${team.displayName}.`;
    try {
      await groupMut.addOrUpdate.mutateAsync({ group: newGroup.trim(), role: newGroupRole });
      toast.add({
        title,
        type: "success",
      });
      setNewGroup("");
      setNewGroupRole("member");
    } catch (err) {
      toast.add({
        title: err instanceof Error ? err.message : "Could not bind group.",
        type: "destructive",
      });
    }
  };

  const handleCreateBinding = async (e: FormEvent) => {
    e.preventDefault();
    const trimmedUrl = repoUrl.trim();
    const trimmedRef = protectedRef.trim();
    if (!trimmedUrl || !trimmedRef) return;
    const normalizedRoot = sourceRoot.trim() || ".";
    try {
      await bindingMut.create.mutateAsync({
        repoUrl: trimmedUrl,
        protectedRef: trimmedRef,
        sourceRoot: normalizedRoot,
        defaultVisibility: bindingVisibility,
      });
      setRepoUrl("");
      toast.add({ title: `Registered ${trimmedRef} for ${team.displayName}.`, type: "success" });
    } catch (err) {
      toast.add({
        title: err instanceof Error ? err.message : "Could not register repository binding.",
        type: "destructive",
      });
    }
  };

  const handleCreateToken = async (e: FormEvent) => {
    e.preventDefault();
    if (createdToken || !tokenName.trim()) return;
    const bindingId =
      tokenScope === "publish" && tokenBindingId ? Number(tokenBindingId) : undefined;
    try {
      const res = await tokenMut.create.mutateAsync({
        name: tokenName.trim(),
        scope: tokenScope,
        bindingId,
      });
      setCreatedToken(res);
      setTokenName("");
      setTokenBindingId("");
      toast.add({
        title: `Copy the ${tokenScope} token for ${tokenName.trim()} now. You can only see it once.`,
        type: "success",
      });
    } catch (err) {
      toast.add({
        title: err instanceof Error ? err.message : "Could not create token.",
        type: "destructive",
      });
    }
  };

  const handleVisibilityChange = async (vis: Visibility) => {
    if (savingVisibility) return;
    setSavingVisibility(true);
    try {
      const rule = await getAccess(ns);
      await saveNsAccess.mutateAsync({
        visibility: vis,
        groups: rule.groups,
        teams: rule.teams.map((t) => t.namespace),
        users: rule.users.map((u) => u.account),
      });
      toast.add({ title: `Default team visibility set to ${vis}.`, type: "success" });
    } catch (err) {
      toast.add({
        title: err instanceof Error ? err.message : "Could not update team visibility.",
        type: "destructive",
      });
    }
    setSavingVisibility(false);
  };

  return (
    <Page title={team.displayName} description={`${team.namespace} · ${team.role}`}>
      <div className="flex flex-wrap items-center gap-2">
        <TextLink render={<Link to="/explore" search={{ team: ns }} />}>
          Browse team plugins
        </TextLink>
        {team.verified ? (
          <Badge variant="info">Admin verified</Badge>
        ) : team.directoryLinked ? (
          <Badge variant="outline">Directory linked</Badge>
        ) : null}
        {!isOwner && (
          <Badge variant={team.visibility === "private" ? "warning" : "outline"}>
            Default: {team.visibility === "private" ? "Role-restricted" : "Public"}
          </Badge>
        )}
        {isOwner && (
          <NativeSelect
            aria-label="Default visibility"
            disabled={savingVisibility || saveNsAccess.isPending}
            value={team.visibility}
            onChange={(e) => void handleVisibilityChange(e.target.value as Visibility)}
            className="w-full"
          >
            <NativeSelectOption value="public">Public default</NativeSelectOption>
            <NativeSelectOption value="private">Role-restricted default</NativeSelectOption>
          </NativeSelect>
        )}
      </div>
      <Tabs defaultValue="groups">
        <TabsList className="max-w-full h-auto flex-wrap justify-start">
          <TabsTrigger value="groups">Groups ({team.groups.length})</TabsTrigger>
          <TabsTrigger value="members">Members ({team.members.length})</TabsTrigger>
          {isOwner && (
            <TabsTrigger value="bindings">
              Git &amp; CI Bindings{" "}
              <span className="min-w-8 tabular-nums">
                ({bindings ? activeBindings.length : "…"})
              </span>
            </TabsTrigger>
          )}
          {isOwner && (
            <TabsTrigger value="tokens">
              Tokens{" "}
              <span className="min-w-8 tabular-nums">
                ({tokens?.filter((t) => !t.revokedAt).length ?? "…"})
              </span>
            </TabsTrigger>
          )}
        </TabsList>

        {/* AD / Entra RBAC Group Bindings */}
        <TabsContent value="groups" className="mt-4 space-y-4">
          <Card>
            <CardHeader>
              <CardTitle className="text-base">Group access</CardTitle>
            </CardHeader>
            <CardContent className="space-y-4">
              {isOwner && (
                <form onSubmit={handleAddGroup} className="flex flex-wrap items-end gap-2">
                  <div className="min-w-[240px] flex-1 space-y-1">
                    <Label htmlFor="bind-group">AD / Entra Security Group</Label>
                    <Input
                      id="bind-group"
                      required
                      pattern=".*\S.*"
                      placeholder="e.g. SG-Research-Analysts"
                      value={newGroup}
                      onChange={(e) => setNewGroup(e.target.value)}
                    />
                  </div>
                  <div className="space-y-1">
                    <Label htmlFor="bind-role">Role</Label>
                    <NativeSelect
                      id="bind-role"
                      value={newGroupRole}
                      onChange={(e) => setNewGroupRole(e.target.value)}
                    >
                      <NativeSelectOption value="member">Member</NativeSelectOption>
                      <NativeSelectOption value="publisher">Publisher</NativeSelectOption>
                      <NativeSelectOption value="owner">Owner</NativeSelectOption>
                    </NativeSelect>
                  </div>
                  <Button
                    type="submit"
                    disabled={
                      groupMut.addOrUpdate.isPending ||
                      !newGroup.trim() ||
                      group?.role === newGroupRole
                    }
                  >
                    {groupMut.addOrUpdate.isPending
                      ? "Saving…"
                      : group?.role === newGroupRole
                        ? "Role unchanged"
                        : group
                          ? "Update role"
                          : "Link group"}
                  </Button>
                </form>
              )}

              <Table>
                <TableHeader>
                  <TableRow>
                    <TableHead>Security Group</TableHead>
                    <TableHead>Granted Role</TableHead>
                    <TableHead>Added By</TableHead>
                    <TableHead className="text-right">Action</TableHead>
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {team.groups.length === 0 ? (
                    <TableRow>
                      <TableCell colSpan={4} className="text-center text-xs text-muted-foreground">
                        No AD/Entra security groups bound to this team yet.
                      </TableCell>
                    </TableRow>
                  ) : (
                    team.groups.map((g) => (
                      <TableRow key={g.group}>
                        <TableCell className="font-mono text-xs">{g.group}</TableCell>
                        <TableCell>
                          {isOwner && (
                            <Button
                              type="button"
                              size="sm"
                              variant="ghost"
                              aria-label={`Edit role for ${g.group}`}
                              onClick={() => {
                                setNewGroup(g.group);
                                setNewGroupRole(g.role);
                                document.getElementById("bind-role")?.focus();
                              }}
                            >
                              Edit
                            </Button>
                          )}
                          <Badge variant="secondary">{g.role}</Badge>
                        </TableCell>
                        <TableCell className="text-xs text-muted-foreground">{g.addedBy}</TableCell>
                        <TableCell className="text-right">
                          {isOwner && (
                            <Button
                              type="button"
                              size="sm"
                              variant="ghost"
                              aria-label={`Remove ${g.group}`}
                              disabled={groupMut.remove.isPending}
                              onClick={() =>
                                void confirmRemoval(
                                  `Remove access through ${g.group}?`,
                                  () => groupMut.remove.mutateAsync(g.group),
                                  `Removed ${g.group}.`,
                                )
                              }
                            >
                              <Trash2Icon className="size-3.5" />
                            </Button>
                          )}
                        </TableCell>
                      </TableRow>
                    ))
                  )}
                </TableBody>
              </Table>
            </CardContent>
          </Card>
        </TabsContent>

        {/* Direct Members */}
        <TabsContent value="members" className="mt-4 space-y-4">
          <Card>
            <CardHeader>
              <CardTitle className="text-base">Direct Team Members</CardTitle>
            </CardHeader>
            <CardContent className="space-y-4">
              {isOwner && (
                <form onSubmit={handleAddMember} className="flex flex-wrap items-end gap-2">
                  <div className="min-w-[240px] flex-1 space-y-1">
                    <Label htmlFor="add-member">Account</Label>
                    <Input
                      id="add-member"
                      required
                      pattern=".*\S.*"
                      placeholder="e.g. jane.doe@contoso.com"
                      value={newMember}
                      onChange={(e) => setNewMember(e.target.value)}
                    />
                  </div>
                  <div className="space-y-1">
                    <Label htmlFor="add-member-role">Role</Label>
                    <NativeSelect
                      id="add-member-role"
                      value={newMemberRole}
                      onChange={(e) => setNewMemberRole(e.target.value)}
                    >
                      <NativeSelectOption value="member">Member</NativeSelectOption>
                      <NativeSelectOption value="publisher">Publisher</NativeSelectOption>
                      <NativeSelectOption value="owner">Owner</NativeSelectOption>
                    </NativeSelect>
                  </div>
                  <Button
                    type="submit"
                    disabled={
                      memberMut.addOrUpdate.isPending ||
                      !newMember.trim() ||
                      member?.role === newMemberRole
                    }
                  >
                    {memberMut.addOrUpdate.isPending
                      ? "Saving…"
                      : member?.role === newMemberRole
                        ? "Role unchanged"
                        : member
                          ? "Update role"
                          : "Add member"}
                  </Button>
                </form>
              )}

              <Table>
                <TableHeader>
                  <TableRow>
                    <TableHead>Person</TableHead>
                    <TableHead>Account</TableHead>
                    <TableHead>Role</TableHead>
                    <TableHead className="text-right">Action</TableHead>
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {team.members.map((m) => (
                    <TableRow key={m.account}>
                      <TableCell className="text-sm font-medium">{m.displayName}</TableCell>
                      <TableCell className="font-mono text-xs text-muted-foreground">
                        {m.account}
                      </TableCell>
                      <TableCell>
                        {isOwner && (
                          <Button
                            type="button"
                            size="sm"
                            variant="ghost"
                            aria-label={`Edit role for ${m.displayName}`}
                            onClick={() => {
                              setNewMember(m.account);
                              setNewMemberRole(m.role);
                              document.getElementById("add-member-role")?.focus();
                            }}
                          >
                            Edit
                          </Button>
                        )}
                        <Badge variant="secondary">{m.role}</Badge>
                      </TableCell>
                      <TableCell className="text-right">
                        {isOwner && (
                          <Button
                            type="button"
                            size="sm"
                            variant="ghost"
                            aria-label={`Remove ${m.displayName}`}
                            disabled={memberMut.remove.isPending}
                            onClick={() =>
                              void confirmRemoval(
                                `Remove ${m.displayName} from ${team.displayName}?`,
                                () => memberMut.remove.mutateAsync(m.account),
                                `Removed ${m.displayName}.`,
                              )
                            }
                          >
                            <Trash2Icon className="size-3.5" />
                          </Button>
                        )}
                      </TableCell>
                    </TableRow>
                  ))}
                </TableBody>
              </Table>
            </CardContent>
          </Card>
        </TabsContent>

        {/* Git & CI Repository Bindings */}
        {isOwner && (
          <TabsContent value="bindings" className="mt-4 space-y-4">
            <Card>
              <CardHeader>
                <CardTitle className="text-base">Git &amp; CI Repository Bindings</CardTitle>
              </CardHeader>
              <CardContent className="space-y-4">
                <p className="text-xs text-muted-foreground">
                  Register a trusted repository, protected branch, and source root for CI
                  publishing. Teams can share one repository by registering disjoint source roots;
                  new items default to team-private.
                </p>
                {bindingQuery.isError && (
                  <div role="alert">
                    Couldn't load repositories.
                    <RefreshButton checks={{ repositories: bindingQuery.refetch }} />
                  </div>
                )}
                <form
                  onSubmit={handleCreateBinding}
                  className="grid gap-3 sm:grid-cols-2 lg:grid-cols-6"
                >
                  <div className="space-y-1 sm:col-span-2">
                    <Label htmlFor="bind-repo-url">Repository URL</Label>
                    <Input
                      id="bind-repo-url"
                      required
                      pattern=".*\S.*"
                      placeholder="https://dev.contoso.internal/org/proj/_git/plugins"
                      value={repoUrl}
                      onChange={(e) => setRepoUrl(e.target.value)}
                    />
                  </div>
                  <div className="space-y-1">
                    <Label htmlFor="bind-ref">Protected ref</Label>
                    <Input
                      id="bind-ref"
                      required
                      pattern=".*\S.*"
                      placeholder="main"
                      value={protectedRef}
                      onChange={(e) => setProtectedRef(e.target.value)}
                    />
                  </div>
                  <div className="space-y-1">
                    <Label htmlFor="bind-root">Source root</Label>
                    <Input
                      id="bind-root"
                      placeholder="plugins"
                      value={sourceRoot}
                      onChange={(e) => setSourceRoot(e.target.value)}
                    />
                  </div>
                  <div className="flex flex-wrap items-end gap-2 sm:col-span-2">
                    <div className="flex-1 space-y-1">
                      <Label htmlFor="bind-vis">New items</Label>
                      <NativeSelect
                        id="bind-vis"
                        value={bindingVisibility}
                        onChange={(e) =>
                          setBindingVisibility(e.target.value === "public" ? "public" : "private")
                        }
                      >
                        <NativeSelectOption value="private">Team-private</NativeSelectOption>
                        <NativeSelectOption value="public">Public</NativeSelectOption>
                      </NativeSelect>
                    </div>
                    <Button type="submit" disabled={bindingMut.create.isPending}>
                      {bindingMut.create.isPending ? "Registering…" : "Register"}
                    </Button>
                  </div>
                </form>

                <Table>
                  <TableHeader>
                    <TableRow>
                      <TableHead>Repository</TableHead>
                      <TableHead>Ref</TableHead>
                      <TableHead>Source root</TableHead>
                      <TableHead>Default</TableHead>
                      <TableHead className="text-right">Action</TableHead>
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {(bindings ?? []).length === 0 ? (
                      <TableRow>
                        <TableCell
                          colSpan={5}
                          className="text-center text-xs text-muted-foreground"
                        >
                          {bindingQuery.isError
                            ? "Repositories unavailable"
                            : bindingQuery.isLoading
                              ? "Loading repositories…"
                              : `No repositories registered for ${ns}.`}
                        </TableCell>
                      </TableRow>
                    ) : (
                      (bindings ?? []).map((b) => (
                        <TableRow key={b.id}>
                          <TableCell className="font-mono text-xs wrap-anywhere">
                            {b.repoUrl}
                          </TableCell>
                          <TableCell className="font-mono text-xs">{b.protectedRef}</TableCell>
                          <TableCell className="font-mono text-xs">{b.sourceRoot}</TableCell>
                          <TableCell>
                            <Badge variant={b.revokedAt ? "destructive" : "outline"}>
                              {b.revokedAt
                                ? "Revoked"
                                : b.defaultVisibility === "private"
                                  ? "Team-private"
                                  : b.defaultVisibility === "public"
                                    ? "Public"
                                    : b.defaultVisibility}
                            </Badge>
                          </TableCell>
                          <TableCell className="text-right">
                            {!b.revokedAt && (
                              <Button
                                type="button"
                                size="sm"
                                variant="ghost"
                                aria-label={`Revoke ${b.repoUrl}`}
                                disabled={bindingMut.revoke.isPending}
                                onClick={() =>
                                  void confirmRemoval(
                                    `Revoke CI publishing for ${b.repoUrl} (${b.protectedRef})?`,
                                    async () => {
                                      await bindingMut.revoke.mutateAsync(b.id);
                                      if (tokenBindingId === String(b.id)) setTokenBindingId("");
                                    },
                                    `Revoked the repository binding.`,
                                  )
                                }
                              >
                                Revoke
                              </Button>
                            )}
                          </TableCell>
                        </TableRow>
                      ))
                    )}
                  </TableBody>
                </Table>
              </CardContent>
            </Card>
          </TabsContent>
        )}

        {/* Scoped API Tokens */}
        {isOwner && (
          <TabsContent value="tokens" className="mt-4 space-y-4">
            <Card>
              <CardHeader>
                <CardTitle className="text-base">CI &amp; Automation Tokens</CardTitle>
              </CardHeader>
              <CardContent className="space-y-4">
                {createdToken && (
                  <Alert>
                    <AlertTitle>Copy your new token now</AlertTitle>
                    <AlertDescription className="mt-2 flex items-center justify-between gap-2 rounded-md bg-muted px-3 py-2 font-mono text-xs">
                      <details className="min-w-0">
                        <summary className="cursor-pointer">Show {createdToken.prefix}…</summary>
                        <Input
                          readOnly
                          aria-label="New API token"
                          value={createdToken.token}
                          onFocus={(event) => event.currentTarget.select()}
                        />
                      </details>
                      <CopyButton value={createdToken.token} label="Copy API token" size="sm" />
                      <Button size="sm" variant="ghost" onClick={() => setCreatedToken(null)}>
                        Done
                      </Button>
                    </AlertDescription>
                  </Alert>
                )}

                {tokenQuery.isError && (
                  <div role="alert">
                    Couldn't load tokens.
                    <RefreshButton checks={{ tokens: tokenQuery.refetch }} />
                  </div>
                )}
                {bindingQuery.isError && (
                  <div role="alert">
                    Couldn’t load repositories for publish tokens.
                    <RefreshButton checks={{ repositories: bindingQuery.refetch }} />
                  </div>
                )}
                <form onSubmit={handleCreateToken} className="flex flex-wrap items-end gap-2">
                  <div className="min-w-[240px] flex-1 space-y-1">
                    <Label htmlFor="tok-name">Token Name</Label>
                    <Input
                      id="tok-name"
                      required
                      pattern=".*\S.*"
                      placeholder="e.g. github-actions-publish"
                      value={tokenName}
                      onChange={(e) => setTokenName(e.target.value)}
                    />
                  </div>
                  <div className="space-y-1">
                    <Label htmlFor="tok-scope">Scope</Label>
                    <NativeSelect
                      id="tok-scope"
                      value={tokenScope}
                      onChange={(e) => setTokenScope(e.target.value as "publish" | "read")}
                    >
                      <NativeSelectOption value="publish">Publish</NativeSelectOption>
                      <NativeSelectOption value="read">Read-only</NativeSelectOption>
                    </NativeSelect>
                  </div>
                  {tokenScope === "publish" && (
                    <div className="w-56 space-y-1">
                      <Label htmlFor="tok-binding">Pin to CI binding</Label>
                      <NativeSelect
                        id="tok-binding"
                        disabled={!activeBindings.length}
                        value={tokenBindingId}
                        onChange={(e) => setTokenBindingId(e.target.value)}
                      >
                        <NativeSelectOption value="">
                          {bindingQuery.isLoading
                            ? "Loading repositories…"
                            : bindingQuery.isError
                              ? "Repositories unavailable"
                              : activeBindings.length
                                ? "Any binding in " + ns
                                : "No CI bindings"}
                        </NativeSelectOption>
                        {activeBindings.map((b) => (
                          <NativeSelectOption key={b.id} value={String(b.id)}>
                            #{b.id}: {b.sourceRoot} ({b.protectedRef})
                          </NativeSelectOption>
                        ))}
                      </NativeSelect>
                    </div>
                  )}
                  <Button
                    type="submit"
                    disabled={
                      !!createdToken ||
                      tokenMut.create.isPending ||
                      (tokenScope === "publish" && !bindingQuery.data)
                    }
                  >
                    {tokenMut.create.isPending ? "Creating…" : `Create ${tokenScope} token`}
                  </Button>
                </form>

                <Table>
                  <TableHeader>
                    <TableRow>
                      <TableHead>Name</TableHead>
                      <TableHead>Prefix</TableHead>
                      <TableHead>Scope</TableHead>
                      <TableHead>Created</TableHead>
                      <TableHead className="text-right">Action</TableHead>
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {(tokens ?? []).length === 0 ? (
                      <TableRow>
                        <TableCell
                          colSpan={5}
                          className="text-center text-xs text-muted-foreground"
                        >
                          {tokenQuery.isError
                            ? "Tokens unavailable"
                            : tokenQuery.isLoading
                              ? "Loading tokens…"
                              : `No tokens for ${ns}.`}
                        </TableCell>
                      </TableRow>
                    ) : (
                      (tokens ?? []).map((t) => (
                        <TableRow key={t.id}>
                          <TableCell className="text-sm font-medium">{t.name}</TableCell>
                          <TableCell className="font-mono text-xs">{t.prefix}…</TableCell>
                          <TableCell>
                            <Badge variant={t.revokedAt ? "destructive" : "outline"}>
                              {t.revokedAt ? "Revoked" : t.scope}
                            </Badge>
                          </TableCell>
                          <TableCell className="text-xs text-muted-foreground">
                            {t.createdAt ? <DateTime value={t.createdAt} /> : "—"}
                          </TableCell>
                          <TableCell className="text-right">
                            {!t.revokedAt && (
                              <Button
                                type="button"
                                size="sm"
                                variant="ghost"
                                aria-label={`Revoke ${t.name}`}
                                disabled={tokenMut.revoke.isPending}
                                onClick={() =>
                                  void confirmRemoval(
                                    `Revoke ${t.name}? Jobs using it will lose access.`,
                                    async () => {
                                      await tokenMut.revoke.mutateAsync(t.id);
                                      if (createdToken?.id === t.id) setCreatedToken(null);
                                    },
                                    `Revoked ${t.name}.`,
                                  )
                                }
                              >
                                Revoke
                              </Button>
                            )}
                          </TableCell>
                        </TableRow>
                      ))
                    )}
                  </TableBody>
                </Table>
              </CardContent>
            </Card>
          </TabsContent>
        )}
      </Tabs>
    </Page>
  );
}
