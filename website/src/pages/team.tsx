/* Team management page (/teams/$ns): members, AD/Entra groups, starter kit, feedback inbox, sharing, and CI link. */

import {
  Badge,
  Button,
  ButtonLink,
  ErrorAlert,
  Page,
  QueryState,
  Tabs,
  TabsContent,
  TabsList,
  TabsTrigger,
  TypedConfirmDialog,
} from "@basis/ui";
import { useQueryClient } from "@tanstack/react-query";
import { Link, useNavigate, useParams } from "@tanstack/react-router";
import { useState } from "react";
import type { ReactElement } from "react";

import {
  getTeamFeedbackQueryKey,
  getTeamQueryKey,
  useDeleteTeam,
  useTeam,
  useTeamFeedback,
} from "#api/client.ts";
import type { TeamView } from "#api/client.ts";
import { FeedbackInbox } from "#components/feedback-inbox.tsx";
import { ShareDialog } from "#components/share-dialog.tsx";
import { runAsync } from "#domain/async.ts";

import { TeamMembersTab } from "./team-members-tab.tsx";

function TeamBody({ team }: { readonly team: TeamView }): ReactElement {
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const feedbackQuery = useTeamFeedback(team.namespace);
  const deleteTeam = useDeleteTeam();
  const [dialog, setDialog] = useState<"none" | "share" | "delete">("none");
  const [actionError, setActionError] = useState<unknown>(null);
  const isOwner = team.role === "owner";

  const handleDelete = async (): Promise<void> => {
    setActionError(null);
    try {
      await deleteTeam.mutateAsync({ ns: team.namespace });
      await navigate({ to: "/teams" });
    } catch (error: unknown) {
      setActionError(error);
    }
  };

  return (
    <Page
      eyebrow={team.namespace}
      title={team.displayName}
      breadcrumb={team.displayName}
      meta={
        <div className="flex items-center gap-1.5">
          <Badge variant="outline">{team.role}</Badge>
          <Badge variant="secondary">{team.visibility}</Badge>
          {team.starterKit !== null && <Badge variant="info">Starter kit: {team.starterKit}</Badge>}
        </div>
      }
      actions={
        <div className="flex flex-wrap items-center gap-2">
          <ButtonLink
            variant="outline"
            size="sm"
            render={<Link to="/teams/$ns/ci" params={{ ns: team.namespace }} />}
          >
            CI &amp; tokens
          </ButtonLink>
          {isOwner && (
            <>
              <Button
                type="button"
                variant="outline"
                size="sm"
                onClick={() => {
                  setDialog("share");
                }}
              >
                Space access
              </Button>
              <Button
                type="button"
                variant="destructive"
                size="sm"
                onClick={() => {
                  setDialog("delete");
                }}
              >
                Delete team
              </Button>
            </>
          )}
        </div>
      }
    >
      <div className="space-y-4">
        {actionError !== null && <ErrorAlert error={actionError} />}
        <Tabs defaultValue="members">
          <TabsList variant="line">
            <TabsTrigger value="members">Members &amp; groups</TabsTrigger>
            <TabsTrigger value="feedback">Team feedback</TabsTrigger>
          </TabsList>
          <TabsContent value="members">
            <div className="pt-4">
              <TeamMembersTab
                team={team}
                isOwner={isOwner}
                onChanged={() => {
                  runAsync(async () =>
                    queryClient.invalidateQueries({ queryKey: getTeamQueryKey(team.namespace) }),
                  );
                }}
              />
            </div>
          </TabsContent>
          <TabsContent value="feedback">
            <div className="pt-4">
              <QueryState query={feedbackQuery} isEmpty={() => false}>
                {(result) => (
                  <FeedbackInbox
                    items={result.data.items}
                    canManage={isOwner || team.role === "publisher"}
                    onUpdated={() => {
                      runAsync(async () =>
                        queryClient.invalidateQueries({
                          queryKey: getTeamFeedbackQueryKey(team.namespace),
                        }),
                      );
                    }}
                  />
                )}
              </QueryState>
            </div>
          </TabsContent>
        </Tabs>
      </div>

      <ShareDialog
        open={dialog === "share"}
        onOpenChange={(open) => {
          setDialog(open ? "share" : "none");
        }}
        ns={team.namespace}
        title={team.displayName}
      />
      <TypedConfirmDialog
        open={dialog === "delete"}
        onOpenChange={(open) => {
          setDialog(open ? "delete" : "none");
        }}
        title={`Delete team ${team.displayName}?`}
        description="A team can only be deleted once it has no active packages. This cannot be undone."
        confirmText={team.namespace}
        actionLabel="Delete team"
        onConfirm={() => {
          runAsync(handleDelete);
        }}
      />
    </Page>
  );
}

function TeamPage(): ReactElement {
  const { ns } = useParams({ strict: false });
  const namespace = typeof ns === "string" ? ns : "";
  const teamQuery = useTeam(namespace, { query: { enabled: namespace !== "" } });

  return (
    <QueryState query={teamQuery} isEmpty={() => false}>
      {(result) => <TeamBody team={result.data} />}
    </QueryState>
  );
}

export { TeamPage };
