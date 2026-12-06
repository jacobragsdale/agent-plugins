import { z } from "zod";

/**
 * One malformed element must not hide the whole window, so these arrays keep
 * every element that parses and log the rest. Everything else at the IPC
 * boundary uses `z.object`, which ignores fields a newer backend adds.
 */
function tolerantArray<T extends z.ZodType>(element: T, label: string): z.ZodType<readonly z.output<T>[]> {
  return z.array(z.unknown()).transform((values) =>
    values.flatMap((value) => {
      const parsed = element.safeParse(value);
      if (parsed.success) {
        return [parsed.data];
      }
      console.warn(`Agent Plugins skipped a ${label} it could not read.`, z.prettifyError(parsed.error), value);
      return [];
    })
  );
}

const text = z.string().min(1);
const texts = z.array(text).readonly();
const count = z.number().int().nonnegative();

export const itemStatusSchema = z.enum(["available", "installed", "updateAvailable", "removed", "conflict", "partiallyInstalled", "missing"]);
export const connectivitySchema = z.enum(["online", "offline", "degraded"]);
export const packageKindSchema = z.enum(["skill", "mcp", "mixed"]);
/**
 * How far an MCP server reaches, as the marketplace classified it. A tier
 * this window doesn't know reads as `local`, the most careful copy, rather
 * than dropping the package.
 */
export const trustTierSchema = z.enum(["internal-remote", "external-remote", "local"]).catch("local");
export const targetIdSchema = z.enum(["github-copilot", "cursor", "claude-code", "claude-desktop", "opencode", "pi", "codex", "chatgpt", "grok-build"]);
export const agentProfileSchema = z
  .object({
    targetId: targetIdSchema,
    displayName: text,
    /** Claude Desktop / Cowork, Cursor, Grok Build, and GitHub Copilot; the rest sit under "More apps". */
    tier1: z.boolean(),
    enabled: z.boolean(),
    scopes: texts,
    dialectId: text,
    detected: z.boolean(),
    detectedVersion: text.nullable(),
    detectionMessage: text.nullable(),
    verificationGuidance: text,
    reloadGuidance: text,
    skillDirectory: text,
    skillDirectoryShared: z.boolean()
  })
  .readonly();
export const componentSchema = z
  .object({
    id: text,
    /** `skill` or `mcpServer`. */
    kind: text,
    description: text,
    manualInvocation: z.boolean(),
    status: itemStatusSchema,
    requiresApproval: z.boolean(),
    /** Target ids the person kept this component out of. */
    excludedApps: texts
  })
  .readonly();
/** An environment variable an MCP server reads: whether it is set, never its value. */
export const envVarSchema = z.object({ name: text, isSet: z.boolean(), required: z.boolean(), secret: z.boolean(), description: text.nullable(), helpUrl: text.nullable() }).readonly();
/** One MCP server as the approval prompt shows it. */
export const connectorSchema = z
  .object({
    componentId: text,
    name: text,
    /** `stdio`, `streamable-http` or `sse`. */
    transport: text,
    url: text.nullable(),
    command: text.nullable(),
    /** `negotiate` or `entra` for a remote server that signs in as the person. */
    auth: text.nullable(),
    summary: text,
    detail: text,
    environment: z.array(envVarSchema).readonly(),
    /** `uv`, `node` or `docker`. */
    runtime: text.nullable(),
    missingProgram: text.nullable(),
    trustTier: trustTierSchema,
    apps: texts,
    /** The apps it is in now; empty until it is installed. */
    installedApps: texts,
    changed: z.boolean()
  })
  .readonly();
export const capabilitySchema = z.discriminatedUnion("level", [
  z.object({ level: z.literal("native") }).readonly(),
  z.object({ level: z.literal("losslessTranslation") }).readonly(),
  z.object({ level: z.literal("lossyTranslation"), losses: texts }).readonly(),
  z.object({ level: z.literal("unsupported"), reason: text }).readonly(),
  z.object({ level: z.literal("blocked"), reason: text, requiredAction: text }).readonly()
]);
export const compatibilitySchema = z.object({ componentId: text, targetId: text, capability: capabilitySchema }).readonly();
export const marketplaceMetaSchema = z
  .object({
    publisher: text,
    publisherAccount: text,
    teamName: text.nullable(),
    publishedAt: text.nullable(),
    installs: count,
    activeUsers: count,
    restricted: z.boolean(),
    /** Visible only because someone shared it with this person. */
    sharedWithYou: z.boolean()
  })
  .readonly();
export const deprecationSchema = z.object({ replacedBy: text.nullable(), message: text.nullable() }).readonly();
/** Where CI built the published version from; a Git-managed package changes only through its repository. */
export const provenanceSchema = z
  .object({ sourceRepoUrl: text.nullable(), sourceBranch: text.nullable(), sourcePath: text.nullable(), sourceCommit: text.nullable(), managedByGit: z.boolean() })
  .readonly();
export const itemSchema = z
  .object({
    /** `namespace/package`. */
    id: z.string().min(3),
    namespace: text,
    packageId: text,
    name: text,
    description: text,
    kind: packageKindSchema,
    tags: texts,
    /** The catalog's current version; null for a package the catalog no longer lists. */
    version: text.nullable(),
    /** The version on this computer, `local` for a folder install. */
    installedVersion: text.nullable(),
    pinnedVersion: text.nullable(),
    /** `marketplace` or `local`. */
    origin: text,
    manualInvocation: z.boolean(),
    components: z.array(componentSchema).readonly(),
    compatibility: z.array(compatibilitySchema).readonly(),
    status: itemStatusSchema,
    requiresApproval: z.boolean(),
    riskDetails: texts,
    connectors: z.array(connectorSchema).readonly(),
    /** The archive digest an approval covers; the dialog sends back the one it showed. */
    digest: z.string(),
    trustTier: trustTierSchema.nullable(),
    deprecated: deprecationSchema.nullable(),
    provenance: provenanceSchema.nullable(),
    marketplace: marketplaceMetaSchema.nullable()
  })
  .readonly();
export const itemReferenceSchema = z.object({ id: text, fromVersion: text.optional(), toVersion: text.optional() }).readonly();
export const itemFailureSchema = z.object({ id: text, message: text }).readonly();
/** A managed skill someone edited, put back to the published version after a backup. */
export const restoredItemSchema = z.object({ name: text, backupPaths: texts }).readonly();
export const autoUpdateReportSchema = z
  .object({
    updatedItems: z.array(itemReferenceSchema).readonly(),
    failedItems: z.array(itemFailureSchema).readonly(),
    restoredItems: z.array(restoredItemSchema).readonly(),
    /** Display names of installed packages whose missing files the sync put back. */
    repairedItems: texts,
    /** Display names of installed packages the sync added to newly found AI apps. */
    extendedItems: texts,
    /** Display names of installed packages the sync took out of AI apps no longer found, or kept out. */
    releasedItems: texts,
    /** A pulled package still in an app whose settings file was busy or damaged: why, one line each. */
    stillPulled: texts,
    /** Display names of packages the sync uninstalled because their publisher or an admin pulled them. */
    removedItems: texts
  })
  .readonly();
export const teamRefSchema = z.object({ namespace: text, displayName: text, owner: z.boolean() }).readonly();
export const identitySchema = z
  .object({
    account: text,
    namespace: text,
    displayName: text,
    admin: z.boolean(),
    authMode: text,
    namespaces: texts,
    teams: z.array(teamRefSchema).readonly(),
    suggestionsWaiting: count,
    /** Open reports and feedback on their packages. */
    reportsWaiting: count,
    unreadNotifications: count
  })
  .readonly();
/** Marketplace news that arrived since the last sync; `link` is a portal path. */
export const notificationSchema = z.object({ id: count, kind: z.string(), text, link: text.nullable() }).readonly();
export const compositionSchema = z.object({ skills: count, mcpServers: count }).readonly();
/** Packages people install together; `members` are canonical ids this person may see. */
export const bundleStateSchema = z
  .object({
    id: z.string().min(3),
    namespace: text,
    bundleId: text,
    name: text,
    description: z.string(),
    members: z.array(z.string().min(3)).readonly(),
    composition: compositionSchema,
    updatedAt: text.nullable(),
    restricted: z.boolean(),
    sharedWithYou: z.boolean()
  })
  .readonly();
/** A team's starter bundle, offered to its members. */
export const starterKitSchema = z.object({ namespace: text, teamName: text.nullable(), bundle: z.string().min(3) }).readonly();
export const checkStatusSchema = z.enum(["ok", "warn", "fail", "skipped"]);
export const remediationSchema = z
  .discriminatedUnion("kind", [z.object({ kind: z.literal("autoFixed") }), z.object({ kind: z.literal("action"), action: text }), z.object({ kind: z.literal("manual"), text })])
  .nullable();
export const preflightCheckSchema = z
  .object({ id: text, group: text, title: text, status: checkStatusSchema, detail: z.string(), remediation: remediationSchema, blocking: z.boolean(), durationMillis: count })
  .readonly();
export const preflightReportSchema = z
  .object({ startedAtEpochSeconds: count, durationMillis: count, blocked: z.boolean(), authMode: text, checks: z.array(preflightCheckSchema).readonly() })
  .readonly();
export const appStateSchema = z
  .object({
    /** The last sync that reached the marketplace; 0 when none has yet. */
    checkedAtEpochSeconds: count,
    connectivity: connectivitySchema,
    syncInProgress: z.boolean(),
    /** `state.db`'s revision when this was read; a `state-changed` event with a higher one means it is out of date. */
    stateRevision: count,
    autoUpdateReport: autoUpdateReportSchema,
    catalogMessage: text.nullable(),
    items: tolerantArray(itemSchema, "package"),
    bundles: tolerantArray(bundleStateSchema, "bundle"),
    starterKits: tolerantArray(starterKitSchema, "starter kit"),
    /** The bundle a first run offers, `namespace/bundle`. */
    onboardingBundle: text.nullable(),
    agentProfiles: z.array(agentProfileSchema).readonly(),
    marketplaceUrl: text.nullable(),
    downloadUrl: text.nullable(),
    identity: identitySchema.nullable(),
    preflight: preflightReportSchema.nullable(),
    notifications: tolerantArray(notificationSchema, "notification"),
    /** The app's log file, for "Open log". */
    logPath: text.nullable()
  })
  .readonly();
/** `warnings` names AI apps a package skipped; the backend leaves it out when there are none. */
export const operationOutcomeSchema = z.object({ backupPaths: texts, warnings: texts.default([]) }).readonly();
export const bulkActionSchema = z.enum(["install", "replace", "uninstall"]);
export const bulkPlanEntrySchema = z.object({ id: text, status: itemStatusSchema, willRun: z.boolean() }).readonly();
export const itemsPlanSchema = z.object({ action: bulkActionSchema, entries: z.array(bulkPlanEntrySchema).readonly() }).readonly();
export const bulkFailureSchema = z.object({ id: text, message: text }).readonly();
export const bulkResultSchema = z.object({ completed: texts, failures: z.array(bulkFailureSchema).readonly(), backupPaths: texts }).readonly();
/** What a Claude Cowork export wrote. */
export const coworkSummarySchema = z.object({ path: text, skills: z.array(z.string()).readonly(), mcpServers: z.array(z.string()).readonly() }).readonly();
/** What **Test connection** found. It names missing variables, never their values. */
export const mcpTestReportSchema = z
  .object({
    ok: z.boolean(),
    transport: z.string(),
    httpStatus: z.number().int().nullable(),
    /** `auth_401`, `forbidden_403`, `timeout`, `http_5xx`, `rpc_error`, `proxy_error`, … */
    errorKind: text.nullable(),
    missingEnv: texts,
    missingRuntime: text.nullable(),
    serverName: text.nullable(),
    toolCount: count.nullable(),
    message: z.string()
  })
  .readonly();
/**
 * A command rejects with a typed error the backend classifies. The kind says
 * what the app can do about it on its own.
 */
export const ipcErrorKindSchema = z.enum(["offline", "locked", "retryable", "needsUser", "bug"]);
export const ipcErrorSchema = z.object({ kind: ipcErrorKindSchema, message: text, detail: text.optional() }).readonly();
export const scheduledSyncSchema = z.union([z.object({ kind: z.literal("updated"), state: appStateSchema }).readonly(), z.object({ kind: z.literal("failed"), error: ipcErrorSchema }).readonly()]);
/** The `state-changed` event's payload: `state.db`'s new revision. */
export const stateRevisionSchema = count;
export const cachedStateSchema = appStateSchema.nullable();
export const unitSchema = z.null();

/** An `agent-plugins://` link the app was opened with. */
export const deepLinkSchema = z.object({ kind: z.enum(["install", "open"]), namespace: text, id: text, component: text.nullable() }).readonly();
export const pendingLinkSchema = deepLinkSchema.nullable();

export type AppState = z.infer<typeof appStateSchema>;
export type CatalogItem = z.infer<typeof itemSchema>;
export type CatalogComponent = CatalogItem["components"][number];
export type Connector = z.infer<typeof connectorSchema>;
export type EnvVar = z.infer<typeof envVarSchema>;
export type TrustTier = z.infer<typeof trustTierSchema>;
export type PackageKind = z.infer<typeof packageKindSchema>;
export type MarketplaceNotification = z.infer<typeof notificationSchema>;
export type ItemStatus = z.infer<typeof itemStatusSchema>;
export type IpcErrorKind = z.infer<typeof ipcErrorKindSchema>;
export type Connectivity = z.infer<typeof connectivitySchema>;
export type OperationOutcome = z.infer<typeof operationOutcomeSchema>;
export type BulkAction = z.infer<typeof bulkActionSchema>;
export type BulkPlanEntry = z.infer<typeof bulkPlanEntrySchema>;
export type BulkResult = z.infer<typeof bulkResultSchema>;
export type AgentProfile = z.infer<typeof agentProfileSchema>;
export type TargetId = z.infer<typeof targetIdSchema>;
export type AppIdentity = z.infer<typeof identitySchema>;
export type BundleState = z.infer<typeof bundleStateSchema>;
export type StarterKit = z.infer<typeof starterKitSchema>;
export type DeepLink = z.infer<typeof deepLinkSchema>;
export type CheckStatus = z.infer<typeof checkStatusSchema>;
export type PreflightCheck = z.infer<typeof preflightCheckSchema>;
export type PreflightReport = z.infer<typeof preflightReportSchema>;
export type CoworkSummary = z.infer<typeof coworkSummarySchema>;
export type McpTestReport = z.infer<typeof mcpTestReportSchema>;
