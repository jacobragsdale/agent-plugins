/**
 * The shapes the backend sends over IPC, as plain TypeScript. The window
 * imports these, never `./schemas`, so `zod` stays out of the production
 * bundle. `schemas.ts` holds the matching zod schemas, and `types.test.ts`
 * checks that every type here equals what its schema parses to.
 */

type Texts = readonly string[];

export const ITEM_STATUSES = ["available", "installed", "updateAvailable", "removed", "conflict", "partiallyInstalled", "missing"] as const;
export type ItemStatus = (typeof ITEM_STATUSES)[number];

export type Connectivity = "online" | "offline" | "degraded";
export type PackageKind = "skill" | "mcp" | "mixed";

/**
 * How far an MCP server reaches, as the marketplace classified it. A tier
 * this window doesn't know reads as `local`, the most careful copy.
 */
export const TRUST_TIERS = ["internal-remote", "external-remote", "local"] as const;
export type TrustTier = (typeof TRUST_TIERS)[number];

export type TargetId = "github-copilot" | "cursor" | "claude-code" | "claude-desktop" | "opencode" | "pi" | "codex" | "chatgpt" | "grok-build";

export type AgentProfile = Readonly<{
  targetId: TargetId;
  displayName: string;
  /** Claude Desktop / Cowork, Cursor, Grok Build, and GitHub Copilot; the rest sit under "More apps". */
  tier1: boolean;
  enabled: boolean;
  scopes: Texts;
  dialectId: string;
  detected: boolean;
  detectedVersion: string | null;
  detectionMessage: string | null;
  verificationGuidance: string;
  reloadGuidance: string;
  skillDirectory: string;
  skillDirectoryShared: boolean;
}>;

export type CatalogComponent = Readonly<{
  id: string;
  /** `skill` or `mcpServer`. */
  kind: string;
  description: string;
  manualInvocation: boolean;
  status: ItemStatus;
  requiresApproval: boolean;
  /** Target ids the person kept this component out of. */
  excludedApps: Texts;
}>;

/** An environment variable an MCP server reads: whether it is set, never its value. */
export type EnvVar = Readonly<{ name: string; isSet: boolean; required: boolean; secret: boolean; description: string | null; helpUrl: string | null }>;

/** One MCP server as the approval prompt shows it. */
export type Connector = Readonly<{
  componentId: string;
  name: string;
  /** `stdio`, `streamable-http` or `sse`. */
  transport: string;
  url: string | null;
  command: string | null;
  /** `negotiate` or `entra` for a remote server that signs in as the person. */
  auth: string | null;
  summary: string;
  detail: string;
  environment: readonly EnvVar[];
  /** `uv`, `node` or `docker`. */
  runtime: string | null;
  missingProgram: string | null;
  trustTier: TrustTier;
  apps: Texts;
  /** The apps it is in now; empty until it is installed. */
  installedApps: Texts;
  changed: boolean;
}>;

export type Capability =
  | Readonly<{ level: "native" }>
  | Readonly<{ level: "losslessTranslation" }>
  | Readonly<{ level: "lossyTranslation"; losses: Texts }>
  | Readonly<{ level: "unsupported"; reason: string }>
  | Readonly<{ level: "blocked"; reason: string; requiredAction: string }>;

export type Compatibility = Readonly<{ componentId: string; targetId: string; capability: Capability }>;

export type MarketplaceMeta = Readonly<{
  publisher: string;
  publisherAccount: string;
  teamName: string | null;
  publishedAt: string | null;
  installs: number;
  activeUsers: number;
  restricted: boolean;
  /** Visible only because someone shared it with this person. */
  sharedWithYou: boolean;
}>;

export type Deprecation = Readonly<{ replacedBy: string | null; message: string | null }>;

/** Where CI built the published version from; a Git-managed package changes only through its repository. */
export type Provenance = Readonly<{ sourceRepoUrl: string | null; sourceBranch: string | null; sourcePath: string | null; sourceCommit: string | null; managedByGit: boolean }>;

export type CatalogItem = Readonly<{
  /** `namespace/package`. */
  id: string;
  namespace: string;
  packageId: string;
  name: string;
  description: string;
  kind: PackageKind;
  tags: Texts;
  /** The catalog's current version; null for a package the catalog no longer lists. */
  version: string | null;
  /** The version on this computer, `local` for a folder install. */
  installedVersion: string | null;
  pinnedVersion: string | null;
  /** `marketplace` or `local`. */
  origin: string;
  manualInvocation: boolean;
  components: readonly CatalogComponent[];
  compatibility: readonly Compatibility[];
  status: ItemStatus;
  requiresApproval: boolean;
  riskDetails: Texts;
  connectors: readonly Connector[];
  /** The archive digest an approval covers; the dialog sends back the one it showed. */
  digest: string;
  trustTier: TrustTier | null;
  deprecated: Deprecation | null;
  provenance: Provenance | null;
  marketplace: MarketplaceMeta | null;
}>;

export type ItemReference = Readonly<{ id: string; fromVersion?: string | undefined; toVersion?: string | undefined }>;
export type ItemFailure = Readonly<{ id: string; message: string }>;
/** A managed skill someone edited, put back to the published version after a backup. */
export type RestoredItem = Readonly<{ name: string; backupPaths: Texts }>;

export type AutoUpdateReport = Readonly<{
  updatedItems: readonly ItemReference[];
  failedItems: readonly ItemFailure[];
  restoredItems: readonly RestoredItem[];
  /** Display names of installed packages whose missing files the sync put back. */
  repairedItems: Texts;
  /** Display names of installed packages the sync added to newly found AI apps. */
  extendedItems: Texts;
  /** Display names of installed packages the sync took out of AI apps no longer found, or kept out. */
  releasedItems: Texts;
  /** A pulled package still in an app whose settings file was busy or damaged: why, one line each. */
  stillPulled: Texts;
  /** Display names of packages the sync uninstalled because their publisher or an admin pulled them. */
  removedItems: Texts;
}>;

export type TeamRef = Readonly<{ namespace: string; displayName: string; owner: boolean }>;

export type AppIdentity = Readonly<{
  account: string;
  namespace: string;
  displayName: string;
  admin: boolean;
  authMode: string;
  namespaces: Texts;
  teams: readonly TeamRef[];
  suggestionsWaiting: number;
  /** Open reports and feedback on their packages. */
  reportsWaiting: number;
  unreadNotifications: number;
}>;

/** Marketplace news that arrived since the last sync; `link` is a portal path. */
export type MarketplaceNotification = Readonly<{ id: number; kind: string; text: string; link: string | null }>;

export type Composition = Readonly<{ skills: number; mcpServers: number }>;

/** Packages people install together; `members` are canonical ids this person may see. */
export type BundleState = Readonly<{
  id: string;
  namespace: string;
  bundleId: string;
  name: string;
  description: string;
  members: Texts;
  composition: Composition;
  updatedAt: string | null;
  restricted: boolean;
  sharedWithYou: boolean;
}>;

/** A team's starter bundle, offered to its members. */
export type StarterKit = Readonly<{ namespace: string; teamName: string | null; bundle: string }>;

export type CheckStatus = "ok" | "warn" | "fail" | "skipped";

export type Remediation = { kind: "autoFixed" } | { kind: "action"; action: string } | { kind: "manual"; text: string } | null;

export type PreflightCheck = Readonly<{ id: string; group: string; title: string; status: CheckStatus; detail: string; remediation: Remediation; blocking: boolean; durationMillis: number }>;

export type PreflightReport = Readonly<{ startedAtEpochSeconds: number; durationMillis: number; blocked: boolean; authMode: string; checks: readonly PreflightCheck[] }>;

export type AppState = Readonly<{
  /** The last sync that reached the marketplace; 0 when none has yet. */
  checkedAtEpochSeconds: number;
  connectivity: Connectivity;
  syncInProgress: boolean;
  /** `state.db`'s revision when this was read; a `state-changed` event with a higher one means it is out of date. */
  stateRevision: number;
  autoUpdateReport: AutoUpdateReport;
  catalogMessage: string | null;
  items: readonly CatalogItem[];
  bundles: readonly BundleState[];
  starterKits: readonly StarterKit[];
  /** The bundle a first run offers, `namespace/bundle`. */
  onboardingBundle: string | null;
  agentProfiles: readonly AgentProfile[];
  marketplaceUrl: string | null;
  downloadUrl: string | null;
  identity: AppIdentity | null;
  preflight: PreflightReport | null;
  notifications: readonly MarketplaceNotification[];
  /** The app's log file, for "Open log". */
  logPath: string | null;
}>;

/** `warnings` names AI apps a package skipped; the backend leaves it out when there are none. */
export type OperationOutcome = Readonly<{ backupPaths: Texts; warnings: Texts }>;

export type BulkAction = "install" | "replace" | "uninstall";
export type BulkPlanEntry = Readonly<{ id: string; status: ItemStatus; willRun: boolean }>;
export type ItemsPlan = Readonly<{ action: BulkAction; entries: readonly BulkPlanEntry[] }>;
export type BulkFailure = Readonly<{ id: string; message: string }>;
export type BulkResult = Readonly<{ completed: Texts; failures: readonly BulkFailure[]; backupPaths: Texts }>;

/** What a Claude Cowork export wrote. */
export type CoworkSummary = Readonly<{ path: string; skills: Texts; mcpServers: Texts }>;

/** What **Test connection** found. It names missing variables, never their values. */
export type McpTestReport = Readonly<{
  ok: boolean;
  transport: string;
  httpStatus: number | null;
  /** `auth_401`, `forbidden_403`, `timeout`, `http_5xx`, `rpc_error`, `proxy_error`, … */
  errorKind: string | null;
  missingEnv: Texts;
  missingRuntime: string | null;
  serverName: string | null;
  toolCount: number | null;
  message: string;
}>;

/**
 * A command rejects with a typed error the backend classifies. The kind says
 * what the app can do about it on its own.
 */
export const IPC_ERROR_KINDS = ["offline", "locked", "retryable", "needsUser", "bug"] as const;
export type IpcErrorKind = (typeof IPC_ERROR_KINDS)[number];
export type IpcError = Readonly<{ kind: IpcErrorKind; message: string; detail?: string | undefined }>;

export type ScheduledSync = Readonly<{ kind: "updated"; state: AppState }> | Readonly<{ kind: "failed"; error: IpcError }>;

/** An `agent-plugins://` link the app was opened with. */
export type DeepLink = Readonly<{ kind: "install" | "open"; namespace: string; id: string; component: string | null }>;
