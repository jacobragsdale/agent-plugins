/* Teams & Role Access overview (/teams): list teams, visibility, and create new teams. */

import {
  Badge,
  Button,
  Card,
  CardContent,
  CardHeader,
  CardTitle,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
  Input,
  Label,
  NativeSelect,
  NativeSelectOption,
  Page,
  PlusIcon,
  Skeleton,
  toast,
  UsersIcon,
} from "@basis/ui";
import { Link, useNavigate } from "@tanstack/react-router";
import { useState } from "react";
import type { FormEvent, ReactElement } from "react";

import { useCreateTeam, useTeams } from "#api/client.ts";
import type { Visibility } from "#api/client.ts";

export function TeamsPage(): ReactElement {
  const { data: teams, isLoading, isError, refetch, isFetching } = useTeams();
  const createTeam = useCreateTeam();
  const navigate = useNavigate();

  const [open, setOpen] = useState(false);
  const [namespace, setNamespace] = useState("");
  const [displayName, setDisplayName] = useState("");
  const [visibility, setVisibility] = useState<Visibility>("public");

  const handleCreate = async (e: FormEvent) => {
    e.preventDefault();
    const ns = namespace.trim().toLowerCase();
    if (!ns) return;
    const label = displayName.trim() || ns;
    let errMsg: string | null = null;
    try {
      await createTeam.mutateAsync({
        displayName: label,
        namespace: ns,
        visibility,
      });
    } catch (error) {
      errMsg = error instanceof Error ? error.message : "Could not create team.";
    }
    if (errMsg !== null) {
      toast.add({ title: errMsg, type: "destructive" });
      return;
    }
    toast.add({ title: `Created team ${label}.`, type: "success" });
    setOpen(false);
    setNamespace("");
    setDisplayName("");
    void navigate({ params: { ns }, to: "/teams/$ns" });
  };

  return (
    <Page
      title="Teams"
      description="Choose a team to manage members and plugin access."
      actions={
        <Dialog open={open} onOpenChange={setOpen}>
          <DialogTrigger
            render={
              <Button size="sm">
                <PlusIcon aria-hidden="true" data-icon="inline-start" />
                New team
              </Button>
            }
          />
          <DialogContent>
            <DialogHeader>
              <DialogTitle>Create a team</DialogTitle>
              <DialogDescription>
                Give your team a shared place to publish plugins.
              </DialogDescription>
            </DialogHeader>
            <form onSubmit={handleCreate} className="space-y-4">
              <div className="space-y-1.5">
                <Label htmlFor="team-ns">Team ID</Label>
                <Input
                  id="team-ns"
                  minLength={2}
                  maxLength={16}
                  pattern="[a-z][a-z0-9]*(-[a-z0-9]+)*"
                  title="Use 2 to 16 lowercase letters, digits and single hyphens. Start with a letter."
                  required
                  placeholder="e.g. quant-research"
                  value={namespace}
                  onChange={(e) => setNamespace(e.target.value.toLowerCase())}
                />
              </div>
              <div className="space-y-1.5">
                <Label htmlFor="team-name">Display name (optional)</Label>
                <Input
                  id="team-name"
                  placeholder="e.g. Quantitative Research"
                  value={displayName}
                  onChange={(e) => setDisplayName(e.target.value)}
                />
              </div>
              <div className="space-y-1.5">
                <Label htmlFor="team-vis">Default package visibility</Label>
                <NativeSelect
                  id="team-vis"
                  value={visibility}
                  onChange={(e) => setVisibility(e.target.value as Visibility)}
                >
                  <NativeSelectOption value="public">
                    Public (everyone at company)
                  </NativeSelectOption>
                  <NativeSelectOption value="private">
                    Role-restricted (team &amp; AD groups only)
                  </NativeSelectOption>
                </NativeSelect>
              </div>
              <div className="flex justify-end gap-2">
                <Button type="button" variant="ghost" onClick={() => setOpen(false)}>
                  Cancel
                </Button>
                <Button type="submit" disabled={createTeam.isPending}>
                  {createTeam.isPending ? "Creating..." : "Create team"}
                </Button>
              </div>
            </form>
          </DialogContent>
        </Dialog>
      }
    >
      {isError ? (
        <div role="alert">
          Couldn’t load teams.{" "}
          <Button disabled={isFetching} onClick={() => void refetch()}>
            {isFetching ? "Loading…" : "Try again"}
          </Button>
        </div>
      ) : isLoading ? (
        <div className="grid gap-4 md:grid-cols-2 lg:grid-cols-3">
          <Skeleton className="h-36 rounded-md" />
          <Skeleton className="h-36 rounded-md" />
        </div>
      ) : !teams || teams.length === 0 ? (
        <Card className="p-8 text-center text-sm text-muted-foreground">
          You haven’t joined a team yet. Create one to share plugins with colleagues.
        </Card>
      ) : (
        <div className="grid gap-4 md:grid-cols-2 lg:grid-cols-3">
          {teams.map((t) => (
            <Card key={t.namespace} className="transition-colors hover:border-primary/40">
              <CardHeader className="pb-2">
                <div className="flex items-center justify-between gap-2">
                  <Badge variant={t.visibility === "private" ? "warning" : "outline"}>
                    {t.visibility === "private" ? "Role-restricted" : "Public"}
                  </Badge>
                  <Badge variant="secondary">{t.role}</Badge>
                </div>
                <CardTitle className="pt-1 text-base">
                  <Link to="/teams/$ns" params={{ ns: t.namespace }} className="hover:underline">
                    {t.displayName}
                  </Link>
                </CardTitle>
                <p className="font-mono text-xs text-muted-foreground">{t.namespace}</p>
              </CardHeader>
              <CardContent className="flex items-center justify-between text-xs text-muted-foreground">
                <span className="inline-flex items-center gap-1">
                  <UsersIcon className="size-3.5" />
                  {t.memberCount} direct member{t.memberCount === 1 ? "" : "s"}
                </span>
                <Link
                  to="/teams/$ns"
                  params={{ ns: t.namespace }}
                  className="font-medium text-primary hover:underline"
                >
                  Manage team →
                </Link>
              </CardContent>
            </Card>
          ))}
        </div>
      )}
    </Page>
  );
}
