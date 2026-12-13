import { startTransition, useCallback, useDeferredValue, useEffect, useMemo, useRef, useState } from "react";
import type { JSX, ReactNode } from "react";
import { listen } from "@tauri-apps/api/event";
import { confirm, save } from "@tauri-apps/plugin-dialog";
import { openUrl, revealItemInDir } from "@tauri-apps/plugin-opener";
import { AgentSetupNotice } from "./components/AgentSetupNotice";
import { ApprovalDialog } from "./components/ApprovalDialog";
import type { ApprovalEntry, ApprovalRequest, ConnectorSettings } from "./components/ApprovalDialog";
import { AppsDialog } from "./components/AppsDialog";
import type { AppsRequest } from "./components/AppsDialog";
import { BundleCard } from "./components/Bundles";
import type { BundleActions } from "./components/Bundles";
import { CatalogTabs, CatalogToolbar, SortSelect, StatusButton, SyncMeta } from "./components/CatalogToolbar";
import { CatalogView } from "./components/CatalogView";
import type { Paging, PagingHandlers } from "./components/CatalogView";
import { CardExtrasContext } from "./components/ItemCard";
import type { CardExtras } from "./components/ItemCard";
import type { CardHandlers } from "./components/ItemList";
import { ErrorMessage, Notices, OfflineBanner } from "./components/Notice";
import type { InfoNotice } from "./components/Notice";
import { diagnosticsFailure, diagnosticsResult, SystemStatusDialog } from "./components/SystemStatusDialog";
import type { DiagnosticsResult } from "./components/SystemStatusDialog";
import { Badge, Button, Callout, Heading, Spinner, TabsContent, TabsRoot, Text } from "./components/ui";
import {
  DEEP_LINK_EVENT,
  errorResponse,
  explainAfterRetry,
  invokeOutcome,
  invokeTyped,
  isScheduledSync,
  isStateRevision,
  loadCachedState,
  normalizeState,
  SCHEDULED_SYNC_EVENT,
  STATE_CHANGED_EVENT,
  syncState,
  toAppError,
  withRetry
} from "./ipc/client";
import type { AppError } from "./ipc/client";
import type {
  AppIdentity,
  AppState,
  BulkAction,
  BulkPlanEntry,
  BulkResult,
  BundleState,
  CatalogItem,
  Connector,
  CoworkSummary,
  DeepLink,
  ItemsPlan,
  McpTestReport,
  PreflightCheck,
  PreflightReport
} from "./ipc/types";
import { missingLinkText } from "./lib/connectivity";
import { catalogItemsEqual } from "./lib/equality";
import type { CatalogBody } from "./lib/connectivity";
import { RESULT_PAGE, SPACE_PAGE } from "./lib/feed";
import type { CardSort } from "./lib/feed";
import { bundleMembers, bundlePath, cardDomId, coworkFileName, isInstalled, linkAction, packagePath, portalUrl, resolveLink } from "./lib/marketplace";
import type { LinkTarget } from "./lib/marketplace";
import { serverRef, testSummary } from "./lib/mcp";
import type { LabeledBundle } from "./lib/onboarding";
import { noticeError, screenModel, visibleReport } from "./lib/screen";
import { asTab, tabFor } from "./lib/tabs";
import type { CatalogTab } from "./lib/tabs";
import { useCatalogView } from "./lib/useCatalogView";
import { matchesLabel } from "./lib/view";
import { useStableCallback } from "./lib/stableCallback";
import {
  failuresError,
  installedNotice,
  itemCommand,
  itemCommandArgs,
  outcomeNotice,
  packageName,
  reportNotice,
  reviewBundleUninstall,
  reviewLinkInstall,
  reviewReset,
  shownDigests,
  uninstalledNotice
} from "./lib/status";
import type { ReportNotice } from "./lib/status";
import "./App.css";

/** Errors remember whether syncing raised them: a later sync may clear its own errors, never an action error the person has not read. */
type ShownError = AppError & Readonly<{ fromSync: boolean }>;

const SYNC_FAILED = "Couldn't check for updates.";
const LOAD_FAILED = "Couldn't load your skills.";
const BACKUP_LEAD = "The files that were there before were backed up to";
/**
 * How long a window that opened on its saved catalog waits before checking
 * the marketplace, so the sync and its diagnostics don't compete with the
 * first paint. A first run with nothing saved checks at once.
 */
export const STARTUP_SYNC_DELAY_MILLIS = 1500;

function fromAction(error: AppError): ShownError {
  return { ...error, fromSync: false };
}

function fromSync(error: AppError): ShownError {
  return { ...error, fromSync: true };
}

/** What a sync leaves on screen: its own result, unless an action error is still waiting to be read. */
function afterSync(current: ShownError | null, next: ShownError | null): ShownError | null {
  return current === null || current.fromSync ? next : current;
}

function toggled<T>(current: ReadonlySet<T>, id: T, on: boolean): ReadonlySet<T> {
  const next = new Set(current);
  if (on) {
    next.add(id);
  } else {
    next.delete(id);
  }
  return next;
}

function marked<V>(current: ReadonlyMap<string, V>, id: string, value: V | null): ReadonlyMap<string, V> {
  const next = new Map(current);
  if (value === null) {
    next.delete(id);
  } else {
    next.set(id, value);
  }
  return next;
}

/** `next`, with every item equal to one in `current` kept as that object, so a sync or reload that didn't touch a card doesn't re-render it. */
function withUnchangedItems(current: AppState | null, next: AppState): AppState {
  if (current === null) {
    return next;
  }
  const before = new Map(current.items.map((item) => [item.id, item]));
  const items = next.items.map((item) => {
    const old = before.get(item.id);
    return old !== undefined && catalogItemsEqual(old, item) ? old : item;
  });
  return { ...next, items };
}

function infoText(text: string, caution = false): InfoNotice {
  return { text, folder: null, caution };
}

/** Shown while a locked-file or dropped-connection failure gets its one automatic retry. */
const TRYING_AGAIN = infoText("Trying again…");

/** The approval a batch sends: none needed, or the packages the dialog showed. */
type BatchApproval = Readonly<{ trustApproved: boolean; shown: Record<string, string> | null }>;

export default function App(): JSX.Element {
  const [state, setState] = useState<AppState | null>(null);
  const [error, setError] = useState<ShownError | null>(null);
  const [info, setInfo] = useState<InfoNotice | null>(null);
  const [dismissedReport, setDismissedReport] = useState<string | null>(null);
  /** The newest background report, kept until dismissed: states from later actions don't carry it. */
  const [lastReport, setLastReport] = useState<ReportNotice | null>(null);
  const [syncing, setSyncing] = useState(false);
  const [busyItems, setBusyItems] = useState<ReadonlySet<string>>(new Set());
  const [busyBundles, setBusyBundles] = useState<ReadonlyMap<string, BulkAction>>(new Map());
  const [resetting, setResetting] = useState(false);
  const [statusDialogOpen, setStatusDialogOpen] = useState(false);
  const [preflightRunning, setPreflightRunning] = useState(false);
  const [diagnostics, setDiagnostics] = useState<DiagnosticsResult | null>(null);
  const [query, setQuery] = useState("");
  // An action or sync that failed for lack of a connection shows the offline banner until the next sync answers.
  const [offlineHint, setOfflineHint] = useState(false);
  const [approvalRequest, setApprovalRequest] = useState<ApprovalRequest | null>(null);
  const approvalAnswer = useRef<((settings: ConnectorSettings | null) => void) | null>(null);
  /** A link that arrived while an MCP server was being asked about, handled once that is answered. */
  const heldLink = useRef<DeepLink | null>(null);
  const [appsRequest, setAppsRequest] = useState<AppsRequest | null>(null);
  /** The tab the person chose; until then, Installed when something is, else Skills. */
  const [chosenTab, setChosenTab] = useState<CatalogTab | null>(null);
  const [sort, setSort] = useState<CardSort>("used");
  const [spaceToggles, setSpaceToggles] = useState<ReadonlyMap<string, boolean>>(new Map());
  const [showAllSpaces, setShowAllSpaces] = useState<ReadonlySet<string>>(new Set());
  const [tailShown, setTailShown] = useState(SPACE_PAGE);
  const [resultsShown, setResultsShown] = useState(RESULT_PAGE);
  const [revealSpace, setRevealSpace] = useState<string | null>(null);
  /** A card a link asked for, scrolled to as soon as it is on screen. */
  const [revealing, setRevealing] = useState<string | null>(null);
  // Typing stays instant: the field shows `query`, and the catalog catches up with it in the background.
  const deferredQuery = useDeferredValue(query);
  // Links and state-changed events compare against the newest state, which an async handler can't read from its closure.
  const stateRef = useRef<AppState | null>(null);
  const linkSeq = useRef(0);
  useEffect(() => {
    stateRef.current = state;
  }, [state]);

  const applyState = useCallback((next: AppState): void => {
    const fresh = reportNotice(next);
    startTransition(() => {
      setState((current) => withUnchangedItems(current, next));
      if (fresh !== null) {
        setLastReport(fresh);
      }
    });
  }, []);

  /** Shows the saved state; false when there is none yet. */
  const loadCached = useCallback(async (): Promise<boolean> => {
    const cached = await loadCachedState();
    if (cached !== null) {
      applyState(cached);
    }
    return cached !== null;
  }, [applyState]);

  /** A sync's own result: its state, and the end of any sync error or offline guess it leaves behind. */
  const applySynced = useCallback(
    (next: AppState): void => {
      applyState(next);
      setOfflineHint(false);
      setError((current) => afterSync(current, null));
    },
    [applyState]
  );

  /** Being offline is never a red error: it feeds the offline banner, and the next sync clears it. */
  const showSyncError = useCallback((shown: AppError): void => {
    if (errorResponse(shown.kind) === "offline") {
      setOfflineHint(true);
      setError((current) => afterSync(current, null));
    } else {
      setError((current) => afterSync(current, fromSync(shown)));
    }
  }, []);

  const synchronize = useCallback(async (): Promise<void> => {
    setSyncing(true);
    try {
      applySynced(await syncState());
    } catch (reason) {
      showSyncError(toAppError(reason, SYNC_FAILED));
    } finally {
      setSyncing(false);
    }
  }, [applySynced, showSyncError]);

  /** Opens the tab and space that hold `id`, clears the search, and scrolls to its card once it renders. */
  const reveal = useCallback((id: string, from: AppState | null): void => {
    const item = from?.items.find((candidate) => candidate.id === id);
    if (item !== undefined) {
      setChosenTab(tabFor(item));
      setRevealSpace(item.namespace);
    } else if (from?.bundles.some((bundle) => bundle.id === id) === true) {
      setChosenTab("bundles");
    }
    setQuery("");
    setRevealing(id);
  }, []);

  // Defined below; a link resolved here installs through the same path a click takes.
  const installFromLink = useStableCallback(async (target: LinkTarget): Promise<void> => {
    if (target.kind === "item") {
      const component = target.componentId === null ? target.item : target.item.components.find((entry) => entry.id === target.componentId);
      if (component === undefined || linkAction(component.status) !== "install") {
        return;
      }
      if (await reviewLinkInstall(target.item.name, target.item.marketplace?.publisher ?? null)) {
        await changeItem(target.item, target.componentId ?? undefined);
      }
    } else if (await reviewLinkInstall(target.bundle.name, null)) {
      await runBundle(target.bundle, "install");
    }
  });

  /**
   * An `agent-plugins://` link. Something just published may not be in this
   * window's catalog until the next check, so a miss checks first. The newest
   * link wins. Any web page can open one, so an install always asks first.
   */
  const openLink = useCallback(
    async (link: DeepLink): Promise<void> => {
      if (approvalAnswer.current !== null) {
        heldLink.current = link;
        return;
      }
      linkSeq.current += 1;
      const seq = linkSeq.current;
      let latest = stateRef.current;
      let target = latest === null ? null : resolveLink(link, latest);
      if (target === null) {
        setSyncing(true);
        try {
          latest = await syncState();
        } finally {
          setSyncing(false);
        }
        applySynced(latest);
        target = resolveLink(link, latest);
      }
      if (seq !== linkSeq.current) {
        return;
      }
      if (target === null) {
        setInfo(infoText(missingLinkText(latest, false)));
        return;
      }
      reveal(`${link.namespace}/${link.id}`, latest);
      if (link.kind === "install") {
        await installFromLink(target);
      }
    },
    [applySynced, installFromLink, reveal]
  );

  const takePendingLink = useCallback(async (): Promise<void> => {
    const link = await invokeTyped<DeepLink | null>("take_pending_link");
    if (link !== null) {
      await openLink(link);
    }
  }, [openLink]);

  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;
    // The backend keeps the newest link until it is taken, and the event only says one is
    // waiting. Taking it on every event and on mount handles a link that started the app
    // (it arrived before this window could listen) and never handles the same link twice.
    const take = (): void => {
      takePendingLink().catch((reason: unknown) => {
        if (!disposed) {
          setError(fromAction(toAppError(reason, "Couldn't open the link.")));
        }
      });
    };
    listen<unknown>(DEEP_LINK_EVENT, take)
      .then((stop) => {
        if (disposed) {
          stop();
        } else {
          unlisten = stop;
        }
      })
      .catch((reason: unknown) => {
        if (!disposed) {
          setError(fromAction(toAppError(reason, "Couldn't start listening for links.")));
        }
      });
    take();
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [takePendingLink]);

  useEffect(() => {
    let disposed = false;
    const stops: (() => void)[] = [];
    const keep = (stop: () => void): void => {
      if (disposed) {
        stop();
      } else {
        stops.push(stop);
      }
    };
    const listenFailed = (reason: unknown): void => {
      if (!disposed) {
        setError(fromAction(toAppError(reason, "Couldn't start automatic update checks.")));
      }
    };
    listen<unknown>(SCHEDULED_SYNC_EVENT, (event) => {
      if (disposed) {
        return;
      }
      const scheduled = event.payload;
      if (!isScheduledSync(scheduled)) {
        showSyncError(toAppError(new Error("Agent Plugins received an update it could not read."), SYNC_FAILED));
      } else if (scheduled.kind === "updated") {
        applySynced(normalizeState(scheduled.state));
      } else {
        showSyncError(toAppError(scheduled.error, SYNC_FAILED));
      }
    })
      .then(keep)
      .catch(listenFailed);
    // The CLI, a sync, or this window changed state.db: reload the saved state when it is newer than what is shown.
    listen<unknown>(STATE_CHANGED_EVENT, (event) => {
      const revision = event.payload;
      const shown = stateRef.current?.stateRevision ?? -1;
      if (disposed || !isStateRevision(revision) || revision <= shown) {
        return;
      }
      loadCached().catch((reason: unknown) => {
        showSyncError(toAppError(reason, LOAD_FAILED));
      });
    })
      .then(keep)
      .catch(listenFailed);
    let startupSync: number | undefined;
    const syncNow = (): void => {
      startupSync = undefined;
      synchronize().catch((reason: unknown) => {
        if (!disposed) {
          showSyncError(toAppError(reason, SYNC_FAILED));
        }
      });
    };
    loadCached()
      .catch((reason: unknown) => {
        if (!disposed) {
          showSyncError(toAppError(reason, LOAD_FAILED));
        }
        return false;
      })
      .then((shown) => {
        if (disposed) {
          return;
        }
        // The saved catalog paints first; the check follows once the window has settled.
        if (shown) {
          startupSync = window.setTimeout(syncNow, STARTUP_SYNC_DELAY_MILLIS);
        } else {
          syncNow();
        }
      })
      .catch((reason: unknown) => {
        if (!disposed) {
          showSyncError(toAppError(reason, SYNC_FAILED));
        }
      });
    return () => {
      disposed = true;
      window.clearTimeout(startupSync);
      for (const stop of stops) {
        stop();
      }
    };
  }, [applySynced, loadCached, showSyncError, synchronize]);

  const { tab, view, defaultOpen } = useCatalogView(state, chosenTab, deferredQuery, sort);
  const screen = screenModel({ state, offlineHint, syncing, hasError: error !== null, query: deferredQuery, tab, view });
  const { items, identity } = screen;
  // The first state decides the opening tab once, so installing from Skills doesn't jump to Installed.
  useEffect(() => {
    if (chosenTab === null && state !== null) {
      setChosenTab(tab);
    }
  }, [chosenTab, state, tab]);

  useEffect(() => {
    if (revealing === null) {
      return;
    }
    const card = document.getElementById(cardDomId(revealing));
    if (card === null) {
      // Not rendered yet: the switched tab or a just-synced catalog brings it, and this runs again.
      return;
    }
    setRevealing(null);
    // Instant: a smooth scroll repaints every frame of a long list on a software-rendered VM.
    card.scrollIntoView({ block: "center" });
    card.classList.add("card-highlight");
    window.setTimeout(() => {
      card.classList.remove("card-highlight");
    }, 2400);
  }, [revealing, view]);

  async function rerunPreflight(): Promise<void> {
    setPreflightRunning(true);
    setDiagnostics(null);
    try {
      const report = await invokeTyped<PreflightReport>("run_preflight");
      // The run rewrites the identity and preflight caches, so reload before pinning the report.
      await loadCached();
      setState((current) => (current === null ? current : { ...current, preflight: report }));
      setDiagnostics(diagnosticsResult(report));
      setError(null);
    } catch (reason) {
      setDiagnostics(diagnosticsFailure(toAppError(reason).summary));
      setError(fromAction(toAppError(reason, "Diagnostics could not run.")));
    } finally {
      setPreflightRunning(false);
    }
  }

  function showActionError(shown: AppError): void {
    if (errorResponse(shown.kind) === "offline") {
      setOfflineHint(true);
      return;
    }
    setError(fromAction(explainAfterRetry(shown, state?.agentProfiles.map((profile) => profile.displayName) ?? [])));
  }

  /** A person's action, retried once on its own when a locked file or dropped connection stopped it. */
  async function retrying<T>(task: () => Promise<T>): Promise<T> {
    try {
      return await withRetry(task, () => {
        setInfo(TRYING_AGAIN);
      });
    } finally {
      setInfo((current) => (current === TRYING_AGAIN ? null : current));
    }
  }

  // The actions below report their own failures; this only catches what slips past them.
  function settle(task: Promise<unknown>): void {
    task.catch((reason: unknown) => {
      showActionError(toAppError(reason));
    });
  }

  function openPortal(path: string): void {
    const base = state?.marketplaceUrl ?? null;
    if (base === null) {
      return;
    }
    openUrl(portalUrl(base, path)).catch((reason: unknown) => {
      showActionError(toAppError(reason, "Couldn't open the marketplace."));
    });
  }

  function handleStatusAction(action: string): void {
    setStatusDialogOpen(false);
    const handlers: Readonly<Record<string, () => void>> = {
      sync: () => {
        settle(synchronize());
      },
      update: () => {
        settle(openDownloadSite());
      },
      installPublishSkill: () => {
        reveal("official/publish", state);
      }
    };
    handlers[action]?.();
  }

  async function openDownloadSite(): Promise<void> {
    const url = state?.downloadUrl ?? null;
    if (url === null) {
      setInfo(infoText("This build has no download site configured. Ask your administrator where to get the current Agent Plugins, then install it over this one."));
      return;
    }
    await openUrl(url);
  }

  // The view has to match the machine even when an operation failed: a stale
  // card is what makes a failed click look like nothing happened. It never
  // replaces an action error, so a failure raised by the operation survives here.
  async function refreshAfterOperation(): Promise<void> {
    try {
      await loadCached();
    } catch (reason) {
      setError((current) => afterSync(current, fromSync(toAppError(reason, LOAD_FAILED))));
    }
  }

  /** Installs, updates, replaces, or uninstalls a package or one part; true when it ran and succeeded. */
  async function changeItem(item: CatalogItem, componentId?: string): Promise<boolean> {
    const plan = itemCommand(item, componentId);
    if (plan === null) {
      return false;
    }
    // Busy before the first confirmation, so a double-click cannot open a second one.
    setBusyItems((current) => toggled(current, item.id, true));
    try {
      if (plan.review !== null && !(await plan.review())) {
        return false;
      }
      setError(null);
      setInfo(null);
      // An MCP server connects the AI apps to something new, so it is installed only
      // after the person says so. The backend refuses without this approval.
      if (plan.trustApproved && !(await approveConnectors([{ item, componentId: componentId ?? null }]))) {
        return false;
      }
      // What the dialog showed: the backend asks again if the package changed since.
      const shown = plan.trustApproved ? shownDigests([item]) : null;
      const outcome = await retrying(() => invokeOutcome(plan.command, itemCommandArgs(item, componentId, { trustApproved: plan.trustApproved, shown })));
      const notice = plan.command === "uninstall_item" ? uninstalledNotice(item, componentId, plan.backupLead, outcome) : installedNotice(item, componentId, state?.agentProfiles ?? [], plan, outcome);
      if (notice !== null) {
        setInfo(notice);
      }
      return true;
    } catch (reason) {
      showActionError(toAppError(reason, `Couldn't ${plan.verb} ${item.name}.`));
      return false;
    } finally {
      setBusyItems((current) => toggled(current, item.id, false));
      await refreshAfterOperation();
    }
  }

  async function changeManualInvocation(item: CatalogItem, manual: boolean, componentId?: string): Promise<void> {
    await onCard(item, `Couldn't change how ${item.name} is used.`, async () => {
      const outcome = await retrying(() => invokeOutcome("set_manual_invocation", itemCommandArgs(item, componentId, { manual })));
      const notice = outcomeNotice(BACKUP_LEAD, outcome);
      if (notice !== null) {
        setInfo(notice);
      }
    });
  }

  /** Opens the MCP server dialog and waits for the person's answer; null means they cancelled. */
  async function askConnectors(request: ApprovalRequest): Promise<ConnectorSettings | null> {
    approvalAnswer.current?.(null);
    return new Promise((resolve) => {
      approvalAnswer.current = resolve;
      setApprovalRequest(request);
    });
  }

  function answerConnectors(settings: ConnectorSettings | null): void {
    approvalAnswer.current?.(settings);
    approvalAnswer.current = null;
    setApprovalRequest(null);
    const held = heldLink.current;
    heldLink.current = null;
    if (held !== null) {
      settle(openLink(held));
    }
  }

  /** Asks before MCP servers are installed, saving any values typed in. False means the person said no. */
  async function approveConnectors(entries: readonly ApprovalEntry[]): Promise<boolean> {
    const settings = await askConnectors({ entries, mode: "install" });
    if (settings === null) {
      return false;
    }
    if (Object.keys(settings).length > 0) {
      await invokeTyped<null>("save_connector_settings", { values: settings });
    }
    return true;
  }

  async function editConnectorSettings(item: CatalogItem): Promise<void> {
    const settings = await askConnectors({ entries: [{ item, componentId: null }], mode: "settings" });
    if (settings === null || Object.keys(settings).length === 0) {
      return;
    }
    try {
      await invokeTyped<null>("save_connector_settings", { values: settings });
      setInfo(infoText(`Saved. Quit and reopen your AI apps so ${item.name} picks up the change.`));
    } catch (reason) {
      showActionError(toAppError(reason, "Couldn't save the MCP server settings."));
    } finally {
      await refreshAfterOperation();
    }
  }

  /** Runs one card action with the card busy, then shows the machine as it is now. */
  async function onCard(item: CatalogItem, failure: string, task: () => Promise<void>): Promise<void> {
    setBusyItems((current) => toggled(current, item.id, true));
    setError(null);
    setInfo(null);
    try {
      await task();
    } catch (reason) {
      showActionError(toAppError(reason, failure));
    } finally {
      setBusyItems((current) => toggled(current, item.id, false));
      await refreshAfterOperation();
    }
  }

  /** Pins the installed version so background updates leave it, or with null follows the marketplace again. */
  async function pin(item: CatalogItem, version: string | null): Promise<void> {
    await onCard(item, `Couldn't change the version of ${item.name}.`, async () => {
      const outcome = await retrying(() => invokeOutcome("set_pin", { id: item.id, version, trustApproved: false, shown: null }));
      setInfo(outcomeNotice(BACKUP_LEAD, outcome) ?? infoText(version === null ? `${item.name} follows the marketplace again.` : `${item.name} stays at ${version} until you unpin it.`));
    });
  }

  async function testConnection(item: CatalogItem, connector: Connector): Promise<void> {
    await onCard(item, `Couldn't test ${connector.name}.`, async () => {
      const report = await invokeTyped<McpTestReport>("test_mcp_connection", { server: serverRef(item, connector) });
      const summary = testSummary(connector.name, report);
      setInfo(infoText(summary.text, !summary.ok));
    });
  }

  /** Asks where to save, then writes a Claude Cowork plugin zip of a package or bundle. */
  async function exportCowork(id: string, name: string): Promise<void> {
    const outPath = await save({ title: `Export ${name} for Claude Cowork`, defaultPath: coworkFileName(id), filters: [{ name: "Claude Cowork plugin", extensions: ["zip"] }] });
    if (outPath === null) {
      return;
    }
    setError(null);
    try {
      const summary = await invokeTyped<CoworkSummary>("export_cowork", { id, outPath });
      const servers = summary.mcpServers.length === 0 ? "" : ` and ${String(summary.mcpServers.length)} MCP server${summary.mcpServers.length === 1 ? "" : "s"}`;
      setInfo({
        text: `Exported ${name} with ${String(summary.skills.length)} skill${summary.skills.length === 1 ? "" : "s"}${servers}. In Claude, open Customize, then Plugins, and upload ${summary.path}.`,
        folder: summary.path,
        caution: false
      });
    } catch (reason) {
      showActionError(toAppError(reason, `Couldn't export ${name} for Claude Cowork.`));
    }
  }

  /** One click from a deprecated package to its replacement: install the new one, then uninstall the old. */
  async function switchTo(item: CatalogItem, replacementId: string): Promise<void> {
    const replacement = stateRef.current?.items.find((candidate) => candidate.id === replacementId);
    if (replacement === undefined) {
      setInfo(infoText(`${replacementId} isn't available to you. Ask ${item.marketplace?.publisher ?? "its publisher"} about access.`, true));
      return;
    }
    const ok = await confirm(`Install ${replacement.name} and uninstall ${item.name}?`, { title: "Switch to replacement", kind: "info", okLabel: "Switch", cancelLabel: "Cancel" });
    if (!ok) {
      return;
    }
    reveal(replacement.id, stateRef.current);
    if (!isInstalled(replacement.status) && !(await changeItem(replacement))) {
      return;
    }
    await onCard(item, `Couldn't uninstall ${item.name}.`, async () => {
      await retrying(() => invokeOutcome("uninstall_item", itemCommandArgs(item, undefined, {})));
      setInfo(infoText(`Switched from ${item.name} to ${replacement.name}.`));
    });
  }

  async function saveApps(request: AppsRequest, excluded: readonly string[], added: boolean): Promise<void> {
    setAppsRequest(null);
    const { item, componentId } = request;
    // Adding an app back installs the server there, which the person approves like any install.
    const excludedBefore = item.components.find((component) => component.id === componentId)?.excludedApps ?? [];
    const connector = item.connectors.find((entry) => entry.componentId === componentId);
    const readded = (state?.agentProfiles ?? []).filter((profile) => excludedBefore.includes(profile.targetId) && !excluded.includes(profile.targetId)).map((profile) => profile.displayName);
    const addingApps = [...new Set([...(connector?.apps ?? []), ...readded])].filter((app) => !(connector?.installedApps ?? []).includes(app));
    if (added && !(await approveConnectors([{ item, componentId, addingApps }]))) {
      return;
    }
    await onCard(item, `Couldn't change which apps use ${item.name}.`, async () => {
      const outcome = await retrying(() => invokeOutcome("set_excluded_apps", { id: item.id, componentId, excluded, trustApproved: added, shown: added ? shownDigests([item]) : null }));
      setInfo(outcomeNotice(BACKUP_LEAD, outcome) ?? infoText(`Saved. Restart the AI apps you changed so they notice.`));
    });
  }

  /** Asks before a batch installs any MCP server among `eligible`; null means the person declined. */
  async function connectorApproval(action: BulkAction, eligible: readonly BulkPlanEntry[]): Promise<BatchApproval | null> {
    const needApproval = action === "uninstall" ? [] : items.filter((item) => item.requiresApproval && eligible.some((entry) => entry.id === item.id));
    if (needApproval.length === 0) {
      return { trustApproved: false, shown: null };
    }
    return (await approveConnectors(needApproval.map((item) => ({ item, componentId: null })))) ? { trustApproved: true, shown: shownDigests(needApproval) } : null;
  }

  function showBatchResult(verb: string, result: BulkResult, from?: string): void {
    if (result.failures.length > 0) {
      showActionError(failuresError(verb, result.failures, items, from));
    }
    if (result.backupPaths.length > 0) {
      setInfo({ text: `${BACKUP_LEAD} ${result.backupPaths.join(", ")}.`, folder: result.backupPaths[0] ?? null, caution: false });
    }
  }

  /** Installs or uninstalls a bundle's members that this window lists, as one batch. */
  async function runBundle(bundle: BundleState, action: BulkAction): Promise<void> {
    const ids = bundleMembers(bundle, items).map((item) => item.id);
    setError(null);
    setInfo(null);
    setBusyBundles((current) => marked(current, bundle.id, action));
    try {
      const plan = await retrying(() => invokeTyped<ItemsPlan>("plan_items", { ids, action }));
      const eligible = plan.entries.filter((entry) => entry.willRun);
      if (eligible.length === 0) {
        setInfo(infoText(`Nothing to ${action} in ${bundle.name} right now.`));
        return;
      }
      if (
        action === "uninstall" &&
        !(await reviewBundleUninstall(
          bundle.name,
          eligible.map((entry) => packageName(items, entry.id))
        ))
      ) {
        return;
      }
      const approval = await connectorApproval(action, eligible);
      if (approval === null) {
        return;
      }
      showBatchResult(action, await retrying(() => invokeTyped<BulkResult>("run_items", { ids, action, ...approval })), bundle.name);
    } catch (reason) {
      showActionError(toAppError(reason, `Couldn't ${action} ${bundle.name}.`));
    } finally {
      setBusyBundles((current) => marked(current, bundle.id, null));
      await refreshAfterOperation();
    }
  }

  async function resetApp(): Promise<void> {
    if (!(await reviewReset())) {
      return;
    }
    setResetting(true);
    setError(null);
    setInfo(null);
    try {
      const result = await invokeTyped<BulkResult>("reset_app");
      const count = result.completed.length;
      if (result.failures.length > 0) {
        showActionError(failuresError("uninstall", result.failures, items));
      } else {
        const cleared = count === 0 ? "Cleared all Agent Plugins data." : `Uninstalled ${String(count)} package${count === 1 ? "" : "s"} and cleared all Agent Plugins data.`;
        const backups = result.backupPaths.length === 0 ? "" : ` Changed files were backed up to ${result.backupPaths.join(", ")}.`;
        setInfo({ text: `${cleared}${backups}`, folder: result.backupPaths[0] ?? null, caution: false });
      }
      setChosenTab(null);
      await synchronize();
    } catch (reason) {
      showActionError(toAppError(reason, "Couldn't reset Agent Plugins."));
    } finally {
      setResetting(false);
    }
  }

  function retryLoad(): void {
    setError(null);
    loadCached()
      .catch((reason: unknown) => {
        showSyncError(toAppError(reason, LOAD_FAILED));
      })
      .then(() => synchronize())
      .catch((reason: unknown) => {
        showSyncError(toAppError(reason, SYNC_FAILED));
      });
  }

  function tryNow(): void {
    settle(synchronize());
  }

  // Cards and bundle cards are memoized, so everything they receive keeps its identity across renders.
  const onItemChange = useStableCallback(async (item: CatalogItem, componentId?: string): Promise<void> => {
    await changeItem(item, componentId);
  });
  const onManualChange = useStableCallback(changeManualInvocation);
  const onRunBundle = useStableCallback(runBundle);
  const onExportBundle = useStableCallback(async (bundle: BundleState) => exportCowork(bundle.id, bundle.name));
  const onActionError = useStableCallback(showActionError);
  const onOpenPortal = useStableCallback(openPortal);
  const onPin = useStableCallback(pin);
  const onTest = useStableCallback(testConnection);
  const onExportItem = useStableCallback(async (item: CatalogItem) => exportCowork(item.id, item.name));
  const onSwitch = useStableCallback((item: CatalogItem, replacement: string): void => {
    settle(switchTo(item, replacement));
  });
  const onSettings = useStableCallback((item: CatalogItem): void => {
    settle(editConnectorSettings(item));
  });
  const hasPortal = screen.marketplaceUrl !== null;
  const cardExtras = useMemo<CardExtras>(
    () => ({
      onDetails: hasPortal
        ? (item) => {
            onOpenPortal(packagePath(item));
          }
        : null,
      onPin,
      onApps: (item, componentId) => {
        setAppsRequest({ item, componentId });
      },
      onSettings,
      onTest,
      onExport: onExportItem,
      onSwitch
    }),
    [hasPortal, onOpenPortal, onPin, onSettings, onTest, onExportItem, onSwitch]
  );
  const cardHandlers = useMemo<CardHandlers>(
    () => ({ busyIds: busyItems, allBusy: resetting, onItemChange, onManualChange, onError: onActionError }),
    [busyItems, resetting, onItemChange, onManualChange, onActionError]
  );
  const bundleActions = useMemo<BundleActions>(
    () => ({
      ...cardHandlers,
      busyBundles,
      onRun: onRunBundle,
      onExport: onExportBundle,
      onOpenPortal: hasPortal
        ? (bundle) => {
            onOpenPortal(bundlePath(bundle));
          }
        : null
    }),
    [cardHandlers, busyBundles, onRunBundle, onExportBundle, hasPortal, onOpenPortal]
  );
  const pagingHandlers = useMemo<PagingHandlers>(
    () => ({
      onToggleSpace: (namespace, open) => {
        setSpaceToggles((current) => marked(current, namespace, open));
        setRevealSpace((current) => (current === namespace ? null : current));
      },
      onShowAllSpace: (namespace) => {
        setShowAllSpaces((current) => toggled(current, namespace, true));
      },
      onShowMoreSpaces: () => {
        setTailShown((current) => current + SPACE_PAGE);
      },
      onShowMoreResults: () => {
        setResultsShown((current) => current + RESULT_PAGE);
      }
    }),
    []
  );
  const onManageBundles = hasPortal
    ? (): void => {
        openPortal("/bundles");
      }
    : null;
  const paging: Paging = { toggled: spaceToggles, defaultOpen, showAll: showAllSpaces, tailShown, resultsShown, revealSpace };

  const report = visibleReport(lastReport, dismissedReport);
  const searching = deferredQuery.trim().length > 0;
  return (
    <main className="app-shell">
      <header className="app-header">
        <Heading as="h1" size="7">
          Agent Plugins
        </Heading>
        <HeaderActions
          identity={identity}
          hasPortal={hasPortal}
          problems={screen.problems}
          syncing={syncing}
          resetting={resetting}
          onPortal={openPortal}
          onStatus={() => {
            setStatusDialogOpen(true);
          }}
          onRefresh={tryNow}
        />
      </header>
      <SyncMeta
        checked={screen.checked}
        checking={screen.checking}
        problems={screen.problems}
        blocked={screen.blocked}
        newVersion={screen.newVersion}
        onGetNewVersion={() => {
          handleStatusAction("update");
        }}
      />
      <div className="notices">
        <OfflineBanner text={screen.offlineBanner} checking={syncing} onTryNow={tryNow} />
        <AgentSetupNotice
          visible={screen.agentMissing}
          onChoose={() => {
            setStatusDialogOpen(true);
          }}
        />
        <Notices
          error={noticeError(error, screen.loadFailed)}
          info={info}
          report={report}
          onDismissError={() => {
            setError(null);
          }}
          onDismissInfo={() => {
            setInfo(null);
          }}
          onDismissReport={() => {
            setDismissedReport(report?.text ?? null);
          }}
          onOpenFolder={(path) => {
            revealItemInDir(path).catch((reason: unknown) => {
              showActionError(toAppError(reason, "Couldn't open the folder."));
            });
          }}
        />
      </div>
      <CatalogMessage text={screen.catalogMessage} />
      <Welcome offer={screen.welcome} items={items} actions={bundleActions} />
      <TabsRoot
        value={tab}
        onValueChange={(value) => {
          setChosenTab(asTab(value));
          setResultsShown(RESULT_PAGE);
          setTailShown(SPACE_PAGE);
        }}
      >
        <CatalogTabs badges={screen.badges} />
        <CatalogToolbar
          query={query}
          matches={matchesLabel(view, deferredQuery)}
          onQueryChange={(next) => {
            setQuery(next);
            setResultsShown(RESULT_PAGE);
          }}
        >
          <SortSelect sort={sort} onSortChange={setSort} />
        </CatalogToolbar>
        <TabsContent value={tab}>
          <TabBody
            body={screen.body}
            noMatches={screen.noMatches}
            searching={searching}
            loadError={screen.loadFailed ? error : null}
            checking={syncing}
            onTryNow={tryNow}
            onRetry={retryLoad}
            onClearSearch={() => {
              setQuery("");
            }}
          >
            <CardExtrasContext.Provider value={cardExtras}>
              <CatalogView view={view} items={items} paging={paging} pagingHandlers={pagingHandlers} cards={cardHandlers} bundles={bundleActions} onManageBundles={onManageBundles} />
            </CardExtrasContext.Provider>
          </TabBody>
        </TabsContent>
      </TabsRoot>
      {/* Dialogs mount only while open: a closed one costs nothing to render. */}
      {approvalRequest === null ? null : (
        <ApprovalDialog
          request={approvalRequest}
          onResolve={answerConnectors}
          onOpenUrl={(url) => {
            openUrl(url).catch((reason: unknown) => {
              showActionError(toAppError(reason, "Couldn't open the link."));
            });
          }}
        />
      )}
      {appsRequest === null ? null : (
        <AppsDialog
          request={appsRequest}
          profiles={screen.profiles}
          onSave={(request, excluded, added) => {
            settle(saveApps(request, excluded, added));
          }}
          onClose={() => {
            setAppsRequest(null);
          }}
        />
      )}
      {!statusDialogOpen ? null : (
        <SystemStatusDialog
          logPath={screen.logPath}
          resetting={resetting}
          onReset={() => {
            setStatusDialogOpen(false);
            settle(resetApp());
          }}
          onOpenLog={(path) => {
            revealItemInDir(path).catch((reason: unknown) => {
              showActionError(toAppError(reason, "Couldn't open the log folder."));
            });
          }}
          report={screen.preflight}
          identity={identity}
          marketplaceUrl={screen.marketplaceUrl}
          profiles={screen.profiles}
          running={preflightRunning}
          diagnostics={diagnostics}
          onClose={() => {
            setStatusDialogOpen(false);
            setDiagnostics(null);
          }}
          onRerun={() => {
            settle(rerunPreflight());
          }}
          onAction={handleStatusAction}
        />
      )}
    </main>
  );
}

/** A note the marketplace attached to the catalog, such as planned maintenance. */
function CatalogMessage({ text }: Readonly<{ text: string | null }>): JSX.Element | null {
  return text === null ? null : (
    <Text as="p" color="gray" size="2">
      {text}
    </Text>
  );
}

/** For someone with nothing installed: the onboarding bundle and their teams' starter kits, one click each. */
function Welcome({ offer, items, actions }: Readonly<{ offer: readonly LabeledBundle[]; items: readonly CatalogItem[]; actions: BundleActions }>): JSX.Element | null {
  if (offer.length === 0) {
    return null;
  }
  return (
    <section className="source-group welcome">
      <Heading as="h2" size="4">
        Get started
      </Heading>
      <Text as="p" color="gray" size="2">
        Nothing is installed yet. Start with what your company and your teams recommend: one click installs the whole set.
      </Text>
      <div className="skills-list">
        {offer.map(({ bundle, label }) => (
          <BundleCard key={bundle.id} bundle={bundle} items={items} label={label} anchor={false} actions={actions} />
        ))}
      </div>
    </section>
  );
}

/** The tab's content, or why there is none yet: loading, a failed load, nothing saved offline, or no match. */
function TabBody({
  body,
  noMatches,
  searching,
  loadError,
  checking,
  onTryNow,
  onRetry,
  onClearSearch,
  children
}: Readonly<{
  body: CatalogBody;
  noMatches: string | null;
  searching: boolean;
  loadError: AppError | null;
  checking: boolean;
  onTryNow: () => void;
  onRetry: () => void;
  onClearSearch: () => void;
  children: ReactNode;
}>): JSX.Element {
  if (body.kind === "empty") {
    return <EmptyCatalog text={body.text} offline={body.offline} checking={checking} onTryNow={onTryNow} />;
  }
  if (body.kind === "loading") {
    return <LoadingOrFailed error={loadError} onRetry={onRetry} />;
  }
  if (noMatches !== null && searching) {
    return (
      <div className="load-failed">
        <Text color="gray">{noMatches}</Text>
        <Button onClick={onClearSearch}>Clear search</Button>
      </div>
    );
  }
  return (
    <>
      {noMatches === null ? null : <Text color="gray">{noMatches}</Text>}
      {children}
    </>
  );
}

/**
 * The header's buttons. Teams, publishing, and bundle management live in the
 * portal, so they open it; news waiting for this person gets a badge.
 */
function HeaderActions({
  identity,
  hasPortal,
  problems,
  syncing,
  resetting,
  onPortal,
  onStatus,
  onRefresh
}: Readonly<{
  identity: AppIdentity | null;
  hasPortal: boolean;
  problems: readonly PreflightCheck[];
  syncing: boolean;
  resetting: boolean;
  onPortal: (path: string) => void;
  onStatus: () => void;
  onRefresh: () => void;
}>): JSX.Element {
  // Reports and feedback on this person's packages, and anything else the marketplace told them.
  const waiting = identity === null ? 0 : identity.reportsWaiting + identity.unreadNotifications;
  return (
    <div className="catalog-actions">
      {!hasPortal ? null : (
        <>
          {waiting === 0 ? null : (
            <Button
              variant="soft"
              color="amber"
              onClick={() => {
                onPortal(identity !== null && identity.unreadNotifications > 0 ? "/notifications" : "/library");
              }}
            >
              <Badge color="amber" variant="solid">
                {String(waiting)}
              </Badge>
              waiting for you
            </Button>
          )}
          <PortalButton label="Publish" path="/publish" onPortal={onPortal} />
          {identity === null ? null : <PortalButton label="Teams" path="/teams" onPortal={onPortal} />}
        </>
      )}
      <StatusButton problems={problems} disabled={resetting} onClick={onStatus} />
      {hasPortal ? <PortalButton label="Help" path="/help/getting-started" onPortal={onPortal} /> : null}
      <Button loading={syncing} disabled={syncing || resetting} onClick={onRefresh}>
        Refresh
      </Button>
    </div>
  );
}

/** A header button that opens a page of the marketplace portal. */
function PortalButton({ label, path, onPortal }: Readonly<{ label: string; path: string; onPortal: (path: string) => void }>): JSX.Element {
  return (
    <Button
      variant="soft"
      onClick={() => {
        onPortal(path);
      }}
    >
      {label}
    </Button>
  );
}

function LoadingOrFailed({ error, onRetry }: Readonly<{ error: AppError | null; onRetry: () => void }>): JSX.Element {
  if (error === null) {
    return (
      <div className="loading-state">
        <Spinner size="3" />
        <Text color="gray">Loading skills…</Text>
      </div>
    );
  }
  return (
    <div className="load-failed">
      <Callout className="app-callout" color="red" role="alert">
        <ErrorMessage summary={error.summary} detail={error.detail} />
      </Callout>
      <Button onClick={onRetry}>Try again</Button>
    </div>
  );
}

function EmptyCatalog({ text, offline, checking, onTryNow }: Readonly<{ text: string; offline: boolean; checking: boolean; onTryNow: () => void }>): JSX.Element {
  return (
    <div className="load-failed">
      <Text color="gray">{text}</Text>
      {offline ? (
        <Button loading={checking} disabled={checking} onClick={onTryNow}>
          Try now
        </Button>
      ) : null}
    </div>
  );
}
