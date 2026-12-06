import { HttpClient, HttpErrorResponse } from "@angular/common/http";
import { Injectable, inject } from "@angular/core";
import type { Observable } from "rxjs";
import { firstValueFrom } from "rxjs";
import { z } from "zod";

// Every response is parsed from `unknown` here, against the shapes in server/openapi.json. The V2 API only
// ever adds fields, so objects keep the fields the portal reads and drop the rest: a server that adds a
// field never breaks a page, while a missing or mistyped field still fails at this boundary.

const timestamp = z.iso.datetime({ offset: true });
const stringList = z.array(z.string()).readonly();
const counts = z.record(z.string(), z.number().int()).readonly();

export const laneSchema = z.enum(["official", "team", "personal"]);
export type Lane = z.infer<typeof laneSchema>;

/** A space is public or private; a package or bundle may also follow its space ("inherit"). */
export const visibilitySchema = z.enum(["inherit", "public", "private"]);
export type Visibility = z.infer<typeof visibilitySchema>;
export const effectiveSchema = z.enum(["public", "private"]);

const publisherSchema = z.object({ account: z.string(), displayName: z.string() }).readonly();

// Health is the first call every page makes, so a field a newer server adds must not break sign-in.
export const healthSchema = z
  .object({ serverVersion: z.string(), minimumClientVersion: z.string(), latestClientVersion: z.string(), environment: z.string(), authSchemes: stringList, adGroups: z.boolean() })
  .readonly();
export type Health = z.infer<typeof healthSchema>;

/** The desktop app's latest heartbeat: its version and the packages installed on that PC. */
export const appSchema = z.object({ version: z.string(), os: z.string(), environment: z.string().nullable(), lastSeenAt: timestamp, installed: stringList }).readonly();
export type AppInfo = z.infer<typeof appSchema>;

/** A V2 team role: owners run the team, publishers publish and answer feedback, members install what it keeps private. */
export const teamRoleV2Schema = z.enum(["owner", "publisher", "member"]);
export type TeamRole = z.infer<typeof teamRoleV2Schema>;

export const meSchema = z
  .object({
    account: z.string(),
    namespace: z.string(),
    displayName: z.string(),
    namespaces: stringList,
    admin: z.boolean(),
    groups: stringList,
    teams: z.array(z.object({ namespace: z.string(), displayName: z.string(), role: teamRoleV2Schema }).readonly()).readonly(),
    /** Open problem reports on packages in the caller's namespaces. */
    reportsWaiting: z.number().int(),
    /** Open feedback on packages in the caller's namespaces. */
    openFeedback: z.number().int(),
    unreadNotifications: z.number().int(),
    app: appSchema.nullable()
  })
  .readonly();
export type Me = z.infer<typeof meSchema>;

export const transportSchema = z.enum(["stdio", "streamable-http", "sse"]);
export type Transport = z.infer<typeof transportSchema>;
export const mcpAuthSchema = z.enum(["none", "negotiate", "entra"]);
export type McpAuth = z.infer<typeof mcpAuthSchema>;
export const runtimeSchema = z.enum(["uv", "node", "docker"]);
export type Runtime = z.infer<typeof runtimeSchema>;

/** How risky an MCP server is, which the server works out: an allowlisted internal URL, any other URL, or a program on the PC. */
export const trustTierSchema = z.enum(["internal-remote", "external-remote", "local"]);
export type TrustTier = z.infer<typeof trustTierSchema>;

/** An environment variable an MCP server reads, with what its publisher said about it. */
export const mcpEnvSchema = z.object({ name: z.string(), required: z.boolean(), secret: z.boolean(), description: z.string().nullish(), helpUrl: z.string().nullish() }).readonly();
export type McpEnv = z.infer<typeof mcpEnvSchema>;

/** What one MCP server runs or connects to, read from its mcp.json when it was published. */
export const mcpFactsSchema = z
  .object({
    name: z.string(),
    transport: transportSchema,
    url: z.string().nullable(),
    command: z.string().nullable(),
    args: stringList,
    auth: mcpAuthSchema.nullable(),
    runtime: runtimeSchema.nullable(),
    headerNames: stringList,
    env: z.array(mcpEnvSchema).readonly()
  })
  .readonly();
export type McpFacts = z.infer<typeof mcpFactsSchema>;

export const packageKindSchema = z.enum(["skill", "mcp", "mixed"]);
export type PackageKind = z.infer<typeof packageKindSchema>;

/** Where a Git-managed package comes from; the portal links to the folder and doesn't edit it. */
export const provenanceSchema = z
  .object({ sourceRepoUrl: z.string().nullable(), sourceBranch: z.string().nullable(), sourcePath: z.string().nullable(), sourceCommit: z.string().nullable(), managedByGit: z.boolean() })
  .readonly();
export type Provenance = z.infer<typeof provenanceSchema>;

export const deprecationSchema = z.object({ replacedBy: z.string().nullable(), message: z.string().nullable() }).readonly();
export type Deprecation = z.infer<typeof deprecationSchema>;

export const componentSchema = z.object({ kind: z.enum(["skill", "mcp"]), name: z.string(), description: z.string().nullable(), transport: transportSchema.nullable() }).readonly();
export type PackageComponent = z.infer<typeof componentSchema>;

/** One package in `GET /api/v2/catalog`: a Skill, an MCP Server, or both, at its live approved version. */
const catalogPackageShape = z.object({
  id: z.string(),
  namespace: z.string(),
  packageId: z.string(),
  kind: packageKindSchema,
  name: z.string(),
  description: z.string(),
  version: z.string(),
  archiveDigest: z.string(),
  archiveUrl: z.string(),
  tags: stringList,
  publisher: publisherSchema,
  /** The team that owns the namespace; null for official and personal namespaces. */
  teamName: z.string().nullable(),
  components: z.array(componentSchema).readonly(),
  mcpServers: z.array(mcpFactsSchema).readonly(),
  trustTier: trustTierSchema.nullable(),
  provenance: provenanceSchema.nullable(),
  deprecated: deprecationSchema.nullable(),
  installs: z.number().int(),
  activeUsers: z.number().int(),
  publishedAt: timestamp,
  restricted: z.boolean(),
  sharedWithYou: z.boolean(),
  hasScripts: z.boolean().default(false)
});
export const catalogPackageSchema = catalogPackageShape.readonly();
export type CatalogPackage = z.infer<typeof catalogPackageSchema>;

/** Approval belongs to one version: while a new one waits, the approved one stays live. */
export const approvalSchema = z.enum(["approved", "pending", "rejected", "not-required"]);
export type Approval = z.infer<typeof approvalSchema>;

export const versionSchema = z
  .object({
    version: z.string(),
    publishedAt: timestamp,
    approval: approvalSchema,
    yanked: z.boolean(),
    /** An admin deleted its files for good; it stays listed so its number isn't reused. */
    purged: z.boolean(),
    archiveDigest: z.string(),
    sizeBytes: z.number().int(),
    publishedBy: z.string(),
    changelog: z.string().nullable(),
    trustTier: trustTierSchema.nullable(),
    /** Why an admin declined its MCP servers. */
    reviewNote: z.string().nullable(),
    provenance: provenanceSchema.nullable()
  })
  .readonly();
export type PackageVersion = z.infer<typeof versionSchema>;

/**
 * `GET /api/v2/packages/{ns}/{pkg}`: the catalog entry (at the live version, if any), every version with its
 * approval, feedback counts, the first skill's SKILL.md, and what its owners manage.
 */
export const packageSchema = catalogPackageShape
  .extend({
    /** The live version; null while every version is withdrawn or waiting. */
    version: z.string().nullable(),
    archiveDigest: z.string().nullable(),
    archiveUrl: z.string().nullable(),
    publishedAt: timestamp.nullable(),
    versions: z.array(versionSchema).readonly(),
    feedback: z.object({ open: z.number().int(), resolved: z.number().int() }).readonly(),
    readme: z.string().nullable(),
    lane: laneSchema,
    owned: z.boolean(),
    managedByGit: z.boolean(),
    visibility: visibilitySchema,
    effective: effectiveSchema,
    revoked: z.boolean(),
    /** An admin pulled it, so only an admin can restore it. */
    revokedByAdmin: z.boolean(),
    createdAt: timestamp
  })
  .readonly();
export type PackageDetail = z.infer<typeof packageSchema>;

export const feedbackKindSchema = z.enum(["bug", "improvement"]);
export type FeedbackKind = z.infer<typeof feedbackKindSchema>;
export const feedbackStatusSchema = z.enum(["open", "resolved"]);
export type FeedbackStatus = z.infer<typeof feedbackStatusSchema>;

/** What the CLI attaches to feedback: never code, paths, or secrets. A field of an unexpected type reads as absent. */
const contextText = z.string().nullish().catch(null);
export const feedbackContextSchema = z
  .object({
    version: contextText,
    app: contextText,
    os: contextText,
    clientVersion: contextText,
    mcpTest: z
      .object({ ok: z.boolean(), errorKind: contextText, httpStatus: z.number().int().nullish().catch(null), missingRuntime: contextText })
      .readonly()
      .nullish()
      .catch(null)
  })
  .readonly();
export type FeedbackContext = z.infer<typeof feedbackContextSchema>;

export const feedbackSchema = z
  .object({
    id: z.number().int(),
    /** `ns/pkg`. */
    packageId: z.string(),
    kind: feedbackKindSchema,
    text: z.string(),
    context: feedbackContextSchema,
    status: feedbackStatusSchema,
    submittedBy: z.string(),
    submittedByName: z.string(),
    createdAt: timestamp,
    resolvedAt: timestamp.nullable(),
    resolvedBy: z.string().nullable()
  })
  .readonly();
export type Feedback = z.infer<typeof feedbackSchema>;

/** A page of a team's feedback inbox; `nextBefore` is null on the last page. */
export const feedbackPageSchema = z.object({ items: z.array(feedbackSchema).readonly(), nextBefore: z.number().int().nullable() }).readonly();
export type FeedbackPage = z.infer<typeof feedbackPageSchema>;

/** How many items a team's feedback inbox loads at a time. */
const teamFeedbackPage = 50;

export const tokenScopeSchema = z.enum(["publish", "read"]);
export type TokenScope = z.infer<typeof tokenScopeSchema>;

/** A team's CI token as listed: never the secret. */
export const tokenSchema = z
  .object({
    id: z.number().int(),
    name: z.string(),
    prefix: z.string(),
    scope: tokenScopeSchema,
    namespace: z.string(),
    /** A read token limited to one bundle, as `ns/id`. */
    bundle: z.string().nullable(),
    createdBy: z.string(),
    createdAt: timestamp,
    expiresAt: timestamp.nullable(),
    revokedAt: timestamp.nullable(),
    lastUsedAt: timestamp.nullable()
  })
  .readonly();
export type Token = z.infer<typeof tokenSchema>;

/** A token just created: the only time its secret is shown. */
export const createdTokenSchema = z
  .object({
    id: z.number().int(),
    token: z.string(),
    name: z.string(),
    prefix: z.string(),
    scope: tokenScopeSchema,
    namespace: z.string(),
    bundle: z.string().nullable(),
    expiresAt: timestamp.nullable()
  })
  .readonly();
export type CreatedToken = z.infer<typeof createdTokenSchema>;

export const accessCheckSchema = z.object({ warnings: z.array(z.object({ member: z.string(), reason: z.string() }).readonly()).readonly() }).readonly();
export type AccessWarning = AccessCheck["warnings"][number];
export type AccessCheck = z.infer<typeof accessCheckSchema>;

export const compositionSchema = z.object({ skills: z.number().int(), mcpServers: z.number().int() }).readonly();
export type Composition = z.infer<typeof compositionSchema>;

const catalogBundleSchema = z
  .object({
    id: z.string(),
    namespace: z.string(),
    bundleId: z.string(),
    name: z.string(),
    description: z.string(),
    members: stringList,
    composition: compositionSchema,
    restricted: z.boolean(),
    sharedWithYou: z.boolean(),
    updatedAt: timestamp
  })
  .readonly();

export const starterKitSchema = z.object({ namespace: z.string(), teamName: z.string(), bundle: z.string() }).readonly();
export type StarterKit = z.infer<typeof starterKitSchema>;

export const catalogSchema = z
  .object({
    generatedAt: timestamp,
    packages: z.array(catalogPackageSchema).readonly(),
    bundles: z.array(catalogBundleSchema).readonly(),
    /** Bundles pinned by the caller's teams, recommended at the top for members. */
    starterKits: z.array(starterKitSchema).readonly(),
    /** The `official` bundle offered to people who are just starting. */
    onboardingBundle: z.string().nullable(),
    revoked: stringList
  })
  .readonly()
  // The server names a bundle's team only through its packages and starter kits, so the portal joins them here.
  .transform((catalog) => {
    const teams = new Map<string, string>([
      ...catalog.packages.flatMap((item) => (item.teamName === null ? [] : [[item.namespace, item.teamName] as const])),
      ...catalog.starterKits.map((kit) => [kit.namespace, kit.teamName] as const)
    ]);
    return { ...catalog, bundles: catalog.bundles.map((bundle) => ({ ...bundle, teamName: teams.get(bundle.namespace) ?? null })) };
  });
export type Catalog = z.infer<typeof catalogSchema>;
/** A bundle in the catalog, with the name of the team that owns its namespace (null for official and personal ones). */
export type CatalogBundle = Catalog["bundles"][number];

/** A namespace the caller publishes to; `role` is owner for their own, the teams they own, and `official` for admins. */
export const spaceSchema = z.object({ namespace: z.string(), displayName: z.string(), lane: laneSchema, visibility: visibilitySchema, role: z.enum(["owner", "member"]) }).readonly();
export type Space = z.infer<typeof spaceSchema>;

export const bundleSchema = z
  .object({
    id: z.string(),
    namespace: z.string(),
    bundleId: z.string(),
    name: z.string(),
    description: z.string(),
    members: stringList,
    hiddenMembers: z.number().int(),
    publisher: publisherSchema,
    lane: laneSchema,
    updatedAt: timestamp,
    updatedBy: z.string(),
    owned: z.boolean(),
    visibility: visibilitySchema,
    effective: effectiveSchema,
    /** Its audience may install the items its own team keeps private. */
    grantTeamItems: z.boolean()
  })
  .readonly();
export type Bundle = z.infer<typeof bundleSchema>;

/** A package on the caller's dashboard: its newest version and whether that version waits for review. */
export const myPackageSchema = z
  .object({
    id: z.string(),
    namespace: z.string(),
    packageId: z.string(),
    name: z.string(),
    liveVersion: z.string().nullable(),
    approval: approvalSchema.nullable(),
    revoked: z.boolean(),
    managedByGit: z.boolean(),
    deprecated: z.boolean(),
    visibility: visibilitySchema,
    effective: effectiveSchema,
    installs: z.number().int(),
    activeUsers: z.number().int(),
    updatedAt: timestamp
  })
  .readonly();
export type MyPackage = z.infer<typeof myPackageSchema>;

export const mineSchema = z.object({ spaces: z.array(spaceSchema).readonly(), packages: z.array(myPackageSchema).readonly(), bundles: z.array(bundleSchema).readonly() }).readonly();
export type Mine = z.infer<typeof mineSchema>;

export const packageFileSchema = z.object({ path: z.string(), size: z.number().int() }).readonly();
export type PackageFile = z.infer<typeof packageFileSchema>;
const fileListSchema = z.array(packageFileSchema).readonly();

export const publishedSchema = z
  .object({
    id: z.string(),
    namespace: z.string(),
    packageId: z.string(),
    version: z.string(),
    archiveDigest: z.string(),
    sizeBytes: z.number().int(),
    publishedBy: z.string(),
    publishedAt: timestamp,
    componentKinds: stringList,
    tags: stringList,
    approval: approvalSchema,
    trustTier: trustTierSchema.nullable(),
    waitingForPublicReview: z.boolean(),
    warnings: stringList
  })
  .readonly();
export type Published = z.infer<typeof publishedSchema>;

/** A publish checked but not committed: each file against the live version, and anything worth knowing. */
export const dryRunSchema = z
  .object({
    version: z.string(),
    componentKinds: stringList,
    sizeBytes: z.number().int(),
    tags: stringList,
    approval: approvalSchema,
    trustTier: trustTierSchema.nullable(),
    warnings: stringList,
    files: z.array(z.object({ path: z.string(), status: z.enum(["new", "changed", "removed", "same"]) }).readonly()).readonly()
  })
  .readonly();
export type DryRun = z.infer<typeof dryRunSchema>;

export const statsSchema = z
  .object({
    id: z.string(),
    installs: z.number().int(),
    activeUsers: z.number().int(),
    installsByDay: z.array(z.object({ day: z.iso.date(), count: z.number().int() }).readonly()).readonly(),
    agentMix: counts
  })
  .readonly();
export type PackageStats = z.infer<typeof statsSchema>;

const personSchema = z.object({ account: z.string(), displayName: z.string() }).readonly();
export type Person = z.infer<typeof personSchema>;
const teamNameSchema = z.object({ namespace: z.string(), displayName: z.string() }).readonly();
export type TeamName = z.infer<typeof teamNameSchema>;

export const shareSchema = z
  .object({ target: z.string(), visibility: visibilitySchema, effective: effectiveSchema, users: z.array(personSchema).readonly(), teams: z.array(teamNameSchema).readonly(), groups: stringList })
  .readonly();
export type Share = z.infer<typeof shareSchema>;

/** What a share saves: the lists replace the stored ones. */
export interface ShareUpdate {
  readonly visibility: Visibility;
  readonly users: readonly string[];
  readonly teams: readonly string[];
  readonly groups: readonly string[];
}

/** The caller's role in a team; an admin who isn't a member reads `admin`. */
export const teamRoleSchema = z.enum(["owner", "publisher", "member", "admin"]);
export const teamSummarySchema = z.object({ namespace: z.string(), displayName: z.string(), visibility: visibilitySchema, role: teamRoleSchema, memberCount: z.number().int() }).readonly();
export type TeamSummary = z.infer<typeof teamSummarySchema>;

export const memberSchema = z.object({ account: z.string(), displayName: z.string(), role: teamRoleV2Schema, joinedAt: timestamp }).readonly();
export type Member = z.infer<typeof memberSchema>;

/** An AD or Entra group whose members all get a role on the team. */
export const groupBindingSchema = z.object({ group: z.string(), role: teamRoleV2Schema, addedBy: z.string(), addedAt: timestamp }).readonly();
export type GroupBinding = z.infer<typeof groupBindingSchema>;

export const teamSchema = z
  .object({
    namespace: z.string(),
    displayName: z.string(),
    visibility: visibilitySchema,
    role: teamRoleSchema,
    members: z.array(memberSchema).readonly(),
    groups: z.array(groupBindingSchema).readonly(),
    /** The bundle members see first, as `ns/id`. */
    starterKit: z.string().nullable()
  })
  .readonly();
export type Team = z.infer<typeof teamSchema>;

export const directorySchema = z.object({ people: z.array(personSchema).readonly(), teams: z.array(teamNameSchema).readonly() }).readonly();
export type Directory = z.infer<typeof directorySchema>;

/** A package with an MCP server that everyone could see, waiting for an admin first. */
export const publicReviewSchema = z
  .object({
    id: z.string(),
    namespace: z.string(),
    packageId: z.string(),
    name: z.string(),
    version: z.string(),
    /** The approved version people get meanwhile, if any. */
    liveVersion: z.string().nullable(),
    publishedBy: z.string(),
    publishedAt: timestamp,
    changelog: z.string().nullable(),
    componentKinds: stringList,
    mcpServers: z.array(mcpFactsSchema).readonly(),
    trustTier: trustTierSchema.nullable(),
    /** Who can see it now, in words: "Everyone", or "Private: 3 people, 1 team". */
    audience: z.string(),
    installedBase: z.number().int()
  })
  .readonly();
export type PublicReview = z.infer<typeof publicReviewSchema>;
const reviewListSchema = z.array(publicReviewSchema).readonly();

/** A problem with a package (harmful, misleading, or leaking something) for the admins; they answer it with an optional note. */
export const reportSchema = z
  .object({
    id: z.number().int(),
    account: z.string(),
    packageId: z.string(),
    reason: z.string(),
    createdAt: timestamp,
    resolvedAt: timestamp.nullable(),
    resolvedBy: z.string().nullable(),
    note: z.string().nullable()
  })
  .readonly();
export type Report = z.infer<typeof reportSchema>;
const reportListSchema = z.array(reportSchema).readonly();

export const summarySchema = z
  .object({
    activeUsers: z.object({ day: z.number().int(), week: z.number().int(), month: z.number().int() }).readonly(),
    publishers: z.number().int(),
    packages: z.number().int(),
    clientVersions: counts,
    agentMix: counts,
    /** Active PCs by environment: windows-vdi, wsl, linux-container, and so on. */
    environments: counts,
    topPackages: z.array(z.object({ id: z.string(), activeUsers: z.number().int() }).readonly()).readonly(),
    preflightFailures: counts,
    openReports: z.number().int()
  })
  .readonly();
export type Summary = z.infer<typeof summarySchema>;

export const notificationSchema = z.object({ id: z.number().int(), kind: z.string(), text: z.string(), link: z.string().nullable(), createdAt: timestamp, read: z.boolean() }).readonly();
export type Notification = z.infer<typeof notificationSchema>;
const notificationsSchema = z.object({ items: z.array(notificationSchema).readonly() }).readonly();

/** Who has a package installed, per PC, from the desktop apps' last check-ins. */
export const installRowSchema = z
  .object({ account: z.string(), device: z.string(), version: z.string().nullable(), clientVersion: z.string(), environment: z.string().nullable(), lastSeenAt: timestamp })
  .readonly();
export type InstallRow = z.infer<typeof installRowSchema>;

export const auditEntrySchema = z.object({ id: z.number().int(), at: timestamp, actor: z.string(), action: z.string(), target: z.string(), detail: z.string().nullable() }).readonly();
export type AuditEntry = z.infer<typeof auditEntrySchema>;

export const blockSchema = z.object({ account: z.string(), blockedBy: z.string(), blockedAt: timestamp, reason: z.string().nullable() }).readonly();
export type Block = z.infer<typeof blockSchema>;

/** RFC 9457 lets a problem carry extension members, so only the fields the portal reads are checked. */
const problemSchema = z
  .object({
    title: z.string(),
    detail: z.string().optional(),
    errors: z
      .array(z.object({ path: z.string(), message: z.string() }).readonly())
      .readonly()
      .optional()
  })
  .readonly();

/** A failed request, in words a publisher can act on. */
export class ApiError extends Error {
  constructor(
    public readonly status: number,
    message: string,
    public readonly details: readonly { readonly path: string; readonly message: string }[] = []
  ) {
    super(message);
    this.name = "ApiError";
  }

  public static from(error: unknown): ApiError {
    if (error instanceof ApiError) {
      return error;
    }

    if (error instanceof HttpErrorResponse) {
      const problem = problemSchema.safeParse(error.error);
      if (problem.success) {
        const { title, detail } = problem.data;
        const message = detail === undefined || title.includes(detail) ? title : `${title} ${detail}`;
        return new ApiError(error.status, message, problem.data.errors ?? []);
      }

      return new ApiError(error.status, error.status === 0 ? "The marketplace could not be reached." : `The marketplace answered ${String(error.status)}.`);
    }

    return new ApiError(0, error instanceof Error ? error.message : "Something went wrong.");
  }
}

/** One path segment, encoded, so namespaces, IDs, versions, and file paths never change the route. */
function segment(value: string): string {
  return encodeURIComponent(value);
}

function filePath(path: string): string {
  return path.split("/").map(segment).join("/");
}

/** Every authenticated route; only `/api/health` and `/metrics` sit outside it. */
const v2 = "/api/v2";

/** A Claude Cowork plugin zip (`.claude-plugin/plugin.json`, `skills/`, `.mcp.json`) of a package or a bundle. */
export function coworkExportUrl(kind: "package" | "bundle", ns: string, id: string): string {
  return `${v2}/${kind === "package" ? "packages" : "bundles"}/${segment(ns)}/${segment(id)}/export/cowork`;
}

function teamUrl(ns: string): string {
  return `${v2}/teams/${segment(ns)}`;
}

function bundleUrl(ns: string, bundleId: string): string {
  return `${v2}/bundles/${segment(ns)}/${segment(bundleId)}`;
}

export function packageUrl(ns: string, packageId: string): string {
  return `${v2}/packages/${segment(ns)}/${segment(packageId)}`;
}

/** The version's zip; the server names the download. */
export function archiveUrl(ns: string, packageId: string, version: string): string {
  return `${packageUrl(ns, packageId)}/versions/${segment(version)}/archive`;
}

/** Where a version's files are listed; each file is below it. */
export function versionFiles(ns: string, packageId: string, version: string): string {
  return `${packageUrl(ns, packageId)}/versions/${segment(version)}/files`;
}

export function fileUrl(files: string, path: string): string {
  return `${files}/${filePath(path)}`;
}

export function installsUrl(ns: string, packageId: string): string {
  return `${v2}/admin/packages/${segment(ns)}/${segment(packageId)}/installs`;
}

export const auditCsvUrl = `${v2}/admin/audit?format=csv&limit=10000`;

/** What a publish sends: an archive, or files with their paths, plus the version fields. */
export interface PublishForm {
  readonly version: string;
  readonly changelog: string;
  readonly tags: readonly string[];
  readonly files: readonly { readonly path: string; readonly file: Blob }[];
  readonly archive?: Blob;
  readonly name?: string;
  readonly description?: string;
  /** Who can install it; left out, a new package follows its space and an existing one keeps its setting. */
  readonly visibility?: Visibility;
}

/** The upload part of a publish. */
function uploadBody(form: Pick<PublishForm, "files" | "archive">): FormData {
  const body = new FormData();
  if (form.archive !== undefined) {
    body.set("archive", form.archive, "upload.zip");
  }

  for (const { path, file } of form.files) {
    body.append("files", file, path.split("/").at(-1) ?? path);
    body.append("paths", path);
  }

  return body;
}

function publishBody(form: PublishForm): FormData {
  const body = uploadBody(form);
  body.set("version", form.version);
  body.set("changelog", form.changelog);
  body.set("tags", form.tags.join(","));
  for (const [key, value] of [
    ["name", form.name],
    ["description", form.description],
    ["visibility", form.visibility]
  ] as const) {
    if (value !== undefined && value.length > 0) {
      body.set(key, value);
    }
  }

  return body;
}

/** `ns`, or `ns/id` for a package or bundle, as the access routes spell it. */
function target(ns: string, id?: string): string {
  return id === undefined ? segment(ns) : `${segment(ns)}/${segment(id)}`;
}

@Injectable({ providedIn: "root" })
export class Api {
  private readonly http = inject(HttpClient);
  private catalogCache: Promise<Catalog> | null = null;

  public health(): Promise<Health> {
    return this.get("/api/health", healthSchema);
  }

  public me(): Promise<Me> {
    return this.get(`${v2}/me`, meSchema);
  }

  /** Every Skill, MCP Server, and Bundle the caller can see; one copy per page load, dropped by a change made here. */
  public catalog(): Promise<Catalog> {
    this.catalogCache ??= this.get(`${v2}/catalog`, catalogSchema).catch((error: unknown) => {
      this.catalogCache = null;
      throw error;
    });
    return this.catalogCache;
  }

  public forgetCatalog(): void {
    this.catalogCache = null;
  }

  /** Everything about one package: its facts, every version with its approval, feedback counts, and what its owners manage. */
  public package(ns: string, packageId: string): Promise<PackageDetail> {
    return this.get(packageUrl(ns, packageId), packageSchema);
  }

  /** Hides it from search and points people at `replacedBy`; `null` undoes it. */
  public setDeprecation(ns: string, packageId: string, deprecation: { readonly replacedBy?: string; readonly message?: string } | null): Promise<void> {
    const url = `${packageUrl(ns, packageId)}/deprecation`;
    return this.change(() => (deprecation === null ? this.http.delete(url) : this.http.put(url, deprecation)));
  }

  /** Lets the portal publish it again; the next CI run from its repository no longer owns it. */
  public detachGit(ns: string, packageId: string): Promise<void> {
    return this.change(() => this.http.post(`${packageUrl(ns, packageId)}/detach-git`, null));
  }

  /** Publishers and owners get every item; anyone else their own. */
  public feedback(ns: string, packageId: string): Promise<readonly Feedback[]> {
    return this.get(`${packageUrl(ns, packageId)}/feedback`, z.array(feedbackSchema).readonly());
  }

  public async sendFeedback(ns: string, packageId: string, kind: FeedbackKind, text: string, context: FeedbackContext): Promise<number> {
    const created = await this.send(() => firstValueFrom(this.http.post<unknown>(`${packageUrl(ns, packageId)}/feedback`, { kind, text, context })), z.object({ id: z.number().int() }));
    return created.id;
  }

  public setFeedbackStatus(id: number, status: FeedbackStatus): Promise<void> {
    return this.request(async () => {
      await firstValueFrom(this.http.patch(`${v2}/feedback/${String(id)}`, { status }));
    });
  }

  public mine(): Promise<Mine> {
    return this.get(`${v2}/mine`, mineSchema);
  }

  /** `files` is `versionFiles(…)`. */
  public files(files: string): Promise<readonly PackageFile[]> {
    return this.get(files, fileListSchema);
  }

  /** A text file; binary files and files over 1 MB come back as downloads, not previews. */
  public async fileText(files: string, path: string): Promise<string> {
    const response = await this.request(() => firstValueFrom(this.http.get(fileUrl(files, path), { responseType: "text", observe: "response" })));
    if (response.headers.get("Content-Type")?.startsWith("text/") !== true || response.body === null) {
      throw new ApiError(415, `${path} is not a text file.`);
    }

    return response.body;
  }

  public stats(ns: string, packageId: string): Promise<PackageStats> {
    return this.get(`${v2}/stats/packages/${segment(ns)}/${segment(packageId)}`, statsSchema);
  }

  public share(ns: string, id?: string): Promise<Share> {
    return this.get(`${v2}/access/${target(ns, id)}`, shareSchema);
  }

  public async setShare(ns: string, id: string | undefined, update: ShareUpdate): Promise<Share> {
    const saved = await this.send(() => firstValueFrom(this.http.put<unknown>(`${v2}/access/${target(ns, id)}`, update)), shareSchema);
    this.forgetCatalog();
    return saved;
  }

  public async publish(ns: string, packageId: string, form: PublishForm): Promise<Published> {
    const published = await this.send(() => firstValueFrom(this.http.post<unknown>(`${packageUrl(ns, packageId)}/versions`, publishBody(form))), publishedSchema);
    this.forgetCatalog();
    return published;
  }

  /** Runs every check a publish would, and compares the files with the live version, without publishing. */
  public checkPublish(ns: string, packageId: string, form: PublishForm): Promise<DryRun> {
    const body = publishBody(form);
    body.set("dryRun", "true");
    return this.send(() => firstValueFrom(this.http.post<unknown>(`${packageUrl(ns, packageId)}/versions`, body)), dryRunSchema);
  }

  /** Deletes a package nobody installed (admins: any package); its ID can be used again. */
  public async deletePackage(ns: string, packageId: string): Promise<void> {
    await this.request(async () => {
      await firstValueFrom(this.http.delete(packageUrl(ns, packageId)));
    });
    this.forgetCatalog();
  }

  public withdraw(ns: string, packageId: string, version: string): Promise<void> {
    return this.change(() => this.http.put(this.yankUrl(ns, packageId, version), null));
  }

  /** Undoes a withdrawal. */
  public restore(ns: string, packageId: string, version: string): Promise<void> {
    return this.change(() => this.http.delete(this.yankUrl(ns, packageId, version)));
  }

  /** Removes the package from every PC at their next check; `revoked: false` offers it again. */
  public setRevoked(ns: string, packageId: string, revoked: boolean): Promise<void> {
    const url = `${packageUrl(ns, packageId)}/revoke`;
    return this.change(() => (revoked ? this.http.put(url, null) : this.http.delete(url)));
  }

  /** Admins only: deletes a version's files for good; its number stays used. */
  public purgeVersion(ns: string, packageId: string, version: string): Promise<void> {
    return this.change(() => this.http.delete(`${v2}/admin/packages/${segment(ns)}/${segment(packageId)}/versions/${segment(version)}`));
  }

  /** A problem goes to the admins, and its owners hear of it. */
  public report(ns: string, packageId: string, reason: string): Promise<void> {
    return this.request(async () => {
      await firstValueFrom(this.http.post(`${packageUrl(ns, packageId)}/reports`, { reason }));
    });
  }

  /** What the caller reported, and what became of it. */
  public myReports(): Promise<readonly Report[]> {
    return this.get(`${v2}/reports/mine`, reportListSchema);
  }

  /** Problem reports on a package, unresolved first, for its publishers and the admins (403 for plain team members). */
  public packageReports(ns: string, packageId: string): Promise<readonly Report[]> {
    return this.get(`${packageUrl(ns, packageId)}/reports`, reportListSchema);
  }

  /** For the package's publishers and the admins; the reporter is told, with the note. */
  public resolveReport(id: number, note: string): Promise<void> {
    return this.request(async () => {
      await firstValueFrom(this.http.post(`${v2}/reports/${String(id)}/resolve`, note.length > 0 ? { note } : {}));
    });
  }

  /** Newest first, one page; `before` pages back from an id already shown. */
  public async notifications(before?: number): Promise<readonly Notification[]> {
    return (await this.get(before === undefined ? `${v2}/notifications` : `${v2}/notifications?before=${String(before)}`, notificationsSchema)).items;
  }

  /** Marks the notifications with ids from `from` to `upTo` read, the ones a page showed. */
  public markNotificationsRead(from: number, upTo: number): Promise<void> {
    return this.request(async () => {
      await firstValueFrom(this.http.post(`${v2}/notifications/read`, { from, upTo }));
    });
  }

  /** One page of feedback across a team's packages, newest first; pass the previous page's `nextBefore` for the next. */
  public teamFeedback(ns: string, status: FeedbackStatus, before: number | null = null): Promise<FeedbackPage> {
    const params = before === null ? { status, limit: teamFeedbackPage } : { status, limit: teamFeedbackPage, before };
    return this.send(() => firstValueFrom(this.http.get<unknown>(`${teamUrl(ns)}/feedback`, { params })), feedbackPageSchema);
  }

  public teams(): Promise<readonly TeamSummary[]> {
    return this.get(`${v2}/teams`, z.array(teamSummarySchema).readonly());
  }

  public team(ns: string): Promise<Team> {
    return this.get(teamUrl(ns), teamSchema);
  }

  public async createTeam(namespace: string, displayName: string, visibility: "public" | "private"): Promise<Team> {
    const result = await this.send(() => firstValueFrom(this.http.post<unknown>(`${v2}/teams`, { namespace, displayName, visibility })), teamSchema);
    this.forgetCatalog();
    return result;
  }

  public async renameTeam(ns: string, displayName: string): Promise<Team> {
    const result = await this.send(() => firstValueFrom(this.http.put<unknown>(teamUrl(ns), { displayName })), teamSchema);
    this.forgetCatalog();
    return result;
  }

  /** Removes a member; with your own account, leaves the team. */
  public removeMember(ns: string, account: string): Promise<void> {
    return this.request(async () => {
      await firstValueFrom(this.http.delete(`${teamUrl(ns)}/members`, { params: { account } }));
      this.forgetCatalog();
    });
  }

  /** Adds a member, or changes their role. */
  public setMemberRole(ns: string, account: string, role: TeamRole): Promise<void> {
    return this.change(() => this.http.put(`${teamUrl(ns)}/members`, { account, role }));
  }

  /** Gives every member of an AD or Entra group a role on the team. */
  public bindGroup(ns: string, group: string, role: TeamRole): Promise<void> {
    return this.change(() => this.http.put(`${teamUrl(ns)}/groups`, { group, role }));
  }

  public unbindGroup(ns: string, group: string): Promise<void> {
    return this.change(() => this.http.delete(`${teamUrl(ns)}/groups/${segment(group)}`));
  }

  /** The bundle the team's members see first; `null` clears it. */
  public setStarterKit(ns: string, bundle: string | null): Promise<void> {
    return this.change(() => this.http.put(`${teamUrl(ns)}/starter-kit`, { bundle }));
  }

  public tokens(ns: string): Promise<readonly Token[]> {
    return this.send(() => firstValueFrom(this.http.get<unknown>(`${v2}/tokens`, { params: { namespace: ns } })), z.array(tokenSchema).readonly());
  }

  /** The secret comes back once, here. */
  public createToken(request: { readonly namespace: string; readonly scope: TokenScope; readonly name: string; readonly bundle?: string; readonly expiresAt?: string }): Promise<CreatedToken> {
    return this.send(() => firstValueFrom(this.http.post<unknown>(`${v2}/tokens`, request)), createdTokenSchema);
  }

  public revokeToken(id: number): Promise<void> {
    return this.request(async () => {
      await firstValueFrom(this.http.delete(`${v2}/tokens/${String(id)}`));
    });
  }

  public deleteTeam(ns: string): Promise<void> {
    return this.change(() => this.http.delete(teamUrl(ns)));
  }

  public directory(query: string): Promise<Directory> {
    return this.send(() => firstValueFrom(this.http.get<unknown>(`${v2}/directory`, { params: { q: query } })), directorySchema);
  }

  public bundle(ns: string, bundleId: string): Promise<Bundle> {
    return this.get(bundleUrl(ns, bundleId), bundleSchema);
  }

  /** `grantTeamItems` lets the bundle's audience install the items its own team keeps private. */
  public async saveBundle(
    ns: string,
    bundleId: string,
    bundle: { readonly name: string; readonly description: string; readonly members: readonly string[]; readonly grantTeamItems: boolean }
  ): Promise<void> {
    await this.request(() => firstValueFrom(this.http.put<unknown>(bundleUrl(ns, bundleId), bundle)));
    this.forgetCatalog();
  }

  /** Members the bundle's audience couldn't install, such as another team's private items, before saving. */
  public bundleAccessCheck(ns: string, bundleId: string, members: readonly string[]): Promise<AccessCheck> {
    return this.send(() => firstValueFrom(this.http.get<unknown>(`${bundleUrl(ns, bundleId)}/access-check`, { params: { with: members.join(",") } })), accessCheckSchema);
  }

  public deleteBundle(ns: string, bundleId: string): Promise<void> {
    return this.change(() => this.http.delete(bundleUrl(ns, bundleId)));
  }

  public reviews(): Promise<readonly PublicReview[]> {
    return this.get(`${v2}/admin/reviews`, reviewListSchema);
  }

  /** `version` is the one the admin looked at; an approval of anything else answers 409. */
  public review(ns: string, packageId: string, decision: "approve" | "decline", note: string, version: string): Promise<void> {
    return this.request(async () => {
      await firstValueFrom(this.http.post(`${v2}/admin/reviews/${segment(ns)}/${segment(packageId)}`, { decision, note, version }));
      this.forgetCatalog();
    });
  }

  public reports(): Promise<readonly Report[]> {
    return this.get(`${v2}/admin/reports`, reportListSchema);
  }

  public summary(): Promise<Summary> {
    return this.get(`${v2}/admin/summary`, summarySchema);
  }

  /** The server's Prometheus metrics, as text; 401 when the server keeps them behind its scrape token. */
  public metrics(): Promise<string> {
    return this.request(() => firstValueFrom(this.http.get("/metrics", { responseType: "text" })));
  }

  /** Who has a package installed; `installsCsv` is the same list as a download. */
  public installs(ns: string, packageId: string): Promise<readonly InstallRow[]> {
    return this.get(installsUrl(ns, packageId), z.array(installRowSchema).readonly());
  }

  /** Newest first; `before` pages back from an entry's id. */
  public audit(before?: number): Promise<readonly AuditEntry[]> {
    return this.send(
      () => firstValueFrom(this.http.get<unknown>(`${v2}/admin/audit`, { params: before === undefined ? { limit: 100 } : { before, limit: 100 } })),
      z.array(auditEntrySchema).readonly()
    );
  }

  public blocks(): Promise<readonly Block[]> {
    return this.get(`${v2}/admin/blocks`, z.array(blockSchema).readonly());
  }

  /** Stops an account publishing and sharing, and hides its space; `reason: null` lifts it. */
  public setBlocked(account: string, reason: string | null): Promise<void> {
    const url = `${v2}/admin/blocks/${segment(account)}`;
    return this.change(() => (reason === null ? this.http.delete(url) : this.http.put(url, reason.length > 0 ? { reason } : {})));
  }

  /** Hands a personal space to another account. */
  public transferSpace(ns: string, account: string): Promise<void> {
    return this.request(async () => {
      await firstValueFrom(this.http.put(`${v2}/admin/namespaces/${segment(ns)}/owner`, { account }));
      this.forgetCatalog();
    });
  }

  private yankUrl(ns: string, packageId: string, version: string): string {
    return `${packageUrl(ns, packageId)}/versions/${segment(version)}/yank`;
  }

  private get<T>(url: string, schema: z.ZodType<T>): Promise<T> {
    return this.send(() => firstValueFrom(this.http.get<unknown>(url)), schema);
  }

  private async send<T>(call: () => Promise<unknown>, schema: z.ZodType<T>): Promise<T> {
    const payload = await this.request(call);
    return schema.parse(payload);
  }

  /** A change that can alter what the catalog lists. */
  private async change(call: () => Observable<unknown>): Promise<void> {
    await this.request(() => firstValueFrom(call()));
    this.forgetCatalog();
  }

  private async request<T>(call: () => Promise<T>): Promise<T> {
    try {
      return await call();
    } catch (error) {
      throw ApiError.from(error);
    }
  }
}
