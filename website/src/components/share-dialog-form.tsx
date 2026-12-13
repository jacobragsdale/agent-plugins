/* Form fields & chip lists for ShareDialog. */

import {
  Badge,
  Button,
  Input,
  Label,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  XIcon,
} from "@basis/ui";
import type { ReactElement } from "react";

import type { Visibility } from "#api/client.ts";

interface ShareDraft {
  readonly visibility: Visibility;
  readonly users: readonly string[];
  readonly teams: readonly string[];
  readonly groups: readonly string[];
}

function ShareChips({
  label,
  values,
  onRemove,
}: {
  readonly label: string;
  readonly values: readonly string[];
  readonly onRemove: (value: string) => void;
}): ReactElement | null {
  if (values.length === 0) {
    return null;
  }
  return (
    <div className="space-y-1.5">
      <p className="text-xs font-medium text-muted-foreground">{label}</p>
      <div className="flex flex-wrap gap-1.5">
        {values.map((entry) => (
          <Badge key={entry} variant="secondary">
            <span>{entry}</span>
            <button
              type="button"
              aria-label={`Remove ${entry}`}
              className="ml-1 inline-flex items-center"
              onClick={() => {
                onRemove(entry);
              }}
            >
              <span className="inline-flex size-3 items-center justify-center">
                <XIcon aria-hidden="true" />
              </span>
            </button>
          </Badge>
        ))}
      </div>
    </div>
  );
}

function ShareFormContent({
  draft,
  itemId,
  placeholder,
  entryInput,
  onEntryInput,
  onDraft,
}: {
  readonly draft: ShareDraft;
  readonly itemId: string | undefined;
  readonly placeholder: string;
  readonly entryInput: string;
  readonly onEntryInput: (next: string) => void;
  readonly onDraft: (next: ShareDraft) => void;
}): ReactElement {
  const addEntry = (kind: "user" | "team" | "group"): void => {
    const trimmed = entryInput.trim();
    if (trimmed === "") {
      return;
    }
    if (kind === "user" && !draft.users.includes(trimmed)) {
      onDraft({ ...draft, users: [...draft.users, trimmed] });
    } else if (kind === "team" && !draft.teams.includes(trimmed)) {
      onDraft({ ...draft, teams: [...draft.teams, trimmed] });
    } else if (kind === "group" && !draft.groups.includes(trimmed)) {
      onDraft({ ...draft, groups: [...draft.groups, trimmed] });
    }
    onEntryInput("");
  };

  const visibilityItems = [
    ...(itemId === undefined ? [] : [{ label: "Inherit from space", value: "inherit" }]),
    { label: "Everyone at the firm", value: "public" },
    { label: "Restricted", value: "private" },
  ];

  return (
    <div className="space-y-4">
      <div className="space-y-2">
        <Label htmlFor="share-visibility">Visibility</Label>
        <Select
          items={visibilityItems}
          value={draft.visibility}
          onValueChange={(next) => {
            if (next === "inherit" || next === "public" || next === "private") {
              onDraft({ ...draft, visibility: next });
            }
          }}
        >
          <SelectTrigger id="share-visibility" className="w-full">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {visibilityItems.map((item) => (
              <SelectItem key={item.value} value={item.value}>
                {item.label}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </div>
      {draft.visibility === "private" && (
        <div className="space-y-3">
          <div className="space-y-2">
            <Label htmlFor="share-entry">Add person, team, or AD group</Label>
            <div className="flex gap-2">
              <Input
                id="share-entry"
                value={entryInput}
                onChange={(event) => {
                  onEntryInput(event.target.value);
                }}
                placeholder={placeholder}
              />
              <Button
                type="button"
                variant="outline"
                size="sm"
                onClick={() => {
                  addEntry("user");
                }}
              >
                Person
              </Button>
              <Button
                type="button"
                variant="outline"
                size="sm"
                onClick={() => {
                  addEntry("team");
                }}
              >
                Team
              </Button>
              <Button
                type="button"
                variant="outline"
                size="sm"
                onClick={() => {
                  addEntry("group");
                }}
              >
                Group
              </Button>
            </div>
          </div>
          <ShareChips
            label="People"
            values={draft.users}
            onRemove={(val) => {
              onDraft({ ...draft, users: draft.users.filter((item) => item !== val) });
            }}
          />
          <ShareChips
            label="Teams"
            values={draft.teams}
            onRemove={(val) => {
              onDraft({ ...draft, teams: draft.teams.filter((item) => item !== val) });
            }}
          />
          <ShareChips
            label="AD / Entra groups"
            values={draft.groups}
            onRemove={(val) => {
              onDraft({ ...draft, groups: draft.groups.filter((item) => item !== val) });
            }}
          />
        </div>
      )}
    </div>
  );
}

export { ShareFormContent };
export type { ShareDraft };
