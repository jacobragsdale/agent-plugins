import {
  Button,
  ButtonLink,
  CheckIcon,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
  DownloadIcon,
  PlusIcon,
  Skeleton,
  toast,
} from "@basis/ui";
import { useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { useEffect, useState, useSyncExternalStore } from "react";
import type { ReactElement } from "react";

import { useDownloadsManifest, useMe } from "#api/client.ts";
import type { ConnectedDevice, DownloadsManifest, Me } from "#api/client.ts";

export type TargetKind = "package" | "bundle";
export type TrackedActionKind = "install" | "uninstall";
export type TrackedActionPhase = "idle" | "waiting" | "timeout";

export interface PendingTarget {
  readonly id: string;
  readonly name: string;
  readonly kind: TargetKind;
  readonly memberIds?: readonly string[] | undefined;
  readonly memberNames?: Readonly<Record<string, string>> | undefined;
}

export interface TrackedAction {
  readonly key: string;
  readonly action: TrackedActionKind;
  readonly targetId: string;
  readonly targetKind: TargetKind;
  readonly name: string;
  readonly device: string | null;
  readonly trackedIds: readonly string[];
  readonly memberNames?: Readonly<Record<string, string>> | undefined;
  readonly phase: TrackedActionPhase;
  readonly startedAt: number;
  readonly openingToastId: string | null;
}

const APP_LABELS: Readonly<Record<string, string>> = {
  "claude-code": "Claude Code",
  "claude-desktop": "Claude Desktop",
  codex: "Codex",
  cursor: "Cursor",
  "github-copilot": "GitHub Copilot",
  "grok-build": "Grok Build",
  opencode: "OpenCode",
  pi: "Pi",
  chatgpt: "ChatGPT",
};

export function formatAgentName(id: string): string {
  return APP_LABELS[id] ?? id;
}

const ENVIRONMENT_LABELS: Readonly<Record<string, string>> = {
  "windows-vdi": "Windows VDI",
  vdi: "Windows VDI",
  windows: "Windows",
  wsl: "WSL",
  "linux-container": "Linux container",
  linux: "Linux",
  macos: "macOS",
  darwin: "macOS",
};

export function formatEnvironmentName(env?: string | null): string | null {
  if (!env) return null;
  return ENVIRONMENT_LABELS[env.toLowerCase()] ?? env;
}

export function deviceDisplayLabel(
  device: Pick<ConnectedDevice, "device" | "environment">,
): string {
  return formatEnvironmentName(device.environment) ?? device.device;
}

export function setupDeepLink(installId?: string, kind: TargetKind = "package"): string {
  return installId
    ? `agent-plugins://setup?install=${encodeURIComponent(installId)}&kind=${kind}`
    : "agent-plugins://setup";
}

// The retired desktop app also reported agents. Only the 2.1+ helper
// understands setup and removal links.
export function needsUpgrade(me: Pick<Me, "app" | "devices"> | undefined): boolean {
  if (me?.devices && me.devices.length > 0) {
    return !me.devices.some((d) => isHelper(d.version));
  }
  return Boolean(me?.app && !isHelper(me.app.version));
}

function isHelper(version?: string | null): boolean {
  const [major, minor] = (version ?? "").split(".").map(Number);
  return (major ?? 0) > 2 || (major === 2 && (minor ?? 0) >= 1);
}

export function hasApps(me: Pick<Me, "app" | "devices"> | undefined): boolean {
  if (me?.devices && me.devices.length > 0) {
    return me.devices.some((d) => isHelper(d.version) && Boolean(d.agents?.length));
  }
  return !needsUpgrade(me) && Boolean(me?.app?.agents?.length);
}

export function allInstalledIds(me: Pick<Me, "app" | "devices"> | undefined): Set<string> {
  const ids = new Set<string>();
  for (const id of me?.app?.installed ?? []) ids.add(id);
  for (const device of me?.devices ?? []) {
    for (const id of device.installed ?? []) ids.add(id);
  }
  return ids;
}

function browserPlatformHint(): "windows" | "macos" | "linux" | null {
  if (typeof navigator === "undefined") return null;
  const ua = navigator.userAgent;
  if (/windows/i.test(ua)) return "windows";
  if (/macintosh|mac os x/i.test(ua)) return "macos";
  if (/linux/i.test(ua) && !/android/i.test(ua)) return "linux";
  return null;
}

function deviceMatchesPlatform(
  device: Pick<ConnectedDevice, "device" | "environment">,
  platform: "windows" | "macos" | "linux",
): boolean {
  const env = (device.environment ?? "").toLowerCase();
  const id = device.device.toLowerCase();
  if (platform === "windows") {
    return env === "windows" || env === "windows-vdi" || env === "vdi" || id.endsWith(":windows");
  }
  if (platform === "macos") {
    return env === "macos" || env === "darwin" || id.endsWith(":macos");
  }
  return (
    env === "linux" ||
    env === "wsl" ||
    env === "linux-container" ||
    id.endsWith(":linux") ||
    id.includes(":wsl")
  );
}

export function primaryDevice(
  me: Pick<Me, "app" | "devices"> | undefined,
  platformOverride?: "windows" | "macos" | "linux" | null,
): ConnectedDevice | null {
  if (me?.devices && me.devices.length > 0) {
    const helperDevices = me.devices.filter((d) => isHelper(d.version));
    const pool = helperDevices.length > 0 ? helperDevices : me.devices;
    const hint = platformOverride === undefined ? browserPlatformHint() : platformOverride;
    if (hint) {
      const matched = pool.find((d) => deviceMatchesPlatform(d, hint));
      if (matched) return matched;
    }
    return pool[0] ?? null;
  }
  if (me?.app) {
    return { ...me.app, device: me.app.os ?? "This computer" };
  }
  return null;
}

export function installedOnPrimaryDevice(
  me: Pick<Me, "app" | "devices"> | undefined,
  platformOverride?: "windows" | "macos" | "linux" | null,
): Set<string> {
  const primary = primaryDevice(me, platformOverride);
  if (primary) {
    return new Set(primary.installed ?? []);
  }
  return allInstalledIds(me);
}

export function devicesWithPackage(
  me: Pick<Me, "app" | "devices"> | undefined,
  packageId: string,
): ConnectedDevice[] {
  if (me?.devices && me.devices.length > 0) {
    return me.devices.filter((d) => (d.installed ?? []).includes(packageId));
  }
  if (me?.app && (me.app.installed ?? []).includes(packageId)) {
    return [{ ...me.app, device: me.app.os ?? "This computer" }];
  }
  return [];
}

export function downloadPath(
  release: DownloadsManifest["release"],
  platform: "windows" | "linux",
): string | undefined {
  // A legacy manifest can still point to a desktop installer.
  if (platform === "windows" && !isHelper(release?.version)) return undefined;
  const file = release?.platforms?.find((item) => item.id === platform)?.file;
  if (file) return `/downloads/${file}`;
  return release?.[platform]?.url;
}

// ---------------------------------------------------------------------------
// Pending target storage (session-scoped so tab reload retains setup intent)
// ---------------------------------------------------------------------------

const PENDING_TARGET_KEY = "ap.pendingTarget";

function savePendingTarget(target: PendingTarget | null): void {
  if (typeof window === "undefined") return;
  try {
    if (target) {
      window.sessionStorage.setItem(PENDING_TARGET_KEY, JSON.stringify(target));
    } else {
      window.sessionStorage.removeItem(PENDING_TARGET_KEY);
    }
  } catch {
    // Ignore storage quota / disabled sessionStorage.
  }
}

export function readPendingTarget(): PendingTarget | null {
  if (typeof window === "undefined") return null;
  try {
    const raw = window.sessionStorage.getItem(PENDING_TARGET_KEY);
    if (!raw) return null;
    const parsed = JSON.parse(raw) as Partial<PendingTarget>;
    if (
      typeof parsed.id === "string" &&
      typeof parsed.name === "string" &&
      (parsed.kind === "package" || parsed.kind === "bundle")
    ) {
      return {
        id: parsed.id,
        name: parsed.name,
        kind: parsed.kind,
        memberIds: Array.isArray(parsed.memberIds) ? parsed.memberIds : undefined,
        memberNames: parsed.memberNames,
      };
    }
    return null;
  } catch {
    return null;
  }
}

// ---------------------------------------------------------------------------
// Module-level external store for install/uninstall handoff tracking.
// Lives above conditional button/page swaps so completion toasts ALWAYS fire
// even after InstallAction / UninstallAction unmounts.
// ---------------------------------------------------------------------------

export const INSTALL_POLL_MS = 2000;
export const INSTALL_TIMEOUT_MS = 18000;

type Listener = () => void;

let actionEntries: ReadonlyMap<string, TrackedAction> = new Map();
const actionTimers = new Map<string, ReturnType<typeof setTimeout>>();
const actionListeners = new Set<Listener>();

function emitActionsChange(): void {
  for (const listener of actionListeners) {
    listener();
  }
}

function dismissToast(toastId: string | null): void {
  if (!toastId) return;
  try {
    toast.close(toastId);
  } catch {
    // Ignore if toast manager already closed it or mock omits close.
  }
}

export function trackedActionKey(
  action: TrackedActionKind,
  targetId: string,
  device?: string | null,
): string {
  return `${action}:${targetId}:${device ?? ""}`;
}

export function subscribeTrackedActions(listener: Listener): () => void {
  actionListeners.add(listener);
  return () => {
    actionListeners.delete(listener);
  };
}

export function getTrackedActionsSnapshot(): ReadonlyMap<string, TrackedAction> {
  return actionEntries;
}

export function findTrackedAction(
  snapshot: ReadonlyMap<string, TrackedAction>,
  action: TrackedActionKind,
  targetId: string,
  device?: string | null,
): TrackedAction | undefined {
  return snapshot.get(trackedActionKey(action, targetId, device));
}

export function isTrackedActionComplete(
  entry: Pick<TrackedAction, "action" | "device" | "trackedIds">,
  me: Pick<Me, "app" | "devices"> | undefined,
): boolean {
  if (!me || entry.trackedIds.length === 0) return false;
  const device =
    entry.device && me.devices
      ? me.devices.find((d) => d.device === entry.device)
      : primaryDevice(me);
  // A missing heartbeat is not evidence that a removal succeeded.
  if (!device || (entry.device && device.device !== entry.device)) return false;
  const installed = new Set(device.installed ?? []);
  if (entry.action === "install") {
    return entry.trackedIds.every((id) => installed.has(id));
  }
  return entry.trackedIds.every((id) => !installed.has(id));
}

export function startTrackedAction(input: {
  readonly action: TrackedActionKind;
  readonly targetId: string;
  readonly targetKind: TargetKind;
  readonly name: string;
  readonly device?: string | null | undefined;
  readonly trackedIds: readonly string[];
  readonly memberNames?: Readonly<Record<string, string>> | undefined;
  readonly showOpeningToast?: boolean | undefined;
  readonly timeoutMs?: number | undefined;
}): boolean {
  if (input.trackedIds.length === 0) return false;
  const key = trackedActionKey(input.action, input.targetId, input.device);
  const existing = actionEntries.get(key);
  if (existing?.phase === "waiting") {
    return false;
  }

  const oldTimer = actionTimers.get(key);
  if (oldTimer !== undefined) {
    clearTimeout(oldTimer);
    actionTimers.delete(key);
  }
  if (existing?.openingToastId) {
    dismissToast(existing.openingToastId);
  }

  let openingToastId: string | null = null;
  if (input.showOpeningToast !== false) {
    openingToastId = toast.add({
      title: `Opening Agent Plugins for ${input.name}`,
      description:
        input.action === "uninstall"
          ? "Confirm the removal in the tab that opens."
          : "Confirm the installation in the tab that opens.",
    });
  }

  const startedAt = Date.now();
  const nextEntry: TrackedAction = {
    key,
    action: input.action,
    targetId: input.targetId,
    targetKind: input.targetKind,
    name: input.name,
    device: input.device ?? null,
    trackedIds: [...input.trackedIds],
    memberNames: input.memberNames,
    phase: "waiting",
    startedAt,
    openingToastId,
  };

  const nextMap = new Map(actionEntries);
  nextMap.set(key, nextEntry);
  actionEntries = nextMap;

  const timer = setTimeout(() => {
    actionTimers.delete(key);
    const current = actionEntries.get(key);
    if (!current || current.phase !== "waiting" || current.startedAt !== startedAt) {
      return;
    }
    dismissToast(current.openingToastId);
    const updated = new Map(actionEntries);
    updated.set(key, { ...current, phase: "timeout", openingToastId: null });
    actionEntries = updated;
    toast.add({
      title:
        current.action === "uninstall"
          ? `No removal confirmation received for ${current.name}`
          : `No confirmation received for ${current.name}`,
      description:
        "Make sure the Agent Plugins confirmation tab opened. If not, open setup or download the latest helper.",
      type: "warning",
    });
    emitActionsChange();
  }, input.timeoutMs ?? INSTALL_TIMEOUT_MS);
  actionTimers.set(key, timer);

  emitActionsChange();
  return true;
}

export function clearTrackedAction(key: string): void {
  const existing = actionEntries.get(key);
  const timer = actionTimers.get(key);
  if (timer !== undefined) {
    clearTimeout(timer);
    actionTimers.delete(key);
  }
  if (!existing) return;
  dismissToast(existing.openingToastId);
  const nextMap = new Map(actionEntries);
  nextMap.delete(key);
  actionEntries = nextMap;
  emitActionsChange();
}

export function reconcileTrackedActions(me: Pick<Me, "app" | "devices"> | undefined): void {
  if (!me || actionEntries.size === 0) return;
  const completed: TrackedAction[] = [];
  for (const entry of actionEntries.values()) {
    if (isTrackedActionComplete(entry, me)) {
      completed.push(entry);
    }
  }
  if (completed.length === 0) return;

  const nextMap = new Map(actionEntries);
  for (const entry of completed) {
    const timer = actionTimers.get(entry.key);
    if (timer !== undefined) {
      clearTimeout(timer);
      actionTimers.delete(entry.key);
    }
    dismissToast(entry.openingToastId);
    nextMap.delete(entry.key);
    if (entry.action === "install") {
      const pending = readPendingTarget();
      if (pending?.id === entry.targetId) {
        savePendingTarget(null);
      }
      toast.add({
        title: `Installed ${entry.name}`,
        type: "success",
      });
    } else {
      toast.add({
        title: `Uninstalled ${entry.name}`,
        type: "success",
      });
    }
  }
  actionEntries = nextMap;
  emitActionsChange();
}

export function resetActionTrackerForTests(): void {
  for (const timer of actionTimers.values()) {
    clearTimeout(timer);
  }
  actionTimers.clear();
  actionEntries = new Map();
  savePendingTarget(null);
  emitActionsChange();
}

function useTrackedAction(
  action: TrackedActionKind,
  targetId: string | undefined,
  device?: string | null,
): TrackedAction | undefined {
  const snapshot = useSyncExternalStore(
    subscribeTrackedActions,
    getTrackedActionsSnapshot,
    getTrackedActionsSnapshot,
  );
  if (!targetId) return undefined;
  return findTrackedAction(snapshot, action, targetId, device);
}

/**
 * Mounted once in Shell so polling, focus/visibility reconciliation, and
 * completion toasts survive conditional unmounts of InstallAction/UninstallAction.
 */
export function ActionTrackerObserver(): null {
  const me = useMe();
  const snapshot = useSyncExternalStore(
    subscribeTrackedActions,
    getTrackedActionsSnapshot,
    getTrackedActionsSnapshot,
  );

  const hasWaiting = [...snapshot.values()].some((e) => e.phase === "waiting");
  const hasActive = snapshot.size > 0;

  useEffect(() => {
    reconcileTrackedActions(me.data);
  }, [me.data, snapshot.size]);

  useEffect(() => {
    if (!hasWaiting) return undefined;
    const poll = window.setInterval(() => {
      void me.refetch();
    }, INSTALL_POLL_MS);
    return () => window.clearInterval(poll);
  }, [hasWaiting, me]);

  useEffect(() => {
    if (!hasActive) return undefined;
    const reconcileOnReturn = () => {
      if (document.visibilityState === "hidden") return;
      void me.refetch();
    };
    window.addEventListener("focus", reconcileOnReturn);
    document.addEventListener("visibilitychange", reconcileOnReturn);
    return () => {
      window.removeEventListener("focus", reconcileOnReturn);
      document.removeEventListener("visibilitychange", reconcileOnReturn);
    };
  }, [hasActive, me]);

  return null;
}

// ---------------------------------------------------------------------------
// Setup Guide & Dialog
// ---------------------------------------------------------------------------

type Platform = "windows" | "linux";

export function SetupGuide({
  upgrade = false,
  installId,
  installName,
  kind = "package",
}: {
  readonly upgrade?: boolean;
  readonly installId?: string | undefined;
  readonly installName?: string | undefined;
  readonly kind?: TargetKind | undefined;
}): ReactElement {
  const manifest = useDownloadsManifest();
  const [platform, setPlatform] = useState<Platform>(() =>
    !upgrade &&
    typeof navigator !== "undefined" &&
    /linux/i.test(navigator.userAgent) &&
    !/android/i.test(navigator.userAgent)
      ? "linux"
      : "windows",
  );
  const windows = platform === "windows";
  const href =
    downloadPath(manifest.data?.release ?? null, platform) ??
    (windows
      ? "/downloads/windows-x64/agent-plugins.exe"
      : "/downloads/linux-x64/agent-plugins.tar.gz");
  const available = useQuery({
    queryKey: ["download-available", href],
    enabled: !manifest.isLoading,
    queryFn: async () => {
      const response = await fetch(href, { method: "HEAD" });
      return response.ok && !response.headers.get("content-type")?.includes("text/html");
    },
    retry: false,
  });
  const system = windows ? "Windows" : "Linux";
  const targetLabel = installName ?? installId;
  return (
    <div className="space-y-5 text-sm">
      <p className="text-muted-foreground">
        {upgrade
          ? "You can now manage plugins in your browser. The update replaces the desktop app and keeps your installed skills."
          : "Agent Plugins connects this site to your AI apps. Set it up once per computer. If you have the old desktop app, setup will help you update it."}
      </p>
      {installId && (
        <p className="rounded-lg border border-primary/25 bg-primary/5 px-3.5 py-2.5 text-sm">
          After connecting your apps, return to this tab to install{" "}
          <strong className="font-semibold">{targetLabel}</strong>.
        </p>
      )}
      <div className="flex flex-wrap items-center gap-3">
        {manifest.isLoading || available.isLoading ? (
          <Skeleton className="h-10 w-48" />
        ) : available.data ? (
          <ButtonLink
            size="lg"
            render={<a href={href} download={windows ? "Agent-Plugins-Setup.exe" : true} />}
          >
            <DownloadIcon data-icon="inline-start" aria-hidden="true" />
            {upgrade && windows ? "Download update for Windows" : `Download for ${system}`}
          </ButtonLink>
        ) : (
          <p role="status" className="text-sm text-muted-foreground">
            The {system} download is unavailable. Please try again later.
          </p>
        )}
        <Button variant="ghost" onClick={() => setPlatform(windows ? "linux" : "windows")}>
          Switch to {windows ? "Linux" : "Windows"}
        </Button>
      </div>
      {available.data && (
        <ol className="list-decimal space-y-3 pl-5">
          <li className="pl-1">
            {windows
              ? "Double-click the downloaded app to open setup in your browser."
              : "Extract the archive and double-click agent-plugins. If needed, allow the file to run in its Properties."}
          </li>
          <li className="pl-1">
            {upgrade && windows
              ? "Follow the prompts to replace the desktop app. If it’s running, choose Quit Agent Plugins from its tray icon."
              : "Choose your AI apps and confirm setup."}
          </li>
          <li className="pl-1">
            {installId
              ? `Return to this tab to review and install ${targetLabel}, then restart your AI apps.`
              : "Restart your AI apps and return here to check your connection."}
          </li>
        </ol>
      )}
      {!upgrade && (
        <div className="flex flex-wrap items-center gap-3 border-t pt-4">
          Already set up on this computer?
          <ButtonLink variant="outline" render={<a href={setupDeepLink(installId, kind)} />}>
            Open setup
          </ButtonLink>
        </div>
      )}
    </div>
  );
}

export function HowItWorks(): ReactElement {
  return (
    <Dialog>
      <DialogTrigger className="cursor-pointer text-sm font-medium text-primary hover:underline">
        How it works
      </DialogTrigger>
      <DialogContent className="sm:max-w-lg">
        <DialogHeader>
          <DialogTitle>What can plugins do?</DialogTitle>
          <DialogDescription>
            Plugins give the AI assistant you already use at work new ways to help.
          </DialogDescription>
        </DialogHeader>
        <div className="space-y-4 text-sm leading-relaxed">
          <p>
            <strong>Skills</strong> teach your assistant a process, like reviewing a change against
            your team’s checklist.
          </p>
          <p>
            <strong>MCP servers</strong> connect your assistant to tools. For example, a Jira
            connection can help it find tickets and summarize a sprint.
          </p>
          <p>
            Choose a plugin and select <strong>Install</strong>. The first time, you’ll choose which
            AI apps to connect. Review the details and confirm the installation on your computer.
          </p>
          <p>
            Restart your AI app and ask for what you need in a new chat. For example, “What’s
            blocking our sprint in Jira?”
          </p>
        </div>
      </DialogContent>
    </Dialog>
  );
}

function RecoveryCallout({
  action,
  id,
  name,
  kind,
  missingNames,
  trackerKey,
  showDownload = true,
  onRefresh,
  onTryAgain,
}: {
  readonly action: TrackedActionKind;
  readonly id: string;
  readonly name: string;
  readonly kind: TargetKind;
  readonly missingNames?: readonly string[] | undefined;
  readonly trackerKey: string;
  readonly showDownload?: boolean | undefined;
  readonly onRefresh: () => void;
  readonly onTryAgain?: (() => void) | undefined;
}): ReactElement {
  return (
    <div
      role="alert"
      className="space-y-2 rounded-lg border border-warning/40 bg-warning/10 p-3 text-left text-sm"
    >
      <p className="font-medium">
        {action === "uninstall"
          ? `No removal confirmation received for ${name}.`
          : `No confirmation received for ${name}.`}
      </p>
      {missingNames && missingNames.length > 0 && (
        <p className="text-muted-foreground">
          Still waiting on:{" "}
          <span className="font-medium text-foreground">{missingNames.join(", ")}</span>.
        </p>
      )}
      <p className="text-muted-foreground">
        If the confirmation tab didn’t open, make sure the helper is set up on this computer and try
        again.
      </p>
      <div className="flex flex-wrap gap-2 pt-1">
        <ButtonLink
          size="sm"
          variant="outline"
          render={<a href={setupDeepLink(action === "install" ? id : undefined, kind)} />}
        >
          Open setup
        </ButtonLink>
        {showDownload && (
          <SetupDialog
            trigger={
              <Button size="sm" variant="outline">
                Download helper
              </Button>
            }
          />
        )}
        <Button size="sm" variant="ghost" onClick={onRefresh}>
          Refresh status
        </Button>
        <Button
          size="sm"
          variant="ghost"
          onClick={() => {
            clearTrackedAction(trackerKey);
            onTryAgain?.();
          }}
        >
          Try again
        </Button>
      </div>
    </div>
  );
}

export function SetupDialog({
  trigger,
  initiallyOpen = false,
  onOpenChange,
  id,
  name,
  kind = "package",
  memberIds,
  memberNames,
}: {
  readonly trigger: ReactElement;
  readonly initiallyOpen?: boolean;
  readonly onOpenChange?: (open: boolean) => void;
  readonly id?: string | undefined;
  readonly name?: string | undefined;
  readonly kind?: TargetKind | undefined;
  readonly memberIds?: readonly string[] | undefined;
  readonly memberNames?: Readonly<Record<string, string>> | undefined;
}): ReactElement {
  const [open, setOpen] = useState(initiallyOpen);
  const [checked, setChecked] = useState(false);
  const me = useMe();
  const ready = hasApps(me.data);
  const upgrade = needsUpgrade(me.data);
  const primary = primaryDevice(me.data);
  const installedSet = installedOnPrimaryDevice(me.data);

  const trackedIds =
    id && kind === "bundle"
      ? (memberIds ?? []).filter((mid) => !installedSet.has(mid))
      : id && !installedSet.has(id)
        ? [id]
        : [];
  const allInstalled = Boolean(
    id &&
    (kind === "bundle"
      ? (memberIds?.length ?? 0) > 0 && trackedIds.length === 0
      : installedSet.has(id)),
  );
  const activeEntry = useTrackedAction("install", id, primary?.device);
  const waiting = activeEntry?.phase === "waiting";
  const timedOut = activeEntry?.phase === "timeout";

  useEffect(() => {
    if (!open || ready) return undefined;
    const poll = window.setInterval(() => {
      void me.refetch();
    }, INSTALL_POLL_MS);
    const onFocus = () => {
      if (document.visibilityState !== "hidden") {
        void me.refetch();
      }
    };
    window.addEventListener("focus", onFocus);
    document.addEventListener("visibilitychange", onFocus);
    return () => {
      window.clearInterval(poll);
      window.removeEventListener("focus", onFocus);
      document.removeEventListener("visibilitychange", onFocus);
    };
  }, [open, ready, me]);

  useEffect(() => {
    if (open && allInstalled && id) {
      savePendingTarget(null);
      setOpen(false);
      onOpenChange?.(false);
    }
  }, [open, allInstalled, id, onOpenChange]);

  const missingNames =
    timedOut && activeEntry && kind === "bundle"
      ? activeEntry.trackedIds
          .filter((mid) => !installedSet.has(mid))
          .map((mid) => memberNames?.[mid] ?? mid)
      : undefined;

  const confirmedCount =
    waiting && activeEntry
      ? activeEntry.trackedIds.filter((mid) => installedSet.has(mid)).length
      : 0;
  const totalTracked = activeEntry?.trackedIds.length ?? trackedIds.length;

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        setOpen(next);
        onOpenChange?.(next);
        if (next && id && name) {
          savePendingTarget({ id, name, kind, memberIds, memberNames });
        } else if (!next) {
          if (id) savePendingTarget(null);
          setChecked(false);
        }
      }}
    >
      <DialogTrigger render={trigger} />
      <DialogContent className="sm:max-w-xl">
        <DialogHeader>
          <DialogTitle>
            {ready && id
              ? `Review and install ${name ?? id}`
              : upgrade
                ? "Update Agent Plugins"
                : "Set up Agent Plugins"}
          </DialogTitle>
          <DialogDescription>
            {upgrade
              ? id
                ? `Update to install ${name}.`
                : "Your account last connected with the desktop app."
              : id
                ? ready
                  ? `Your AI apps are connected. Confirm installation of ${name}.`
                  : `Step 1: Connect your AI apps, then review and install ${name}.`
                : "Connect your AI apps on this computer."}
          </DialogDescription>
        </DialogHeader>

        {id && !upgrade && (
          <ol className="flex flex-wrap items-center gap-3 rounded-lg bg-muted/50 px-3.5 py-2 text-xs font-medium">
            <li
              className={`flex items-center gap-1.5 ${ready ? "text-success" : "text-foreground"}`}
            >
              {ready ? (
                <CheckIcon className="size-3.5" aria-hidden="true" />
              ) : (
                <span className="inline-grid size-4 place-items-center rounded-full bg-primary text-[11px] text-primary-foreground">
                  1
                </span>
              )}
              Step 1: Connect your AI apps
            </li>
            <span aria-hidden="true" className="text-muted-foreground">
              →
            </span>
            <li
              className={`flex items-center gap-1.5 ${ready ? "text-foreground" : "text-muted-foreground"}`}
            >
              <span
                className={`inline-grid size-4 place-items-center rounded-full text-[11px] ${
                  ready ? "bg-primary text-primary-foreground" : "bg-muted-foreground/20"
                }`}
              >
                2
              </span>
              Step 2: Review and confirm installation
            </li>
          </ol>
        )}

        {ready && id ? (
          <div className="space-y-3">
            <ButtonLink
              render={
                <a
                  href={`agent-plugins://install/${id}`}
                  aria-disabled={waiting || undefined}
                  onClick={(event) => {
                    if (waiting) {
                      event.preventDefault();
                      return;
                    }
                    startTrackedAction({
                      action: "install",
                      targetId: id,
                      targetKind: kind,
                      name: name ?? id,
                      device: primary?.device,
                      trackedIds: trackedIds.length > 0 ? trackedIds : [id],
                      memberNames,
                      showOpeningToast: true,
                    });
                  }}
                />
              }
            >
              {waiting
                ? kind === "bundle" && totalTracked > 1
                  ? `Installing… ${String(confirmedCount)} of ${String(totalTracked)} confirmed`
                  : "Waiting for confirmation…"
                : `Review & install ${name ?? id}`}
            </ButtonLink>
            {waiting && (
              <p role="status" className="text-sm text-muted-foreground">
                Confirm the installation in the Agent Plugins browser tab that opens. This page will
                update automatically.
              </p>
            )}
            {timedOut && activeEntry && (
              <RecoveryCallout
                action="install"
                id={id}
                name={name ?? id}
                kind={kind}
                missingNames={missingNames}
                trackerKey={activeEntry.key}
                showDownload={false}
                onRefresh={() => void me.refetch()}
              />
            )}
          </div>
        ) : (
          <SetupGuide upgrade={upgrade} installId={id} installName={name} kind={kind} />
        )}
        {(!ready || (!checked && !id)) && (
          <Button
            variant="ghost"
            disabled={me.isFetching}
            onClick={() => void me.refetch().then(() => setChecked(true))}
          >
            {me.isFetching ? "Checking…" : "Check connection"}
          </Button>
        )}
        {checked && !ready && !me.isError && (
          <p role="status">Finish setup on this computer and check again.</p>
        )}
        {me.isError && <p role="alert">Couldn’t check your setup. Try again in a moment.</p>}
        {ready && !id && (
          <Link to="/installed" className="text-primary underline">
            View my setup
          </Link>
        )}
      </DialogContent>
    </Dialog>
  );
}

export function SetupBanner(): ReactElement | null {
  const me = useMe();
  if (me.isLoading || hasApps(me.data)) return null;
  const upgrade = needsUpgrade(me.data);
  return (
    <div className="mb-6 flex flex-wrap items-center justify-between gap-4 rounded-[12px] border border-edge bg-card px-6 py-4">
      <div className="space-y-1">
        <p className="font-semibold">
          {upgrade ? "An update is available" : "Use plugins in your AI app"}
        </p>
        <p className="text-sm text-muted-foreground">
          {me.isError
            ? "We couldn’t check your setup."
            : upgrade
              ? "Replace the desktop app to manage plugins here. Your installed skills will stay in place."
              : me.data?.app
                ? "Choose an AI app to finish setup."
                : "Browse first, then connect Copilot, Cursor, or another app when you’re ready to install."}
        </p>
      </div>
      {me.isError ? (
        <Button onClick={() => void me.refetch()}>Try again</Button>
      ) : (
        <SetupDialog
          trigger={
            <Button>
              <DownloadIcon aria-hidden="true" data-icon="inline-start" />
              {upgrade ? "Update Agent Plugins" : me.data?.app ? "Finish setup" : "Connect my apps"}
            </Button>
          }
        />
      )}
    </div>
  );
}

export function InstallAction({
  id,
  name,
  label: buttonText = "Install",
  kind = "package",
  memberIds,
  memberNames,
}: {
  readonly id: string;
  readonly name: string;
  readonly label?: string | undefined;
  readonly kind?: TargetKind | undefined;
  readonly memberIds?: readonly string[] | undefined;
  readonly memberNames?: Readonly<Record<string, string>> | undefined;
}): ReactElement {
  const me = useMe();
  const primary = primaryDevice(me.data);
  const installedSet = installedOnPrimaryDevice(me.data);
  const activeEntry = useTrackedAction("install", id, primary?.device);
  const waiting = activeEntry?.phase === "waiting";
  const timedOut = activeEntry?.phase === "timeout";

  // Keep the initiating dialog mounted across the first successful heartbeat.
  // After a reload only resume a currently visible target, with its live members.
  const [setupOpen, setSetupOpen] = useState(() => {
    const pending = readPendingTarget();
    return pending?.id === id && pending.kind === kind;
  });

  const visibleIds = kind === "bundle" ? (memberIds ?? []) : [id];
  const missingIds = visibleIds.filter((mid) => !installedSet.has(mid));

  // Guard empty bundle sets so we never launch an unfulfillable deep link.
  if (kind === "bundle" && visibleIds.length === 0) {
    return (
      <button
        type="button"
        disabled
        className="inline-flex h-[35px] cursor-not-allowed items-center gap-1.5 rounded-[8px] bg-muted px-3.5 text-sm font-medium text-muted-foreground"
      >
        No accessible plugins
      </button>
    );
  }

  // If every visible bundle member is already installed on this device, show Installed directly.
  if (kind === "bundle" && missingIds.length === 0 && !waiting) {
    return (
      <span className="inline-flex h-[35px] items-center gap-1.5 text-sm font-medium text-success">
        <CheckIcon className="size-4" aria-hidden="true" />
        Installed
      </span>
    );
  }

  const effectiveButtonText =
    kind === "bundle" && missingIds.length < visibleIds.length
      ? `Install remaining (${String(missingIds.length)})`
      : buttonText;

  const confirmedCount =
    waiting && activeEntry
      ? activeEntry.trackedIds.filter((mid) => installedSet.has(mid)).length
      : 0;
  const totalTracked = activeEntry?.trackedIds.length ?? missingIds.length;

  const waitingText =
    kind === "bundle" && totalTracked > 1
      ? `Installing… ${String(confirmedCount)} of ${String(totalTracked)} confirmed`
      : "Waiting…";

  const style = `inline-flex h-[35px] items-center gap-1.5 rounded-[8px] bg-primary/8 px-3.5 text-sm font-semibold text-primary hover:bg-primary/15 dark:bg-primary/15 dark:hover:bg-primary/25 ${
    waiting ? "cursor-wait opacity-80" : "cursor-pointer"
  }`;

  const label = (
    <>
      <PlusIcon aria-hidden="true" className="size-[16px]" />
      {waiting ? waitingText : effectiveButtonText}
    </>
  );

  const missingNames =
    timedOut && activeEntry && kind === "bundle"
      ? activeEntry.trackedIds
          .filter((mid) => !installedSet.has(mid))
          .map((mid) => memberNames?.[mid] ?? mid)
      : undefined;

  if (setupOpen || !hasApps(me.data)) {
    return (
      <SetupDialog
        initiallyOpen={setupOpen}
        onOpenChange={setSetupOpen}
        id={id}
        name={name}
        kind={kind}
        memberIds={kind === "bundle" ? visibleIds : undefined}
        memberNames={memberNames}
        trigger={
          <button type="button" className={style} aria-label={`Install ${name}`}>
            {label}
          </button>
        }
      />
    );
  }

  return (
    <div className="flex flex-col items-end gap-2">
      <a
        href={`agent-plugins://install/${id}`}
        className={style}
        aria-label={`Install ${name}`}
        aria-disabled={waiting || undefined}
        onClick={(event) => {
          if (waiting) {
            event.preventDefault();
            return;
          }
          startTrackedAction({
            action: "install",
            targetId: id,
            targetKind: kind,
            name,
            device: primary?.device,
            trackedIds: missingIds.length > 0 ? missingIds : visibleIds,
            memberNames,
            showOpeningToast: true,
          });
        }}
      >
        {label}
      </a>
      {timedOut && activeEntry && (
        <RecoveryCallout
          action="install"
          id={id}
          name={name}
          kind={kind}
          missingNames={missingNames}
          trackerKey={activeEntry.key}
          onRefresh={() => void me.refetch()}
        />
      )}
    </div>
  );
}

export function UninstallAction({
  id,
  name,
  device,
}: {
  readonly id: string;
  readonly name: string;
  readonly device?: string | null | undefined;
}): ReactElement {
  const me = useMe();
  const effectiveDevice = device === undefined ? primaryDevice(me.data)?.device : device;
  const activeEntry = useTrackedAction("uninstall", id, effectiveDevice);
  const waiting = activeEntry?.phase === "waiting";
  const timedOut = activeEntry?.phase === "timeout";

  return (
    <div className="flex flex-col items-end gap-2">
      <ButtonLink
        variant="outline"
        render={
          <a
            href={`agent-plugins://uninstall/${id}`}
            aria-label={`Uninstall ${name}`}
            aria-disabled={waiting || undefined}
            className={waiting ? "cursor-wait opacity-80" : undefined}
            onClick={(event) => {
              if (waiting) {
                event.preventDefault();
                return;
              }
              startTrackedAction({
                action: "uninstall",
                targetId: id,
                targetKind: "package",
                name,
                device: effectiveDevice,
                trackedIds: [id],
                showOpeningToast: true,
              });
            }}
          />
        }
      >
        {waiting ? "Removing…" : "Uninstall"}
      </ButtonLink>
      {timedOut && activeEntry && (
        <RecoveryCallout
          action="uninstall"
          id={id}
          name={name}
          kind="package"
          trackerKey={activeEntry.key}
          showDownload={false}
          onRefresh={() => void me.refetch()}
        />
      )}
    </div>
  );
}
