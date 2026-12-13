/* AD / Entra group bindings card for /teams/$ns. */

import { Badge, Button, Card, CardContent, CardHeader, CardTitle, Input, Label } from "@basis/ui";
import { useState } from "react";
import type { ReactElement } from "react";

import { useRemoveTeamGroup, useSetTeamGroup } from "#api/client.ts";
import type { TeamView } from "#api/client.ts";
import { runAsync } from "#domain/async.ts";

const groupPlaceholder = String.raw`CONTOSO\Data-Engineering`;

function TeamGroupsCard({
  team,
  isOwner,
  onChanged,
  onError,
}: {
  readonly team: TeamView;
  readonly isOwner: boolean;
  readonly onChanged: () => void;
  readonly onError: (error: unknown) => void;
}): ReactElement {
  const setGroup = useSetTeamGroup();
  const removeGroup = useRemoveTeamGroup();
  const [groupName, setGroupName] = useState("");

  const runTeamMutation = async (task: () => Promise<unknown>): Promise<void> => {
    onError(null);
    try {
      await task();
      onChanged();
    } catch (error: unknown) {
      onError(error);
    }
  };

  return (
    <Card>
      <CardHeader>
        <CardTitle>AD / Entra group bindings ({String(team.groups.length)})</CardTitle>
      </CardHeader>
      <CardContent>
        <div className="space-y-4">
          {isOwner && (
            <div className="flex flex-wrap items-end gap-2">
              <div className="space-y-1">
                <Label htmlFor="add-group-name">Group name</Label>
                <Input
                  id="add-group-name"
                  value={groupName}
                  onChange={(event) => {
                    setGroupName(event.target.value);
                  }}
                  placeholder={groupPlaceholder}
                />
              </div>
              <Button
                type="button"
                size="sm"
                disabled={setGroup.isPending || groupName.trim() === ""}
                onClick={() => {
                  runAsync(async () =>
                    runTeamMutation(async () => {
                      await setGroup.mutateAsync({
                        data: { group: groupName.trim(), role: "member" },
                        ns: team.namespace,
                      });
                      setGroupName("");
                    }),
                  );
                }}
              >
                Bind group
              </Button>
            </div>
          )}
          {team.groups.length === 0 ? (
            <p className="text-sm text-muted-foreground">No group bindings yet.</p>
          ) : (
            <ul className="divide-y divide-edge text-sm">
              {team.groups.map((grp) => (
                <li key={grp.group} className="flex items-center justify-between py-2">
                  <span className="font-mono text-xs">
                    {grp.group} <Badge variant="secondary">{grp.role}</Badge>
                  </span>
                  {isOwner && (
                    <Button
                      type="button"
                      variant="ghost"
                      size="xs"
                      onClick={() => {
                        runAsync(async () =>
                          runTeamMutation(async () =>
                            removeGroup.mutateAsync({ group: grp.group, ns: team.namespace }),
                          ),
                        );
                      }}
                    >
                      Remove
                    </Button>
                  )}
                </li>
              ))}
            </ul>
          )}
        </div>
      </CardContent>
    </Card>
  );
}

export { TeamGroupsCard };
