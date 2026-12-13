/* Team members & AD/Entra group bindings tab for /teams/$ns. */

import {
  Badge,
  Button,
  Card,
  CardContent,
  CardHeader,
  CardTitle,
  DateTime,
  ErrorAlert,
  Input,
  Label,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@basis/ui";
import { useState } from "react";
import type { ReactElement } from "react";

import { useRemoveTeamMember, useSetTeamMember } from "#api/client.ts";
import type { TeamRole, TeamView } from "#api/client.ts";
import { runAsync } from "#domain/async.ts";
import { humanizeRole } from "#domain/labels.ts";

import { TeamGroupsCard } from "./team-groups-card.tsx";

const memberAccountPlaceholder = String.raw`CONTOSO\jordan.lee`;

const memberRoleItems = [
  { label: "Member", value: "member" },
  { label: "Publisher", value: "publisher" },
  { label: "Owner", value: "owner" },
] as const;

function TeamMembersCard({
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
  const setMember = useSetTeamMember();
  const removeMember = useRemoveTeamMember();
  const [account, setAccount] = useState("");
  const [role, setRole] = useState<TeamRole>("publisher");

  const addMember = async (): Promise<void> => {
    onError(null);
    try {
      await setMember.mutateAsync({ data: { account: account.trim(), role }, ns: team.namespace });
      setAccount("");
      onChanged();
    } catch (error: unknown) {
      onError(error);
    }
  };

  const handleRemoveMember = async (memberAccount: string): Promise<void> => {
    onError(null);
    try {
      await removeMember.mutateAsync({ ns: team.namespace, params: { account: memberAccount } });
      onChanged();
    } catch (error: unknown) {
      onError(error);
    }
  };

  return (
    <Card>
      <CardHeader>
        <CardTitle>Members ({String(team.members.length)})</CardTitle>
      </CardHeader>
      <CardContent>
        <div className="space-y-4">
          {isOwner && (
            <div className="flex flex-wrap items-end gap-2">
              <div className="space-y-1">
                <Label htmlFor="add-member-acct">Account</Label>
                <Input
                  id="add-member-acct"
                  value={account}
                  onChange={(event) => {
                    setAccount(event.target.value);
                  }}
                  placeholder={memberAccountPlaceholder}
                />
              </div>
              <div className="w-36 space-y-1">
                <Label htmlFor="add-member-role">Role</Label>
                <Select
                  items={memberRoleItems}
                  value={role}
                  onValueChange={(next) => {
                    if (next === "member" || next === "publisher" || next === "owner") {
                      setRole(next);
                    }
                  }}
                >
                  <SelectTrigger id="add-member-role" className="w-full">
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    {memberRoleItems.map((item) => (
                      <SelectItem key={item.value} value={item.value}>
                        {item.label}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              </div>
              <Button
                type="button"
                size="sm"
                disabled={setMember.isPending || account.trim() === ""}
                onClick={() => {
                  runAsync(addMember);
                }}
              >
                Add member
              </Button>
            </div>
          )}
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>Name</TableHead>
                <TableHead>Account</TableHead>
                <TableHead>Role</TableHead>
                <TableHead>Joined</TableHead>
                {isOwner && <TableHead>Actions</TableHead>}
              </TableRow>
            </TableHeader>
            <TableBody>
              {team.members.map((member) => (
                <TableRow key={member.account}>
                  <TableCell>
                    <span className="font-medium">{member.displayName}</span>
                  </TableCell>
                  <TableCell>
                    <span className="font-mono text-xs">{member.account}</span>
                  </TableCell>
                  <TableCell>
                    <Badge variant="outline">{humanizeRole(member.role)}</Badge>
                  </TableCell>
                  <TableCell>
                    <DateTime value={member.joinedAt} show="date" />
                  </TableCell>
                  {isOwner && (
                    <TableCell>
                      <Button
                        type="button"
                        variant="ghost"
                        size="xs"
                        onClick={() => {
                          runAsync(async () => handleRemoveMember(member.account));
                        }}
                      >
                        Remove
                      </Button>
                    </TableCell>
                  )}
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </div>
      </CardContent>
    </Card>
  );
}

function TeamMembersTab({
  team,
  isOwner,
  onChanged,
}: {
  readonly team: TeamView;
  readonly isOwner: boolean;
  readonly onChanged: () => void;
}): ReactElement {
  const [actionError, setActionError] = useState<unknown>(null);
  return (
    <div className="space-y-6">
      {actionError !== null && <ErrorAlert error={actionError} />}
      <TeamMembersCard
        team={team}
        isOwner={isOwner}
        onChanged={onChanged}
        onError={setActionError}
      />
      <TeamGroupsCard
        team={team}
        isOwner={isOwner}
        onChanged={onChanged}
        onError={setActionError}
      />
    </div>
  );
}

export { TeamMembersTab };
