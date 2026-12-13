import { useState } from "react";
import type { JSX } from "react";
import type { AgentProfile, CatalogItem } from "../ipc/types";
import { Button, Checkbox, Dialog, Text } from "./ui";

/** One MCP server whose apps the person is choosing. */
export type AppsRequest = Readonly<{ item: CatalogItem; componentId: string }>;

/** The apps here that could take the MCP server: those it goes to now, and those it was kept out of. */
function candidates(request: AppsRequest, profiles: readonly AgentProfile[]): readonly AgentProfile[] {
  const component = request.item.components.find((entry) => entry.id === request.componentId);
  const excluded = component?.excludedApps ?? [];
  const usable = new Set(
    request.item.compatibility
      .filter((report) => report.componentId === request.componentId && report.capability.level !== "unsupported" && report.capability.level !== "blocked")
      .map((report) => report.targetId)
  );
  return profiles.filter((profile) => profile.detected && (usable.has(profile.targetId) || excluded.includes(profile.targetId)));
}

/** The apps the MCP server goes to now: every candidate it wasn't kept out of. */
function initiallyChosen(apps: readonly AgentProfile[], excludedNow: readonly string[]): ReadonlySet<string> {
  return new Set(apps.map((profile) => profile.targetId).filter((target) => !excludedNow.includes(target)));
}

/** Mounted only while the person is choosing. */
export function AppsDialog({
  request,
  profiles,
  onSave,
  onClose
}: Readonly<{
  request: AppsRequest;
  profiles: readonly AgentProfile[];
  /** `excluded` are target ids; `added` says an app it was kept out of gets it again, which needs approval. */
  onSave: (request: AppsRequest, excluded: readonly string[], added: boolean) => void;
  onClose: () => void;
}>): JSX.Element {
  const apps = candidates(request, profiles);
  const excludedNow = request.item.components.find((entry) => entry.id === request.componentId)?.excludedApps ?? [];
  const [chosen, setChosen] = useState<ReadonlySet<string>>(() => initiallyChosen(apps, excludedNow));
  // A different request starts again from what it has now, not from the last one's ticks.
  const [shownRequest, setShownRequest] = useState(request);
  if (shownRequest !== request) {
    setShownRequest(request);
    setChosen(initiallyChosen(apps, excludedNow));
  }
  // An app that isn't here right now stays excluded; only the ones shown can change.
  const shown = new Set<string>(apps.map((profile) => profile.targetId));
  const excluded = [...excludedNow.filter((target) => !shown.has(target)), ...apps.map((profile) => profile.targetId).filter((target) => !chosen.has(target))];
  return (
    <Dialog maxWidth={440} title="Which apps use it?" description="Agent Plugins keeps this MCP server out of the apps you clear, and leaves it there on later updates." onClose={onClose}>
      <div className="manage-section">
        {apps.map((profile) => (
          <Text as="label" size="2" key={profile.targetId} className="apps-choice">
            <Checkbox
              checked={chosen.has(profile.targetId)}
              onCheckedChange={(checked) => {
                setChosen((current) => {
                  const next = new Set(current);
                  if (checked) {
                    next.add(profile.targetId);
                  } else {
                    next.delete(profile.targetId);
                  }
                  return next;
                });
              }}
            />{" "}
            {profile.displayName}
          </Text>
        ))}
      </div>
      {chosen.size === 0 ? (
        <Text as="p" color="amber" size="1">
          Keep at least one app, or uninstall the MCP server instead.
        </Text>
      ) : null}
      <div className="dialog-actions">
        <Button variant="soft" color="gray" onClick={onClose}>
          Cancel
        </Button>
        <Button
          disabled={chosen.size === 0}
          onClick={() => {
            // Nothing changed means nothing to write, and nothing to restart.
            const unchanged = excluded.length === excludedNow.length && excluded.every((target) => excludedNow.includes(target));
            if (unchanged) {
              onClose();
            } else {
              onSave(
                request,
                excluded,
                excludedNow.some((target) => chosen.has(target))
              );
            }
          }}
        >
          Save
        </Button>
      </div>
    </Dialog>
  );
}
