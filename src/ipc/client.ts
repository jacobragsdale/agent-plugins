import { invoke } from "@tauri-apps/api/core";
import { IPC_ERROR_KINDS, TRUST_TIERS } from "./types";
import type { AppState, CatalogItem, Connector, IpcError, IpcErrorKind, OperationOutcome, ScheduledSync, TrustTier } from "./types";

export const SCHEDULED_SYNC_EVENT = "scheduled-sync";
/** Carries an `agent-plugins://` link the running app was opened with. */
export const DEEP_LINK_EVENT = "deep-link";
/** Carries `state.db`'s new revision whenever this window, a sync, or the CLI changed something. */
export const STATE_CHANGED_EVENT = "state-changed";

/** The commands `lib.rs` registers with `generate_handler!`, in its order; a test keeps the two lists the same. */
export const IPC_COMMANDS = [
  "load_cached_manifest_state",
  "run_preflight",
  "sync_manifest_state",
  "install_item",
  "replace_item",
  "set_pin",
  "set_manual_invocation",
  "uninstall_item",
  "set_excluded_apps",
  "save_connector_settings",
  "export_cowork",
  "test_mcp_connection",
  "reset_app",
  "take_pending_link",
  "plan_items",
  "run_items"
] as const;

export type IpcCommand = (typeof IPC_COMMANDS)[number];

/**
 * Calls a backend command and trusts its result to be `T`. The Rust side
 * builds these payloads from typed structs, and contract tests pin both sides
 * to `src/ipc/fixtures` (see `schemas.test.ts`), so the window does not parse
 * every package on every load. That keeps `zod` out of the bundle and a large
 * catalog off the main thread.
 */
export async function invokeTyped<T>(command: IpcCommand, args?: Record<string, unknown>): Promise<T> {
  return args === undefined ? invoke<T>(command) : invoke<T>(command, args);
}

/** A tier a newer backend added reads as `local`, the most careful copy, rather than breaking the card. */
function knownTier(tier: TrustTier): TrustTier {
  return TRUST_TIERS.includes(tier) ? tier : "local";
}

function withKnownTiers(item: CatalogItem): CatalogItem {
  const connectorsKnown = item.connectors.every((connector) => knownTier(connector.trustTier) === connector.trustTier);
  if (connectorsKnown && (item.trustTier === null || knownTier(item.trustTier) === item.trustTier)) {
    return item;
  }
  const connectors = connectorsKnown ? item.connectors : item.connectors.map((connector): Connector => ({ ...connector, trustTier: knownTier(connector.trustTier) }));
  return { ...item, trustTier: item.trustTier === null ? null : knownTier(item.trustTier), connectors };
}

/** The state as the window reads it; the same object when nothing needed fixing, which is every time today. */
export function normalizeState(state: AppState): AppState {
  const items = state.items.map(withKnownTiers);
  return items.every((item, index) => item === state.items[index]) ? state : { ...state, items };
}

/** Checks the marketplace and returns the state it leaves. */
export async function syncState(): Promise<AppState> {
  return normalizeState(await invokeTyped<AppState>("sync_manifest_state"));
}

/** The state saved by the last sync or action; null before the first one. */
export async function loadCachedState(): Promise<AppState | null> {
  const cached = await invokeTyped<AppState | null>("load_cached_manifest_state");
  return cached === null ? null : normalizeState(cached);
}

/** Runs a command that changes packages. The backend leaves `warnings` out when there are none. */
export async function invokeOutcome(command: IpcCommand, args: Record<string, unknown>): Promise<OperationOutcome> {
  const outcome = await invokeTyped<Readonly<{ backupPaths: readonly string[]; warnings?: readonly string[] }>>(command, args);
  return { backupPaths: outcome.backupPaths, warnings: outcome.warnings ?? [] };
}

function isRecord(value: unknown): value is Readonly<Record<string, unknown>> {
  return typeof value === "object" && value !== null;
}

function isNonEmptyString(value: unknown): value is string {
  return typeof value === "string" && value.length > 0;
}

function isIpcErrorKind(value: unknown): value is IpcErrorKind {
  return IPC_ERROR_KINDS.some((kind) => kind === value);
}

/** The backend's typed rejection: a known `kind`, a non-empty `message`, and an optional non-empty `detail`. */
export function isIpcError(value: unknown): value is IpcError {
  return isRecord(value) && isIpcErrorKind(value["kind"]) && isNonEmptyString(value["message"]) && (value["detail"] === undefined || isNonEmptyString(value["detail"]));
}

/** A `scheduled-sync` event: a fresh state, or the typed error the sync failed with. */
export function isScheduledSync(value: unknown): value is ScheduledSync {
  if (!isRecord(value)) {
    return false;
  }
  return (value["kind"] === "updated" && isRecord(value["state"]) && Array.isArray(value["state"]["items"])) || (value["kind"] === "failed" && isIpcError(value["error"]));
}

/** A `state-changed` event: `state.db`'s new revision. */
export function isStateRevision(value: unknown): value is number {
  return typeof value === "number" && Number.isInteger(value) && value >= 0;
}

type SchemaIssue = Readonly<{ message: string; path: readonly PropertyKey[] }>;

/** A schema validation failure, recognized by its `issues` list rather than by library, so no validator ships with the window. */
function schemaIssues(reason: unknown): readonly SchemaIssue[] | null {
  if (!(reason instanceof Error) || !("issues" in reason) || !Array.isArray(reason.issues)) {
    return null;
  }
  return reason.issues
    .filter(isRecord)
    .map((issue) => ({
      message: typeof issue["message"] === "string" ? issue["message"] : "Invalid value",
      path: Array.isArray(issue["path"]) ? issue["path"].filter((key): key is PropertyKey => typeof key === "string" || typeof key === "number") : []
    }));
}

function describeIssues(issues: readonly SchemaIssue[]): string {
  return issues.map((issue) => (issue.path.length === 0 ? `✖ ${issue.message}` : `✖ ${issue.message}\n  → at ${issue.path.map(String).join(".")}`)).join("\n");
}

/** What the window shows: a plain-language summary, with the raw text behind "Details". `kind` is null for an untyped (string) error. */
export type AppError = Readonly<{ kind: IpcErrorKind | null; summary: string; detail: string | null }>;

const SOMETHING_WENT_WRONG = "Something went wrong.";

/**
 * Turns a rejection into something a person can read. `context` names what
 * failed in plain words ("Couldn't install Python standards."); the raw
 * backend text then goes to `detail` instead of the summary.
 */
export function toAppError(reason: unknown, context?: string): AppError {
  if (isIpcError(reason)) {
    const { kind, message, detail } = reason;
    if (kind === "bug") {
      return { kind, summary: joined(context, SOMETHING_WENT_WRONG), detail: detail === undefined ? message : `${message}\n${detail}` };
    }
    return { kind, summary: joined(context, message), detail: detail ?? null };
  }
  const issues = schemaIssues(reason);
  if (issues !== null) {
    return { kind: "bug", summary: joined(context, SOMETHING_WENT_WRONG), detail: `Agent Plugins received data it could not read.\n${describeIssues(issues)}` };
  }
  const raw = reason instanceof Error ? reason.message : String(reason);
  return context === undefined ? { kind: null, summary: raw, detail: null } : { kind: null, summary: context, detail: raw };
}

function joined(context: string | undefined, message: string): string {
  return context === undefined ? message : `${context} ${message}`;
}

/**
 * What the window does with a failure: `offline` feeds the offline banner
 * instead of a red error, `retry` tries a person's action once more on its
 * own, and `show` puts the message on screen.
 */
export type ErrorResponse = "offline" | "retry" | "show";

export function errorResponse(kind: IpcErrorKind | null): ErrorResponse {
  switch (kind) {
    case "offline":
      return "offline";
    case "locked":
    case "retryable":
      return "retry";
    case "needsUser":
    case "bug":
    case null:
      return "show";
  }
}

export const RETRY_DELAY_MILLIS = 3000;

/** Runs a person's action, and once more after a short wait when the failure is one that usually clears up (a locked file, a dropped connection). */
export async function withRetry<T>(task: () => Promise<T>, onRetrying: () => void, delayMillis: number = RETRY_DELAY_MILLIS): Promise<T> {
  try {
    return await task();
  } catch (reason) {
    if (errorResponse(toAppError(reason).kind) !== "retry") {
      throw reason;
    }
    onRetrying();
    await new Promise<void>((resolve) => {
      setTimeout(resolve, delayMillis);
    });
    return task();
  }
}

/** After the retry also failed: the message plus what the person can do, such as closing the app that holds the file. */
export function explainAfterRetry(error: AppError, appNames: readonly string[]): AppError {
  if (errorResponse(error.kind) !== "retry") {
    return error;
  }
  const app = appNames.find((name) => error.summary.includes(name) || (error.detail?.includes(name) ?? false));
  const advice = app === undefined ? (error.kind === "locked" ? "Another program is using these files. Close it, then try again." : "Try again in a moment.") : `Close ${app} and try again.`;
  return { ...error, summary: `${error.summary} ${advice}` };
}
