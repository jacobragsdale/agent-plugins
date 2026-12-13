/* Teams directory & creation page (/teams). */

import {
  Badge,
  Button,
  Card,
  CardAction,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  ErrorAlert,
  Input,
  Label,
  Page,
  QueryState,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  TextLink,
} from "@basis/ui";
import { useQueryClient } from "@tanstack/react-query";
import { Link, useNavigate } from "@tanstack/react-router";
import { useState } from "react";
import type { ReactElement } from "react";

import { getTeamsQueryKey, useCreateTeam, useTeams } from "#api/client.ts";
import type { Visibility } from "#api/client.ts";
import { runAsync } from "#domain/async.ts";
import { suggestNamespace } from "#domain/format.ts";
import { humanizeRole, humanizeVisibility } from "#domain/labels.ts";

const teamVisibilityItems = [
  { label: "Everyone at the firm", value: "public" },
  { label: "Team members only", value: "private" },
] as const;

const elevatedRoles = new Set(["owner", "maintainer", "publisher"]);

function CreateTeamDialog({
  open,
  onOpenChange,
}: {
  readonly open: boolean;
  readonly onOpenChange: (open: boolean) => void;
}): ReactElement {
  const createTeam = useCreateTeam();
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const [displayName, setDisplayName] = useState("");
  const [namespace, setNamespace] = useState("");
  const [visibility, setVisibility] = useState<Visibility>("public");
  const [error, setError] = useState<unknown>(null);

  const effectiveNs = namespace || suggestNamespace(displayName);

  const handleCreate = async (): Promise<void> => {
    setError(null);
    try {
      const created = await createTeam.mutateAsync({
        data: { displayName: displayName.trim(), namespace: effectiveNs, visibility },
      });
      await queryClient.invalidateQueries({ queryKey: getTeamsQueryKey() });
      onOpenChange(false);
      await navigate({ params: { ns: created.data.namespace }, to: "/teams/$ns" });
    } catch (error_: unknown) {
      setError(error_);
    }
  };

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>Create a team space</DialogTitle>
          <DialogDescription>
            Share a namespace, manage publishers, and connect CI pipelines.
          </DialogDescription>
        </DialogHeader>
        <div className="space-y-3">
          {error !== null && <ErrorAlert error={error} />}
          <div className="space-y-2">
            <Label htmlFor="team-name">Display name</Label>
            <Input
              id="team-name"
              value={displayName}
              onChange={(event) => {
                setDisplayName(event.target.value);
              }}
              placeholder="Data Platform"
            />
          </div>
          <div className="space-y-2">
            <Label htmlFor="team-ns">Namespace (2–16 chars)</Label>
            <Input
              id="team-ns"
              value={effectiveNs}
              onChange={(event) => {
                setNamespace(event.target.value);
              }}
              placeholder="data-platform"
            />
          </div>
          <div className="space-y-2">
            <Label htmlFor="team-vis">Default visibility</Label>
            <Select
              items={teamVisibilityItems}
              value={visibility}
              onValueChange={(next) => {
                if (next === "public" || next === "private") {
                  setVisibility(next);
                }
              }}
            >
              <SelectTrigger id="team-vis" className="w-full">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {teamVisibilityItems.map((item) => (
                  <SelectItem key={item.value} value={item.value}>
                    {item.label}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>
        </div>
        <DialogFooter>
          <Button
            type="button"
            variant="outline"
            onClick={() => {
              onOpenChange(false);
            }}
          >
            Cancel
          </Button>
          <Button
            type="button"
            disabled={createTeam.isPending || displayName.trim() === "" || effectiveNs === ""}
            onClick={() => {
              runAsync(handleCreate);
            }}
          >
            Create team
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

function TeamsPage(): ReactElement {
  const teamsQuery = useTeams();
  const [createOpen, setCreateOpen] = useState(false);

  return (
    <Page
      title="Teams"
      description="Shared namespaces where groups collaborate on skills, MCP servers, and starter kits."
      actions={
        <Button
          type="button"
          size="sm"
          onClick={() => {
            setCreateOpen(true);
          }}
        >
          Create team
        </Button>
      }
    >
      <QueryState
        query={teamsQuery}
        isEmpty={(result) => result.data.length === 0}
        emptyTitle="You are not in any teams yet"
        emptyDescription="Create a team space to collaborate on packages and CI publishing."
      >
        {(result) => (
          <div className="grid grid-cols-1 gap-4 md:grid-cols-2 lg:grid-cols-3">
            {result.data.map((team) => (
              <Card key={team.namespace}>
                <CardHeader>
                  <CardTitle>
                    <TextLink
                      variant="quiet"
                      cover
                      render={<Link to="/teams/$ns" params={{ ns: team.namespace }} />}
                    >
                      {team.displayName}
                    </TextLink>
                  </CardTitle>
                  <CardDescription>
                    <span className="font-mono text-xs">{team.namespace}</span>
                  </CardDescription>
                  {elevatedRoles.has(team.role) && (
                    <CardAction>
                      <Badge variant="outline">{humanizeRole(team.role)}</Badge>
                    </CardAction>
                  )}
                </CardHeader>
                <CardContent>
                  <p className="border-t border-edge pt-3 text-xs text-muted-foreground tabular-nums">
                    {String(team.memberCount)} {team.memberCount === 1 ? "member" : "members"} ·{" "}
                    {humanizeVisibility(team.visibility)}
                  </p>
                </CardContent>
              </Card>
            ))}
          </div>
        )}
      </QueryState>
      <CreateTeamDialog open={createOpen} onOpenChange={setCreateOpen} />
    </Page>
  );
}

export { TeamsPage };
