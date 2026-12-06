import type { AppError } from "../ipc/client";
import type { AgentProfile, AppIdentity, AppState, CatalogItem, PreflightCheck, PreflightReport } from "../ipc/schemas";
import { seriousProblems } from "../components/SystemStatusDialog";
import { catalogBody, headerProblems, isChecking, isOffline, lastCheckedLabel, noMatchesText, offlineBanner } from "./connectivity";
import type { CatalogBody } from "./connectivity";
import { onboardingOffer } from "./onboarding";
import type { LabeledBundle } from "./onboarding";
import { hasDetectedAgent } from "./status";
import type { ReportNotice } from "./status";
import { tabBadges, TABS } from "./tabs";
import type { CatalogTab } from "./tabs";
import { viewSize } from "./view";
import type { TabView } from "./view";

/** Everything the window derives from the state and its own flags, worked out in one place. */
export type Screen = Readonly<{
  items: readonly CatalogItem[];
  identity: AppIdentity | null;
  profiles: readonly AgentProfile[];
  preflight: PreflightReport | null;
  marketplaceUrl: string | null;
  logPath: string | null;
  checked: string;
  checking: boolean;
  problems: readonly PreflightCheck[];
  blocked: boolean;
  newVersion: boolean;
  offlineBanner: string | null;
  agentMissing: boolean;
  body: CatalogBody;
  /** Why the tab is empty, or null when it shows something. */
  noMatches: string | null;
  /** Nothing loaded and loading failed: the failure replaces the spinner. */
  loadFailed: boolean;
  catalogMessage: string | null;
  welcome: readonly LabeledBundle[];
  badges: Readonly<Record<CatalogTab, number>>;
}>;

export type ScreenInput = Readonly<{ state: AppState | null; offlineHint: boolean; syncing: boolean; hasError: boolean; query: string; tab: CatalogTab; view: TabView }>;

/** Whether the marketplace says a newer Agent Plugins is out. */
export function newVersionAvailable(report: PreflightReport | null): boolean {
  return report?.checks.some((check) => check.id === "server.clientVersion" && check.status === "warn") === true;
}

function stateFacts(state: AppState | null): Pick<Screen, "items" | "identity" | "profiles" | "preflight" | "marketplaceUrl" | "logPath" | "catalogMessage" | "welcome" | "badges" | "agentMissing"> {
  if (state === null) {
    return { items: [], identity: null, profiles: [], preflight: null, marketplaceUrl: null, logPath: null, catalogMessage: null, welcome: [], badges: tabBadges([], []), agentMissing: false };
  }
  return {
    items: state.items,
    identity: state.identity,
    profiles: state.agentProfiles,
    preflight: state.preflight,
    marketplaceUrl: state.marketplaceUrl,
    logPath: state.logPath,
    catalogMessage: state.catalogMessage,
    welcome: onboardingOffer(state),
    badges: tabBadges(state.items, state.bundles),
    agentMissing: !hasDetectedAgent(state.agentProfiles)
  };
}

export function screenModel(input: ScreenInput): Screen {
  const { state, offlineHint, syncing, query, tab, view } = input;
  const facts = stateFacts(state);
  const offline = isOffline(state, offlineHint);
  const tabLabel = TABS.find((entry) => entry.value === tab)?.label ?? "Skills";
  return {
    ...facts,
    checked: lastCheckedLabel(state),
    checking: isChecking(state, syncing),
    problems: headerProblems(seriousProblems(facts.preflight), offline),
    blocked: facts.preflight?.blocked === true,
    newVersion: newVersionAvailable(facts.preflight),
    offlineBanner: offlineBanner(state, offlineHint),
    body: catalogBody(state, offlineHint, query.trim().length > 0),
    noMatches: noMatchesText(query, viewSize(view), tabLabel),
    loadFailed: state === null && input.hasError && !syncing
  };
}

/** The background report, unless the person already dismissed this exact one. */
export function visibleReport(report: ReportNotice | null, dismissed: string | null): ReportNotice | null {
  return report === null || report.text === dismissed ? null : report;
}

/** The error the notices show: none while a load failure stands in for the whole page. */
export function noticeError<E extends AppError>(error: E | null, loadFailed: boolean): E | null {
  return loadFailed ? null : error;
}
