import { confirm } from "@tauri-apps/plugin-dialog";
import type { AppError } from "../ipc/client";
import type { AgentProfile, AppState, CatalogItem, ItemStatus, OperationOutcome } from "../ipc/schemas";
import type { InfoNotice } from "../components/Notice";
import { usageLines } from "./marketplace";

export type AccentColor = "amber" | "blue" | "gray" | "green" | "red";

// The status values come from the backend and stay as they are; these labels are the plain words the window shows.
export function statusLabel(status: ItemStatus): string {
  switch (status) {
    case "available":
      return "Available";
    case "installed":
      return "Installed";
    case "updateAvailable":
      return "Update available";
    case "removed":
      return "No longer offered";
    case "conflict":
      return "Files already there";
    case "partiallyInstalled":
      return "Partly installed";
    case "missing":
      return "Restoring on next check";
  }
}

export function statusColor(status: ItemStatus): AccentColor {
  switch (status) {
    case "installed":
      return "green";
    case "updateAvailable":
      return "blue";
    case "available":
    case "missing":
      return "gray";
    case "removed":
    case "conflict":
    case "partiallyInstalled":
      return "amber";
  }
}

export function primaryActionLabel(status: ItemStatus): string {
  switch (status) {
    case "available":
      return "Install";
    case "updateAvailable":
    case "partiallyInstalled":
      return "Update";
    case "installed":
    case "removed":
    case "missing":
      return "Uninstall";
    case "conflict":
      return "Replace…";
  }
}

export function primaryActionColor(status: ItemStatus): AccentColor {
  switch (status) {
    case "available":
    case "updateAvailable":
    case "partiallyInstalled":
      return "green";
    case "installed":
    case "removed":
    case "missing":
      return "red";
    case "conflict":
      return "amber";
  }
}

/** The badge for a component kind, or null for one a person has no word for. */
export function componentLabel(kind: string): string | null {
  switch (kind) {
    case "skill":
      return "Skill";
    case "mcpServer":
      return "MCP server";
    default:
      return null;
  }
}

/** Arguments every package command takes: the canonical id, and the component when the click was on one part. */
export function itemCommandArgs(item: CatalogItem, componentId: string | undefined, extra: Readonly<Record<string, unknown>>): Record<string, unknown> {
  return componentId === undefined ? { id: item.id, ...extra } : { id: item.id, componentId, ...extra };
}

/** Each package's digest as an approval dialog showed it, so the backend can ask again about one that changed meanwhile. */
export function shownDigests(items: readonly CatalogItem[]): Record<string, string> {
  return Object.fromEntries(items.map((item) => [item.id, item.digest]));
}

export type ItemCommandName = "install_item" | "replace_item" | "uninstall_item";

export function commandForStatus(status: ItemStatus): ItemCommandName {
  if (status === "conflict") {
    return "replace_item";
  }
  if (status === "installed" || status === "removed" || status === "missing") {
    return "uninstall_item";
  }
  return "install_item";
}

const COMMAND_VERBS = { install_item: "install", replace_item: "replace", uninstall_item: "uninstall" } as const;

/** What clicking a package (or one of its parts) does: the command, the confirmation first, and the words around it. */
export type ItemCommand = Readonly<{ command: ItemCommandName; verb: string; review: (() => Promise<boolean>) | null; backupLead: string; trustApproved: boolean }>;

export function itemCommand(item: CatalogItem, componentId: string | undefined): ItemCommand | null {
  const component = componentId === undefined ? item : item.components.find((entry) => entry.id === componentId);
  if (component === undefined) {
    return null;
  }
  const command = commandForStatus(component.status);
  let review: ItemCommand["review"] = null;
  if (command === "replace_item") {
    review = reviewReplace;
  } else if (component.status === "removed") {
    review = async () => reviewRemovedUninstall(item.name);
  }
  return { command, verb: COMMAND_VERBS[command], review, backupLead: "The files that were there before were backed up to", trustApproved: command !== "uninstall_item" && component.requiresApproval };
}

// Nothing offers a "no longer offered" package any more, so once uninstalled it cannot come back.
export async function reviewRemovedUninstall(name: string): Promise<boolean> {
  return confirm(`${name} is no longer offered by the marketplace, so you won't be able to install it again. Uninstall?`, {
    title: "Uninstall",
    kind: "warning",
    okLabel: "Uninstall",
    cancelLabel: "Cancel"
  });
}

export async function reviewReplace(): Promise<boolean> {
  return confirm("Files that Agent Plugins did not install are already in the way. They will be backed up, then replaced.", {
    title: "Replace",
    kind: "warning",
    okLabel: "Back up and replace",
    cancelLabel: "Cancel"
  });
}

/** Any web page can open an `agent-plugins://` link, so the window always asks before a link installs anything. */
export async function reviewLinkInstall(name: string, publisher: string | null): Promise<boolean> {
  const from = publisher === null ? "" : ` from ${publisher}`;
  return confirm(`A link asked to install ${name}${from}. Install it?`, { title: "Install", kind: "info", okLabel: "Install", cancelLabel: "Cancel" });
}

export async function reviewBundleUninstall(bundle: string, names: readonly string[]): Promise<boolean> {
  return confirm(`Uninstall everything in ${bundle}: ${names.join(", ")}? Packages you also installed on their own go too.`, {
    title: "Uninstall all",
    kind: "warning",
    okLabel: "Uninstall",
    cancelLabel: "Cancel"
  });
}

export async function reviewReset(): Promise<boolean> {
  return confirm("Uninstall every package and delete all Agent Plugins data on this computer?", { title: "Reset", kind: "warning", okLabel: "Reset", cancelLabel: "Cancel" });
}

/** An enabled agent that was not detected but left a message: detection itself was inconclusive, so it is not "not installed". */
export function detectionUnsure(profile: AgentProfile): boolean {
  return !profile.detected && profile.enabled && profile.detectionMessage !== null;
}

/** Whether an AI app is (or may be) here; an inconclusive check does not count as "none found". */
export function hasDetectedAgent(profiles: readonly AgentProfile[]): boolean {
  return profiles.some((profile) => profile.detected || detectionUnsure(profile));
}

/** A package's display name, or its id when the window no longer lists it. */
export function packageName(items: readonly CatalogItem[], id: string): string {
  return items.find((item) => item.id === id)?.name ?? id;
}

/**
 * What a background sync did that is worth a line: the packages it updated,
 * the edited skills it backed up and put back, and the ones it uninstalled
 * because their publisher or an admin pulled them. Files it put back, apps
 * it added packages to, and updates it will retry happen quietly. `folder`
 * is the first backup, for **Open folder**.
 */
export type ReportNotice = Readonly<{ text: string; folder: string | null }>;

export function reportNotice(state: AppState): ReportNotice | null {
  const { updatedItems, restoredItems, removedItems, stillPulled } = state.autoUpdateReport;
  const lines: string[] = [];
  if (updatedItems.length > 0) {
    const updated = updatedItems.map((item) => `${packageName(state.items, item.id)}${item.toVersion === undefined ? "" : ` to ${item.toVersion}`}`);
    lines.push(`Updated ${updated.join(", ")}.`);
  }
  if (restoredItems.length > 0) {
    const names = restoredItems.map((item) => item.name);
    const one = names.length === 1;
    const backups = restoredItems.flatMap((item) => item.backupPaths);
    lines.push(
      `${names.join(", ")} ${one ? "was" : "were"} edited on this computer, so Agent Plugins backed up the edited ${one ? "copy" : "copies"} and restored the published version.${backups.length === 0 ? "" : ` The backup is in ${backups.join(", ")}.`}`
    );
  }
  if (removedItems.length > 0) {
    const who = removedItems.length === 1 ? "its publisher or an admin pulled it" : "their publishers or an admin pulled them";
    lines.push(`Removed ${removedItems.join(", ")}: ${who} from every PC.`);
  }
  lines.push(...stillPulled);
  lines.push(...state.notifications.map((news) => news.text));
  const folder = restoredItems.flatMap((item) => item.backupPaths)[0] ?? null;
  return lines.length === 0 ? null : { text: lines.join(" "), folder };
}

/** A batch that partly failed, summarized by package name with each raw reason behind "Details". */
export function failuresError(verb: string, failures: readonly Readonly<{ id: string; message: string }>[], items: readonly CatalogItem[], from?: string): AppError {
  const names = failures.map((failure) => packageName(items, failure.id));
  const count = `${String(failures.length)} package${failures.length === 1 ? "" : "s"}`;
  const source = from === undefined ? "" : ` from ${from}`;
  return { kind: null, summary: `Couldn't ${verb} ${count}${source}: ${names.join(", ")}.`, detail: failures.map((failure) => `${failure.id}: ${failure.message}`).join("\n") };
}

/** What a finished install says: where to use it in each app that got it, so a success is never silent. */
export function installedNotice(item: CatalogItem, componentId: string | undefined, profiles: readonly AgentProfile[], plan: ItemCommand, outcome: OperationOutcome): InfoNotice {
  const usage = usageLines(item, profiles, componentId ?? null);
  const done = outcomeNotice(plan.backupLead, outcome);
  const lead = plan.verb === "install" && item.status !== "available" ? "is updated" : "is installed";
  const text = [`${item.name} ${lead}.`, ...usage, ...(done === null ? [] : [done.text])].join(" ");
  return { text, folder: done?.folder ?? null, caution: done?.caution ?? false };
}

/** What an uninstall leaves: its outcome, and the MCP server settings kept for this account. */
export function uninstalledNotice(item: CatalogItem, componentId: string | undefined, backupLead: string, outcome: OperationOutcome): InfoNotice | null {
  const done = outcomeNotice(backupLead, outcome);
  const kept = [
    ...new Set(
      item.connectors
        .filter((connector) => componentId === undefined || connector.componentId === componentId)
        .flatMap((connector) => connector.environment.filter((variable) => variable.isSet).map((variable) => variable.name))
    )
  ];
  if (kept.length === 0) {
    return done;
  }
  const one = kept.length === 1;
  const text = `${kept.join(", ")} ${one ? "stays" : "stay"} saved for your account, in case you install it again. Remove ${one ? "it" : "them"} in your account's environment variables if you no longer need ${one ? "it" : "them"}.`;
  return { text: done === null ? text : `${done.text} ${text}`, folder: done?.folder ?? null, caution: done?.caution ?? false };
}

/** What a finished action leaves to read: AI apps it skipped (amber), then where backups went. */
export function outcomeNotice(backupLead: string, outcome: OperationOutcome): InfoNotice | null {
  const parts = [...outcome.warnings];
  if (outcome.backupPaths.length > 0) {
    parts.push(`${backupLead} ${outcome.backupPaths.join(", ")}.`);
  }
  return parts.length === 0 ? null : { text: parts.join(" "), folder: outcome.backupPaths[0] ?? null, caution: outcome.warnings.length > 0 };
}
