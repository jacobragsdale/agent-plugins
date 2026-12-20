import { connectedAgents, agentList, connectionTitle } from "#agent-choices.ts";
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
  SparklesIcon,
  readPreferences,
  themeChangeEvent,
  toast,
} from "@basis/ui";
import { useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { useEffect, useState, useSyncExternalStore } from "react";
import type { ReactElement } from "react";

import { useDownloadsManifest, useMe } from "#api/client.ts";
import type { ConnectedDevice, DownloadsManifest, Me } from "#api/client.ts";

import { useReview, useSetupProgress } from "./device-review.tsx";
import { RefreshButton } from "./feedback.tsx";
import { PlugIcon } from "./package-card.tsx";

type TargetKind = "package" | "bundle";
type TrackedActionKind = "install" | "uninstall";
type TrackedActionPhase = "waiting" | "timeout";

interface PendingTarget {
  readonly id: string;
  readonly kind: TargetKind;
}

interface TrackedAction {
  readonly key: string;
  readonly action: TrackedActionKind;
  readonly targetId: string;
  readonly name: string;
  readonly device: string | null;
  readonly trackedIds: readonly string[];
  readonly phase: TrackedActionPhase;
  readonly startedAt: number;
  readonly openingToastId: string | null;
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

function formatEnvironmentName(env?: string | null): string | null {
  if (!env) return null;
  return ENVIRONMENT_LABELS[env.toLowerCase()] ?? env;
}

export function deviceDisplayLabel(
  device: Pick<ConnectedDevice, "device" | "environment">,
): string {
  return formatEnvironmentName(device.environment) ?? device.device;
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
    const connectedPool = pool.filter((d) => Boolean(d.agents?.length));
    const activePool = connectedPool.length > 0 ? connectedPool : pool;
    const hint = platformOverride === undefined ? browserPlatformHint() : platformOverride;
    if (hint) {
      const matched = activePool.find((d) => deviceMatchesPlatform(d, hint));
      if (matched) return matched;
    }
    return activePool[0] ?? null;
  }
  if (me?.app) {
    return { ...me.app, device: me.app.os ?? "This computer" };
  }
  return null;
}

export function appNames(
  device?: ConnectedDevice | null,
  type: "conjunction" | "disjunction" = "disjunction",
): string {
  return agentList(connectedAgents(device), type);
}

export function openingHelper(): void {
  toast.add({
    title: "Opening Agent Plugins",
    description:
      "Allow your browser to open the helper. If nothing appears, check your setup on this computer.",
  });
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
      (parsed.kind === "package" || parsed.kind === "bundle")
    ) {
      return { id: parsed.id, kind: parsed.kind };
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

const INSTALL_POLL_MS = 2000;
const INSTALL_TIMEOUT_MS = 18000;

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

function trackedActionKey(
  action: TrackedActionKind,
  targetId: string,
  device?: string | null,
): string {
  return `${action}:${targetId}:${device ?? ""}`;
}

function subscribeTrackedActions(listener: Listener): () => void {
  actionListeners.add(listener);
  return () => {
    actionListeners.delete(listener);
  };
}

export function getTrackedActionsSnapshot(): ReadonlyMap<string, TrackedAction> {
  return actionEntries;
}

function findTrackedAction(
  snapshot: ReadonlyMap<string, TrackedAction>,
  action: TrackedActionKind,
  targetId: string,
  device?: string | null,
): TrackedAction | undefined {
  return snapshot.get(trackedActionKey(action, targetId, device));
}

function isTrackedActionComplete(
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
          ? "Confirm removal in Agent Plugins. This page updates automatically."
          : "Review the installation in Agent Plugins. This page updates automatically.",
    });
  }

  const startedAt = Date.now();
  const nextEntry: TrackedAction = {
    key,
    action: input.action,
    targetId: input.targetId,
    name: input.name,
    device: input.device ?? null,
    trackedIds: [...input.trackedIds],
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
      description: "Still waiting for the helper. Finish your review or check your setup.",
      type: "warning",
    });
    emitActionsChange();
  }, input.timeoutMs ?? INSTALL_TIMEOUT_MS);
  actionTimers.set(key, timer);

  emitActionsChange();
  return true;
}

function clearTrackedAction(key: string): void {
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
        description: `Ready in ${appNames(me.devices?.find((d) => d.device === entry.device) ?? primaryDevice(me)) || "your connected agent"}.`,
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
  const { refetch } = me;

  useEffect(() => {
    if (hasActive) reconcileTrackedActions(me.data);
  }, [me.data, hasActive]);

  useEffect(() => {
    if (!hasActive) return undefined;
    const poll = window.setInterval(
      () => {
        if (
          !hasWaiting &&
          [...snapshot.values()].every((entry) => Date.now() - entry.startedAt > 120000)
        ) {
          window.clearInterval(poll);
          return;
        }
        if (document.visibilityState !== "hidden") void refetch({ cancelRefetch: false });
      },
      hasWaiting ? INSTALL_POLL_MS : 10000,
    );
    return () => window.clearInterval(poll);
  }, [hasActive, hasWaiting, refetch, snapshot]);

  useEffect(() => {
    if (!hasActive) return undefined;
    const reconcileOnReturn = () => {
      if (document.visibilityState === "hidden") return;
      void refetch({ cancelRefetch: false });
    };
    window.addEventListener("focus", reconcileOnReturn);
    document.addEventListener("visibilitychange", reconcileOnReturn);
    return () => {
      window.removeEventListener("focus", reconcileOnReturn);
      document.removeEventListener("visibilitychange", reconcileOnReturn);
    };
  }, [hasActive, refetch]);

  return null;
}

// ---------------------------------------------------------------------------
// Setup Guide & Dialog
// ---------------------------------------------------------------------------

function watchTheme(update: () => void) {
  document.addEventListener(themeChangeEvent, update);
  return () => document.removeEventListener(themeChangeEvent, update);
}

const setupFilename = "Agent-Plugins-Setup.exe";

function setupTheme() {
  return readPreferences().mode;
}

export function SetupGuide({ upgrade = false }: { readonly upgrade?: boolean }): ReactElement {
  const manifest = useDownloadsManifest();
  const theme = useSyncExternalStore(watchTheme, setupTheme);
  const [step, setStep] = useState<"start" | "waiting" | "delayed">("start");
  const href =
    downloadPath(manifest.data?.release ?? null, "windows") ??
    "/downloads/windows-x64/agent-plugins.exe";
  // Edge retains the URL in the file's download information. Keep the same
  // signed file and filename in every theme, and leave legacy external links intact.
  const downloadHref =
    href.startsWith("/downloads/") && theme !== "system"
      ? `${href}${href.includes("?") ? "&" : "?"}theme=${encodeURIComponent(theme)}`
      : href;
  const available = useQuery({
    queryKey: ["download-available", href],
    enabled: !manifest.isLoading,
    queryFn: async () => {
      const response = await fetch(href, { method: "HEAD" });
      return response.ok && !response.headers.get("content-type")?.includes("text/html");
    },
    retry: false,
  });
  useEffect(() => {
    if (step !== "waiting") return undefined;
    const timer = window.setTimeout(() => setStep("delayed"), 45000);
    return () => window.clearTimeout(timer);
  }, [step]);
  // The stable download path works while the versioned manifest is in flight.
  if (available.isError || available.data === false)
    return (
      <div className="flex flex-wrap items-center gap-3 text-sm">
        <p role="alert">The installer is unavailable right now.</p>
        <Button
          variant="outline"
          size="sm"
          disabled={available.isFetching || manifest.isFetching}
          onClick={() => {
            void manifest.refetch().then((res) => {
              const nextHref =
                downloadPath(res.data?.release ?? null, "windows") ??
                "/downloads/windows-x64/agent-plugins.exe";
              if (nextHref === href) return available.refetch();
              return undefined;
            });
          }}
        >
          {available.isFetching || manifest.isFetching ? "Checking…" : "Try again"}
        </Button>
      </div>
    );
  return (
    <div className="space-y-4 text-sm">
      {step === "start" ? (
        <p className="text-muted-foreground">
          {upgrade
            ? "Run the update to keep your existing plugins in place."
            : "Open the installer and connect your AI agent. This page updates automatically."}
        </p>
      ) : (
        <div
          role="status"
          className="space-y-1.5 rounded-xl border border-primary/25 bg-primary/5 p-4"
        >
          <p className="flex items-center gap-2 font-semibold text-foreground">
            <span
              aria-hidden="true"
              className="size-4 shrink-0 animate-spin rounded-full border-2 border-primary border-t-transparent motion-reduce:animate-none"
            />
            {step === "waiting"
              ? "Waiting for Agent Plugins to connect…"
              : "Still waiting for Agent Plugins to connect…"}
          </p>
          <p className="pl-6 text-muted-foreground">
            Open <strong className="font-medium text-foreground">{setupFilename}</strong> from your
            downloads{upgrade ? " to finish updating." : " and sign in with your work account."}
          </p>
        </div>
      )}
      <ButtonLink
        variant={step === "start" ? "default" : "outline"}
        render={
          <a href={downloadHref} onClick={() => setStep("waiting")} download={setupFilename} />
        }
      >
        <DownloadIcon data-icon="inline-start" aria-hidden="true" />
        {step !== "start"
          ? "Download again"
          : upgrade
            ? "Download update"
            : "Download Agent Plugins"}
      </ButtonLink>
    </div>
  );
}

export function HowItWorks({ agents = "" }: { readonly agents?: string }): ReactElement {
  return (
    <Dialog>
      <DialogTrigger className="cursor-pointer text-sm font-medium text-primary hover:underline">
        How it works
      </DialogTrigger>
      <DialogContent className="sm:max-w-lg">
        <DialogHeader>
          <DialogTitle>How plugins work</DialogTitle>
          <DialogDescription>
            Extend {agents || "your AI agent"} with team workflows and tools.
          </DialogDescription>
        </DialogHeader>
        <div className="space-y-4 text-sm">
          <div className="flex items-start gap-3">
            <span
              aria-hidden="true"
              className="grid size-8 shrink-0 place-items-center rounded-lg bg-[#eeedfb] text-[#5752a4] dark:bg-primary/15 dark:text-primary"
            >
              <SparklesIcon className="size-4" />
            </span>
            <div className="space-y-0.5">
              <p className="font-medium text-foreground">Skills</p>
              <p className="text-muted-foreground">
                Repeatable processes like a team review checklist. Run them with their{" "}
                <code className="font-mono text-xs text-foreground">/command</code> in chat.
              </p>
            </div>
          </div>
          <div className="flex items-start gap-3">
            <span
              aria-hidden="true"
              className="grid size-8 shrink-0 place-items-center rounded-lg bg-[#e6f0fa] text-[#295d87] dark:bg-primary/15 dark:text-primary"
            >
              <PlugIcon className="size-4" />
            </span>
            <div className="space-y-0.5">
              <p className="font-medium text-foreground">MCP servers</p>
              <p className="text-muted-foreground">
                Live connections to tools like Jira or your warehouse. Their tools appear
                automatically in chat.
              </p>
            </div>
          </div>
          <div className="flex items-start gap-3">
            <span
              aria-hidden="true"
              className="grid size-8 shrink-0 place-items-center rounded-lg bg-success/10 text-success"
            >
              <svg
                viewBox="0 0 24 24"
                fill="none"
                stroke="currentColor"
                strokeWidth="2"
                strokeLinecap="round"
                strokeLinejoin="round"
                className="size-4"
              >
                <path d="M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z" />
              </svg>
            </span>
            <div className="space-y-0.5">
              <p className="font-medium text-foreground">Ask your agent</p>
              <p className="text-muted-foreground">
                Once connected, ask {agents || "your AI agent"} to find plugins, check what’s
                installed, or troubleshoot a connection—it will link you right back here to install
                in one click.
              </p>
            </div>
          </div>
          <p className="border-t border-border/60 pt-3 text-xs text-muted-foreground">
            {agents
              ? `Pick any plugin to review its changes and install into ${agents}.`
              : "Installing your first plugin will guide you through connecting an AI agent."}
          </p>
        </div>
      </DialogContent>
    </Dialog>
  );
}

function StopWaiting({ entry }: { readonly entry: TrackedAction }): ReactElement {
  return (
    <Button
      type="button"
      size="sm"
      variant="ghost"
      onClick={() => {
        clearTrackedAction(entry.key);
        toast.add({
          title: "Stopped checking",
          description: "If Agent Plugins is open, cancel the change there.",
        });
      }}
    >
      Stop waiting
    </Button>
  );
}

function RecoveryCallout({
  action,
  name,
  missingNames,
  trackerKey,
}: {
  readonly action: TrackedActionKind;
  readonly name: string;
  readonly missingNames?: readonly string[] | undefined;
  readonly trackerKey: string;
}): ReactElement {
  const me = useMe();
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
      <p className="text-xs text-muted-foreground">
        Already confirmed? Refresh status. Nothing opened? Try again and allow the browser prompt.
      </p>
      <div className="flex flex-wrap gap-2 pt-1">
        <RefreshButton
          label="Refresh status"
          success="Status checked"
          checks={{ status: me.refetch }}
        />
        <Button size="sm" variant="ghost" onClick={() => clearTrackedAction(trackerKey)}>
          Dismiss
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

  const me = useMe();
  const ready = hasApps(me.data);
  const connected = connectedAgents(primaryDevice(me.data));
  const upgrade = needsUpgrade(me.data);
  const primary = primaryDevice(me.data);
  const review = useReview(primary);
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

  const { refetch } = me;
  useEffect(() => {
    if (!open || ready) return undefined;
    const onFocus = () => {
      if (document.visibilityState !== "hidden") {
        void refetch({ cancelRefetch: false });
      }
    };
    onFocus();
    const poll = window.setInterval(onFocus, INSTALL_POLL_MS);
    window.addEventListener("focus", onFocus);
    document.addEventListener("visibilitychange", onFocus);
    return () => {
      window.clearInterval(poll);
      window.removeEventListener("focus", onFocus);
      document.removeEventListener("visibilitychange", onFocus);
    };
  }, [open, ready, refetch]);

  useEffect(() => {
    if (!open || !id) return undefined;
    savePendingTarget({ id, kind });
    return () => {
      const pending = readPendingTarget();
      if (pending?.id === id && pending.kind === kind) {
        savePendingTarget(null);
      }
    };
  }, [open, id, kind]);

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
      }}
    >
      <DialogTrigger render={trigger} />
      <DialogContent className="max-h-dvh overflow-y-auto sm:max-w-xl">
        <DialogHeader>
          <DialogTitle>
            {ready
              ? id
                ? `Review and install ${name ?? id}`
                : connectionTitle(connected)
              : upgrade
                ? "Update Agent Plugins"
                : "Connect your AI agents"}
          </DialogTitle>
          <DialogDescription>
            {ready
              ? id
                ? "Review the changes before installing " + (name ?? id) + "."
                : connected.length > 0
                  ? "Browse plugins here, manage your setup in My setup, or ask " +
                    agentList(connected, "disjunction") +
                    " in chat to find plugins or troubleshoot."
                  : "Choose a plugin to install, manage your connection in My setup, or ask your agent in chat to find plugins or troubleshoot."
              : upgrade
                ? "Update Agent Plugins to manage your plugins here."
                : id
                  ? `Set up Agent Plugins once, then return here to install ${name ?? id}.`
                  : "Install Agent Plugins once to add skills and tools to Cursor, GitHub Copilot or another AI agent."}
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
              {ready ? connectionTitle(connected) : "Connect your AI agent"}
            </li>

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
              Review installation
            </li>
          </ol>
        )}

        {ready && id && review ? (
          <Button
            onClick={() => {
              savePendingTarget(null);
              setOpen(false);
              onOpenChange?.(false);
              review({ id, name: name ?? id, kind, action: "install", memberIds, memberNames });
            }}
          >
            Review & install {name ?? id}
          </Button>
        ) : ready && id ? (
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
                : timedOut
                  ? "Try again"
                  : `Review & install ${name ?? id}`}
            </ButtonLink>
            {waiting && (
              <p role="status" className="text-sm text-muted-foreground">
                Confirm the installation in Agent Plugins. This page will update automatically.
              </p>
            )}
            {waiting && activeEntry && <StopWaiting entry={activeEntry} />}
            {timedOut && activeEntry && (
              <RecoveryCallout
                action="install"
                name={name ?? id}
                missingNames={missingNames}
                trackerKey={activeEntry.key}
              />
            )}
          </div>
        ) : (
          !ready && !me.isError && <SetupGuide upgrade={upgrade} />
        )}
        {me.isError && (
          <div className="flex flex-wrap items-center gap-3 text-sm">
            <p role="alert">We couldn’t check your connection.</p>
            <RefreshButton label="Try again" checks={{ connection: me.refetch }} />
          </div>
        )}
        {ready && !id && (
          <Link
            to="/installed"
            onClick={() => {
              setOpen(false);
              onOpenChange?.(false);
            }}
            className="text-primary underline"
          >
            View my setup
          </Link>
        )}
      </DialogContent>
    </Dialog>
  );
}

export function SetupBanner(): ReactElement | null {
  const me = useMe();
  const [open, setOpen] = useState(false);
  const primary = primaryDevice(me.data);
  if (!open && primary?.setup && !connectedAgents(primary).length)
    return (
      <div className="mb-6 flex flex-wrap items-center justify-between gap-4 rounded-xl border border-edge bg-card px-6 py-4">
        <p>No connected AI agents were detected. Scan again in My setup.</p>
        <ButtonLink render={<Link to="/installed" />}>My setup</ButtonLink>
      </div>
    );
  if (me.isLoading || (hasApps(me.data) && !open)) return null;
  const upgrade = needsUpgrade(me.data);
  return (
    <div className="mb-6 flex flex-wrap items-center justify-between gap-4 rounded-[12px] border border-edge bg-card px-6 py-4">
      <div className="space-y-1">
        <p className="font-semibold">
          {upgrade ? "An update is available" : "Bring plugins to your AI agents"}
        </p>
        <p className="text-sm text-muted-foreground">
          {me.isError
            ? "We couldn’t check your setup."
            : upgrade
              ? "Replace the desktop app to manage plugins here. Your installed skills will stay in place."
              : me.data?.app
                ? "Choose the AI agents you want to use with plugins."
                : "Choose where to install skills and tools, including Cursor and GitHub Copilot."}
        </p>
      </div>
      {me.isError && !open ? (
        <RefreshButton checks={{ connection: me.refetch }} label="Try again" />
      ) : (
        <SetupDialog
          onOpenChange={setOpen}
          trigger={<Button>{upgrade ? "Update Agent Plugins" : "Connect my AI agents"}</Button>}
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
  const review = useReview(primary);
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
        {visibleIds.length === 1 ? "Plugin installed" : "All " + visibleIds.length + " installed"}
      </span>
    );
  }

  const effectiveButtonText =
    kind === "bundle"
      ? missingIds.length < visibleIds.length
        ? "Install " + missingIds.length + " remaining"
        : "Install " + missingIds.length + (missingIds.length === 1 ? " plugin" : " plugins")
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
      {waiting ? waitingText : timedOut ? "Try again" : effectiveButtonText}
    </>
  );

  const missingNames =
    timedOut && activeEntry && kind === "bundle"
      ? activeEntry.trackedIds
          .filter((mid) => !installedSet.has(mid))
          .map((mid) => memberNames?.[mid] ?? mid)
      : undefined;

  if (primary?.setup && !connectedAgents(primary).length && !waiting) {
    return (
      <Link className={style} to="/installed">
        Connect an agent
      </Link>
    );
  }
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

  if (review) {
    return (
      <button
        type="button"
        className={style}
        aria-label={`Install ${name}`}
        onClick={() => review({ id, name, kind, action: "install", memberIds, memberNames })}
      >
        {label}
      </button>
    );
  }
  return (
    <div className="flex min-w-0 flex-col items-end gap-2">
      <a
        href={`agent-plugins://install/${id}`}
        className={style}
        aria-label={timedOut ? `Try again to install ${name}` : `Install ${name}`}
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
      {waiting && activeEntry && <StopWaiting entry={activeEntry} />}
      {timedOut && activeEntry && (
        <RecoveryCallout
          action="install"
          name={name}
          missingNames={missingNames}
          trackerKey={activeEntry.key}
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
  const targetDevice =
    device && me.data?.devices
      ? (me.data.devices.find((d) => d.device === device) ?? primaryDevice(me.data))
      : primaryDevice(me.data);
  const effectiveDevice = device === undefined ? targetDevice?.device : device;
  const activeEntry = useTrackedAction("uninstall", id, effectiveDevice);
  const waiting = activeEntry?.phase === "waiting";
  const timedOut = activeEntry?.phase === "timeout";

  const review = useReview(targetDevice);
  const pending = useSetupProgress();
  if (review) {
    return (
      <Button
        variant="outline"
        aria-label={`Uninstall ${name}`}
        disabled={!!pending}
        onClick={() => review({ id, name, kind: "package", action: "uninstall" })}
      >
        Uninstall
      </Button>
    );
  }
  return (
    <div className="flex min-w-0 flex-col items-end gap-2">
      <ButtonLink
        variant="outline"
        render={
          <a
            href={`agent-plugins://uninstall/${id}`}
            aria-label={timedOut ? `Try again to uninstall ${name}` : `Uninstall ${name}`}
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
        {waiting ? "Removing…" : timedOut ? "Try again" : "Uninstall"}
      </ButtonLink>
      {waiting && activeEntry && <StopWaiting entry={activeEntry} />}
      {timedOut && activeEntry && (
        <RecoveryCallout action="uninstall" name={name} trackerKey={activeEntry.key} />
      )}
    </div>
  );
}
