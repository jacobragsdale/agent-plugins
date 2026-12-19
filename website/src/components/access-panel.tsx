/* Who can use this plugin Control (RBAC) panel for packages: displays effective visibility
 * and allowed AD/Entra security groups, teams, and users, with inline editing for owners. */

import {
  Badge,
  Button,
  Card,
  CardContent,
  CardHeader,
  CardTitle,
  Input,
  Label,
  NativeSelect,
  NativeSelectOption,
  Skeleton,
  toast,
  XIcon,
} from "@basis/ui";
import { useState } from "react";
import type { ReactElement } from "react";

import { useAccess, useSaveAccess } from "#api/client.ts";
import type { Visibility } from "#api/client.ts";

export function AccessPanel({
  ns,
  pkg,
  canEdit,
  canRead = canEdit,
  restricted,
}: {
  readonly ns: string;
  readonly pkg: string;
  readonly canEdit: boolean;
  readonly canRead?: boolean | undefined;
  readonly restricted: boolean;
}): ReactElement {
  const { data: rule, isLoading, isError, refetch, isFetching } = useAccess(ns, pkg, canRead);
  const save = useSaveAccess(ns, pkg);

  const [editing, setEditing] = useState(false);
  const [visibility, setVisibility] = useState<Visibility>("inherit");
  const [groups, setGroups] = useState<string[]>([]);
  const [teams, setTeams] = useState<string[]>([]);
  const [users, setUsers] = useState<string[]>([]);
  const [groupDraft, setGroupDraft] = useState("");
  const [teamDraft, setTeamDraft] = useState("");

  const startEdit = () => {
    setVisibility(rule?.visibility ?? "inherit");
    setGroups([...(rule?.groups ?? [])]);
    setTeams((rule?.teams ?? []).map((t) => t.namespace));
    setUsers((rule?.users ?? []).map((u) => u.account));
    setGroupDraft("");
    setTeamDraft("");
    setEditing(true);
  };

  const addGroup = () => {
    const clean = groupDraft.trim();
    if (clean && !groups.includes(clean)) {
      setGroups([...groups, clean]);
    }
    setGroupDraft("");
  };

  const addTeam = () => {
    const clean = teamDraft.trim().toLowerCase();
    if (clean && !teams.includes(clean)) {
      setTeams([...teams, clean]);
    }
    setTeamDraft("");
  };

  const handleSave = async () => {
    const title =
      visibility === "inherit"
        ? `${ns}/${pkg} now inherits access from ${ns}.`
        : `Saved ${visibility === "private" ? "restricted" : "company-wide"} access for ${ns}/${pkg}.`;
    try {
      await save.mutateAsync({
        groups: [...new Set([...groups, groupDraft.trim()].filter(Boolean))],
        teams: [...new Set([...teams, teamDraft.trim().toLowerCase()].filter(Boolean))],
        users,
        visibility,
      });
      toast.add({
        title,
        type: "success",
      });
      setEditing(false);
    } catch (error) {
      toast.add({
        title: error instanceof Error ? error.message : "Could not save access rules.",
        type: "destructive",
      });
    }
  };

  return (
    <Card>
      <CardHeader className="flex flex-row items-center justify-between space-y-0 pb-2">
        <CardTitle className="text-sm font-semibold">Who can use this plugin</CardTitle>
        {canEdit && !editing && (
          <Button
            type="button"
            size="sm"
            variant="ghost"
            onClick={startEdit}
            disabled={isLoading || !rule}
          >
            Edit
          </Button>
        )}
      </CardHeader>
      <CardContent className="space-y-3 text-sm">
        {isLoading ? (
          <div aria-busy="true" className="space-y-3">
            <Skeleton className="h-6 w-40" />
            <Skeleton className="h-8 w-full" />
            {restricted && <Skeleton className="h-16 w-full" />}
          </div>
        ) : isError ? (
          <p role="alert">
            Couldn’t read access.{" "}
            <Button disabled={isFetching} onClick={() => void refetch()}>
              Try again
            </Button>
          </p>
        ) : !editing ? (
          <>
            <div className="flex items-center gap-2">
              <Badge variant={restricted ? "warning" : "success"}>
                {restricted ? "Role-restricted" : "Company-wide (Public)"}
              </Badge>
              {rule && rule.visibility === "inherit" && (
                <span className="text-xs text-muted-foreground">Inherited from {ns}</span>
              )}
            </div>
            <p className="text-xs text-muted-foreground">
              {restricted
                ? "Only members of the allowed AD/Entra security groups, teams, or people below can see and install this package."
                : "Anyone signed in at the company can discover and install this package."}
            </p>
            {rule && (rule.groups.length > 0 || rule.teams.length > 0 || rule.users.length > 0) && (
              <div className="space-y-2 border-t border-border/60 pt-2 text-xs">
                {rule.groups.length > 0 && (
                  <div>
                    <p className="mb-1 font-medium text-muted-foreground">AD / Entra Groups</p>
                    <div className="flex flex-wrap gap-1">
                      {rule.groups.map((g) => (
                        <Badge key={g} variant="secondary" className="font-mono">
                          {g}
                        </Badge>
                      ))}
                    </div>
                  </div>
                )}
                {rule.teams.length > 0 && (
                  <div>
                    <p className="mb-1 font-medium text-muted-foreground">Allowed Teams</p>
                    <div className="flex flex-wrap gap-1">
                      {rule.teams.map((t) => (
                        <Badge key={t.namespace} variant="outline">
                          {t.displayName} ({t.namespace})
                        </Badge>
                      ))}
                    </div>
                  </div>
                )}
                {rule.users.length > 0 && (
                  <div>
                    <p className="mb-1 font-medium text-muted-foreground">Allowed People</p>
                    <div className="flex flex-wrap gap-1">
                      {rule.users.map((u) => (
                        <Badge key={u.account} variant="outline">
                          {u.displayName}
                        </Badge>
                      ))}
                    </div>
                  </div>
                )}
              </div>
            )}
          </>
        ) : (
          <div className="space-y-3">
            <div className="space-y-1">
              <Label htmlFor="rbac-vis">Visibility</Label>
              <NativeSelect
                id="rbac-vis"
                value={visibility}
                onChange={(e) => setVisibility(e.target.value as Visibility)}
              >
                <NativeSelectOption value="inherit">Inherit from team ({ns})</NativeSelectOption>
                <NativeSelectOption value="public">Public (everyone at company)</NativeSelectOption>
                <NativeSelectOption value="private">Role-restricted (private)</NativeSelectOption>
              </NativeSelect>
            </div>

            <div className="space-y-1.5">
              <Label htmlFor="rbac-group">AD / Entra Security Groups</Label>
              <div className="flex gap-1.5">
                <Input
                  id="rbac-group"
                  placeholder="e.g. SG-Research-Analysts"
                  value={groupDraft}
                  onChange={(e) => setGroupDraft(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") {
                      e.preventDefault();
                      addGroup();
                    }
                  }}
                />
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  disabled={!groupDraft.trim() || groups.includes(groupDraft.trim())}
                  onClick={addGroup}
                >
                  Add
                </Button>
              </div>
              {groups.length > 0 && (
                <div className="flex flex-wrap gap-1 pt-1">
                  {groups.map((g) => (
                    <Badge key={g} variant="secondary" className="gap-1 font-mono">
                      {g}
                      <button
                        type="button"
                        aria-label={`Remove ${g}`}
                        onClick={() => setGroups(groups.filter((x) => x !== g))}
                      >
                        <XIcon className="size-3" />
                      </button>
                    </Badge>
                  ))}
                </div>
              )}
            </div>

            <div className="space-y-1.5">
              <Label htmlFor="rbac-team">Allowed Team Namespaces</Label>
              <div className="flex gap-1.5">
                <Input
                  id="rbac-team"
                  placeholder="e.g. data-team"
                  value={teamDraft}
                  onChange={(e) => setTeamDraft(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") {
                      e.preventDefault();
                      addTeam();
                    }
                  }}
                />
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  disabled={!teamDraft.trim() || teams.includes(teamDraft.trim().toLowerCase())}
                  onClick={addTeam}
                >
                  Add
                </Button>
              </div>
              {teams.length > 0 && (
                <div className="flex flex-wrap gap-1 pt-1">
                  {teams.map((t) => (
                    <Badge key={t} variant="outline" className="gap-1">
                      {t}
                      <button
                        type="button"
                        aria-label={`Remove ${t}`}
                        onClick={() => setTeams(teams.filter((x) => x !== t))}
                      >
                        <XIcon className="size-3" />
                      </button>
                    </Badge>
                  ))}
                </div>
              )}
            </div>

            <div className="flex justify-end gap-2 pt-1">
              <Button
                type="button"
                size="sm"
                disabled={save.isPending}
                variant="ghost"
                onClick={() => setEditing(false)}
              >
                Cancel
              </Button>
              <Button type="button" size="sm" onClick={handleSave} disabled={save.isPending}>
                {save.isPending ? "Saving..." : "Save Access"}
              </Button>
            </div>
          </div>
        )}
      </CardContent>
    </Card>
  );
}
