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
  useSaveAccess,
  useTeam,
  useTeamGroupMutations,
  useTeamMemberMutations,
  useTokenMutations,
  useTokens,
} from "#api/client.ts";
import type { CreatedApiToken, Visibility } from "#api/client.ts";

export function TeamPage({ ns }: { readonly ns: string }): ReactElement {
  const { data: me } = useMe();
  const { data: team, isLoading, error } = useTeam(ns);
  const isOwner = team?.role.toLowerCase() === "owner" || Boolean(me?.admin);
  const { data: tokens } = useTokens(ns, isOwner);

  const memberMut = useTeamMemberMutations(ns);
  const groupMut = useTeamGroupMutations(ns);
  const tokenMut = useTokenMutations(ns);
  const saveNsAccess = useSaveAccess(ns);

  const [newMember, setNewMember] = useState("");
  const [newMemberRole, setNewMemberRole] = useState("Member");

  const [newGroup, setNewGroup] = useState("");
  const [newGroupRole, setNewGroupRole] = useState("Member");

  const [tokenName, setTokenName] = useState("");
  const [tokenScope, setTokenScope] = useState<"publish" | "read">("publish");
  const [createdToken, setCreatedToken] = useState<CreatedApiToken | null>(null);

  if (isLoading) {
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

  const handleAddMember = async (e: FormEvent) => {
    e.preventDefault();
    if (!newMember.trim()) return;
    try {
      await memberMut.addOrUpdate.mutateAsync({ account: newMember.trim(), role: newMemberRole });
      toast.add({ title: `Updated ${newMember.trim()}.`, type: "success" });
      setNewMember("");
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
    try {
      await groupMut.addOrUpdate.mutateAsync({ group: newGroup.trim(), role: newGroupRole });
      toast.add({ title: `Bound AD/Entra group ${newGroup.trim()}.`, type: "success" });
      setNewGroup("");
    } catch (err) {
      toast.add({
        title: err instanceof Error ? err.message : "Could not bind group.",
        type: "destructive",
      });
    }
  };

  const handleCreateToken = async (e: FormEvent) => {
    e.preventDefault();
    if (!tokenName.trim()) return;
    try {
      const res = await tokenMut.create.mutateAsync({ name: tokenName.trim(), scope: tokenScope });
      setCreatedToken(res);
      setTokenName("");
      toast.add({
        title: "API token created — copy it now, it will not be shown again.",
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
    try {
      await saveNsAccess.mutateAsync({ visibility: vis });
      toast.add({ title: `Default team visibility set to ${vis}.`, type: "success" });
    } catch (err) {
      toast.add({
        title: err instanceof Error ? err.message : "Could not update team visibility.",
        type: "destructive",
      });
    }
  };

  return (
    <Page
      title={team.displayName}
      description={`${team.namespace} · ${team.role}`}
      actions={
        <div className="flex items-center gap-2">
          <Badge variant={team.visibility === "private" ? "warning" : "outline"}>
            Default: {team.visibility === "private" ? "Role-restricted" : "Public"}
          </Badge>
          {isOwner && (
            <NativeSelect
              aria-label="Default visibility"
              value={team.visibility}
              onChange={(e) => void handleVisibilityChange(e.target.value as Visibility)}
              className="w-44"
            >
              <NativeSelectOption value="public">Public default</NativeSelectOption>
              <NativeSelectOption value="private">Role-restricted default</NativeSelectOption>
            </NativeSelect>
          )}
        </div>
      }
    >
      <Tabs defaultValue="groups">
        <TabsList>
          <TabsTrigger value="groups">Groups ({team.groups.length})</TabsTrigger>
          <TabsTrigger value="members">Members ({team.members.length})</TabsTrigger>
          {isOwner && (
            <TabsTrigger value="tokens">
              Tokens ({tokens?.filter((t) => !t.revokedAt).length ?? 0})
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
                      placeholder="e.g. SG-Research-Analysts"
                      value={newGroup}
                      onChange={(e) => setNewGroup(e.target.value)}
                    />
                  </div>
                  <div className="w-36 space-y-1">
                    <Label htmlFor="bind-role">Role</Label>
                    <NativeSelect
                      id="bind-role"
                      value={newGroupRole}
                      onChange={(e) => setNewGroupRole(e.target.value)}
                    >
                      <NativeSelectOption value="Member">Member (Read)</NativeSelectOption>
                      <NativeSelectOption value="Publisher">Publisher</NativeSelectOption>
                      <NativeSelectOption value="Owner">Owner</NativeSelectOption>
                    </NativeSelect>
                  </div>
                  <Button type="submit" disabled={groupMut.addOrUpdate.isPending}>
                    Bind Group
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
                              onClick={() => void groupMut.remove.mutateAsync(g.group)}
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
                      placeholder="e.g. jane.doe@contoso.com"
                      value={newMember}
                      onChange={(e) => setNewMember(e.target.value)}
                    />
                  </div>
                  <div className="w-36 space-y-1">
                    <Label htmlFor="add-member-role">Role</Label>
                    <NativeSelect
                      id="add-member-role"
                      value={newMemberRole}
                      onChange={(e) => setNewMemberRole(e.target.value)}
                    >
                      <NativeSelectOption value="Member">Member</NativeSelectOption>
                      <NativeSelectOption value="Publisher">Publisher</NativeSelectOption>
                      <NativeSelectOption value="Owner">Owner</NativeSelectOption>
                    </NativeSelect>
                  </div>
                  <Button type="submit" disabled={memberMut.addOrUpdate.isPending}>
                    Add Member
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
                        <Badge variant="secondary">{m.role}</Badge>
                      </TableCell>
                      <TableCell className="text-right">
                        {isOwner && (
                          <Button
                            type="button"
                            size="sm"
                            variant="ghost"
                            aria-label={`Remove ${m.displayName}`}
                            onClick={() => void memberMut.remove.mutateAsync(m.account)}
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
                    <AlertDescription className="mt-2 flex items-center justify-between gap-2 rounded bg-muted px-3 py-2 font-mono text-xs">
                      <span className="truncate">{createdToken.token}</span>
                      <CopyButton value={createdToken.token} label="Copy API token" size="sm" />
                    </AlertDescription>
                  </Alert>
                )}

                <form onSubmit={handleCreateToken} className="flex flex-wrap items-end gap-2">
                  <div className="min-w-[240px] flex-1 space-y-1">
                    <Label htmlFor="tok-name">Token Name</Label>
                    <Input
                      id="tok-name"
                      placeholder="e.g. github-actions-publish"
                      value={tokenName}
                      onChange={(e) => setTokenName(e.target.value)}
                    />
                  </div>
                  <div className="w-36 space-y-1">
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
                  <Button type="submit" disabled={tokenMut.create.isPending}>
                    Create Token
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
                          No API tokens for {ns}.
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
                                onClick={() => void tokenMut.revoke.mutateAsync(t.id)}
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
