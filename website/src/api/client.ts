/* Lean, hand-written API client for the marketplace server (/api/v2/*). */

import { apiFetch } from "@basis/ui";
import type { ApiResponse } from "@basis/ui";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";

export type Visibility = "inherit" | "public" | "private";
export type QualityTier = "official" | "team" | "community";

export interface TeamMembership {
  readonly namespace: string;
  readonly displayName: string;
  readonly role: string;
  readonly owner: boolean;
}

export interface ConnectedApp {
  readonly os?: string | null;
  readonly version?: string | null;
  readonly environment?: string | null;
  readonly agents?: readonly string[] | null;
  readonly lastSeenAt?: string | null;
  readonly installed?: readonly string[] | null;
}

export interface ConnectedDevice extends ConnectedApp {
  readonly device: string;
}

export interface Me {
  readonly account: string;
  readonly namespace: string;
  readonly displayName: string;
  readonly namespaces: readonly string[];
  readonly admin: boolean;
  readonly groups: readonly string[];
  readonly teams: readonly TeamMembership[];
  readonly app: ConnectedApp | null;
  readonly department?: string | null;
  readonly title?: string | null;
  readonly devices?: readonly ConnectedDevice[];
}

export interface Publisher {
  readonly account: string;
  readonly displayName?: string | null;
}

export interface ComponentFact {
  readonly kind: string;
  readonly name: string;
  readonly description?: string | null;
  readonly transport?: string | null;
}

export interface EnvFact {
  readonly name: string;
  readonly required: boolean;
  readonly secret: boolean;
  readonly description?: string | null;
  readonly helpUrl?: string | null;
}

export interface McpServerFact {
  readonly name: string;
  readonly transport: string;
  readonly url?: string | null;
  readonly command?: string | null;
  readonly args?: readonly string[];
  readonly remote: boolean;
  readonly auth?: string | null;
  readonly runtime?: string | null;
  readonly headerNames: readonly string[];
  readonly env: readonly EnvFact[];
}

export interface CatalogPackage {
  readonly id: string;
  readonly namespace: string;
  readonly packageId: string;
  readonly kind: string;
  readonly name: string;
  readonly description: string;
  readonly version: string;
  readonly archiveDigest: string;
  readonly archiveUrl: string;
  readonly tags: readonly string[];
  readonly publisher?: Publisher | null;
  readonly teamName?: string | null;
  readonly components: readonly ComponentFact[];
  readonly mcpServers: readonly McpServerFact[];
  readonly hasScripts: boolean;
  readonly trustTier?: string | null;
  readonly installs: number;
  readonly activeUsers: number;
  readonly publishedAt?: string | null;
  readonly restricted: boolean;
  readonly sharedWithYou: boolean;
  readonly qualityTier?: QualityTier;
  readonly officialOverride?: boolean;
  readonly teamVerified?: boolean;
  readonly peerUsersInDepartment?: number | null;
}

export interface CatalogBundle {
  readonly id: string;
  readonly namespace: string;
  readonly bundleId: string;
  readonly name: string;
  readonly description: string;
  readonly members: readonly string[];
  readonly composition: { readonly skills: number; readonly mcpServers: number };
  readonly restricted: boolean;
  readonly sharedWithYou: boolean;
  readonly updatedAt?: string | null;
}

export interface StarterKitRef {
  readonly namespace: string;
  readonly teamName?: string | null;
  readonly bundle: string;
}

export interface Catalog {
  readonly generatedAt?: string | null;
  readonly packages: readonly CatalogPackage[];
  readonly revoked: readonly string[];
  readonly bundles?: readonly CatalogBundle[];
  readonly starterKits?: readonly StarterKitRef[];
  readonly onboardingBundle?: string | null;
}

export interface SearchResultItem {
  readonly package: CatalogPackage;
  readonly score: number;
  readonly reason: string;
}

export interface SearchCountsByKind {
  readonly all: number;
  readonly skill: number;
  readonly mcp: number;
}

export interface SearchResponse {
  readonly query: string;
  readonly mode: string;
  readonly total: number;
  readonly nextOffset?: number | null;
  readonly countsByKind?: SearchCountsByKind | undefined;
  readonly results: readonly SearchResultItem[];
}

export interface SearchQueryParams {
  readonly q: string;
  readonly kind?: string | undefined;
  readonly tier?: QualityTier | undefined;
  readonly team?: string | undefined;
  readonly mode?: "explicit" | "nudge" | undefined;
  readonly limit?: number | undefined;
}

export interface StarterBundleRecommendation {
  readonly id: string;
  readonly namespace: string;
  readonly bundleId: string;
  readonly name: string;
  readonly description: string;
  readonly teamName?: string | null;
  readonly isOnboarding: boolean;
  readonly members: readonly CatalogPackage[];
}

export interface Recommendations {
  readonly department?: string | null;
  readonly starterBundles: readonly StarterBundleRecommendation[];
  readonly forYourTeam: readonly CatalogPackage[];
  readonly companyEssentials: readonly CatalogPackage[];
  readonly popularWithPeers: readonly CatalogPackage[];
}

export interface BundleDetail {
  readonly id: string;
  readonly namespace: string;
  readonly bundleId: string;
  readonly name: string;
  readonly description: string;
  readonly members: readonly string[];
  readonly hiddenMembers: number;
  readonly publisher: Publisher;
  readonly lane: string;
  readonly updatedAt: string;
  readonly updatedBy: string;
  readonly owned: boolean;
  readonly visibility: Visibility;
  readonly effective: Visibility;
  readonly grantTeamItems: boolean;
  readonly packages: readonly CatalogPackage[];
}

export interface AdminOverview {
  readonly activeUsers7d: number;
  readonly activeUsers30d: number;
  readonly totalPackages: number;
  readonly officialPackages: number;
  readonly revokedPackages: number;
  readonly totalTeams: number;
  readonly pendingReviews: number;
  readonly agentMix: Readonly<Record<string, number>>;
  readonly departments: readonly { readonly department: string; readonly users: number }[];
  readonly topPackages: readonly {
    readonly id: string;
    readonly name: string;
    readonly qualityTier: string;
    readonly activeUsers: number;
    readonly installs: number;
  }[];
  readonly topMcpServers: readonly {
    readonly server: string;
    readonly calls30d: number;
    readonly errors30d: number;
    readonly p95Ms?: number | null;
  }[];
}

export interface AdminPackageRow {
  readonly id: string;
  readonly namespace: string;
  readonly packageId: string;
  readonly name: string;
  readonly description: string;
  readonly kind: string;
  readonly lane: string;
  readonly qualityTier: QualityTier;
  readonly officialOverride: boolean;
  readonly teamVerified: boolean;
  readonly effectiveVisibility: string;
  readonly liveVersion?: string | null;
  readonly activeUsers: number;
  readonly installs: number;
  readonly revoked: boolean;
  readonly updatedAt: string;
}

export interface AuditEventRow {
  readonly id: number;
  readonly at: string;
  readonly actor: string;
  readonly action: string;
  readonly target: string;
  readonly detail?: string | null;
}

export interface PublicReview {
  readonly id: string;
  readonly namespace: string;
  readonly packageId: string;
  readonly name: string;
  readonly version: string;
  readonly liveVersion?: string | null;
  readonly publishedBy: string;
  readonly publishedAt: string;
  readonly changelog?: string | null;
  readonly componentKinds: readonly string[];
  readonly mcpServers: readonly McpServerFact[];
  readonly trustTier?: string | null;
  readonly audience: string;
  readonly installedBase: number;
}

export interface ReviewRequest {
  readonly decision: "approve" | "reject";
  readonly version: string;
  readonly note?: string | undefined;
}

export interface VersionInfo {
  readonly version: string;
  readonly publishedAt: string;
  readonly approval: string;
  readonly yanked: boolean;
  readonly archiveDigest: string;
  readonly sizeBytes: number;
  readonly publishedBy: string;
  readonly changelog?: string | null;
  readonly trustTier?: string | null;
  readonly purged: boolean;
}

export interface PackageDetail extends Omit<
  CatalogPackage,
  "version" | "archiveDigest" | "archiveUrl"
> {
  readonly version?: string | null;
  readonly archiveDigest?: string | null;
  readonly archiveUrl?: string | null;
  readonly versions: readonly VersionInfo[];
  readonly readme?: string | null;
  readonly lane: string;
  readonly owned: boolean;
  readonly managedByGit: boolean;
  readonly visibility: Visibility;
  readonly effective: Visibility;
  readonly revoked: boolean;
  readonly createdAt: string;
}

export interface ArchiveFileEntry {
  readonly path: string;
  readonly size: number;
}

export interface PersonRef {
  readonly account: string;
  readonly displayName: string;
}

export interface TeamRef {
  readonly namespace: string;
  readonly displayName: string;
}

export interface AccessRuleView {
  readonly target: string;
  readonly visibility: Visibility;
  readonly effective: Visibility;
  readonly users: readonly PersonRef[];
  readonly teams: readonly TeamRef[];
  readonly groups: readonly string[];
}

export interface TeamSummary {
  readonly namespace: string;
  readonly displayName: string;
  readonly visibility: Visibility;
  readonly role: string;
  readonly memberCount: number;
}

export interface TeamMember {
  readonly account: string;
  readonly displayName: string;
  readonly role: string;
  readonly joinedAt: string;
}

export interface TeamGroupBinding {
  readonly group: string;
  readonly role: string;
  readonly addedBy: string;
  readonly addedAt: string;
}

export interface TeamDetail {
  readonly namespace: string;
  readonly displayName: string;
  readonly visibility: Visibility;
  readonly role: string;
  readonly members: readonly TeamMember[];
  readonly groups: readonly TeamGroupBinding[];
}

export interface Directory {
  readonly people: readonly PersonRef[];
  readonly teams: readonly TeamRef[];
}

export interface ApiTokenInfo {
  readonly id: number;
  readonly name: string;
  readonly prefix: string;
  readonly scope: string;
  readonly namespace: string;
  readonly createdBy?: string | null;
  readonly createdAt?: string | null;
  readonly expiresAt?: string | null;
  readonly revokedAt?: string | null;
  readonly lastUsedAt?: string | null;
}

export interface CreatedApiToken {
  readonly id: number;
  readonly token: string;
  readonly name: string;
  readonly prefix: string;
  readonly scope: string;
  readonly namespace: string;
}

export interface DownloadsManifest {
  readonly schemaVersion: number;
  readonly release: {
    readonly version?: string;
    readonly platforms?: readonly { readonly id: string; readonly file?: string | null }[];
    readonly windows?: { readonly url?: string; readonly filename?: string };
    readonly linux?: { readonly url?: string; readonly filename?: string };
  } | null;
}

const enc = encodeURIComponent;

async function getJson<T>(path: string): Promise<T> {
  const res = await apiFetch<ApiResponse<T>>(path);
  return res.data;
}

async function getText(path: string): Promise<string> {
  const res = await apiFetch<ApiResponse<string | undefined>>(path);
  return typeof res.data === "string" ? res.data : "";
}

async function sendJson<T>(
  path: string,
  method: "POST" | "PUT" | "DELETE",
  body?: unknown,
): Promise<T> {
  const init: {
    body?: string;
    headers?: Record<string, string>;
    method: "POST" | "PUT" | "DELETE";
  } = {
    method,
  };
  if (body !== undefined) {
    init.body = JSON.stringify(body);
    init.headers = { "Content-Type": "application/json" };
  }
  const res = await apiFetch<ApiResponse<T>>(path, init);
  return res.data;
}

export const keys = {
  access: (ns: string, pkg?: string): readonly string[] =>
    pkg ? ["access", ns, pkg] : ["access", ns],
  admin: ["admin"] as const,
  adminAudit: (limit: number) => ["admin", "audit", limit] as const,
  adminOverview: ["admin", "overview"] as const,
  adminPackages: (q: string) => ["admin", "packages", q] as const,
  adminReviews: ["admin", "reviews"] as const,
  bundle: (ns: string, bundleId: string) => ["bundle", ns, bundleId] as const,
  catalog: ["catalog"] as const,
  directory: ["directory"] as const,
  downloads: ["downloads"] as const,
  file: (ns: string, pkg: string, ver: string, path: string) =>
    ["file", ns, pkg, ver, path] as const,
  files: (ns: string, pkg: string, ver: string) => ["files", ns, pkg, ver] as const,
  me: ["me"] as const,
  pkg: (ns: string, pkg: string) => ["package", ns, pkg] as const,
  recommendations: ["recommendations"] as const,
  search: (params: SearchQueryParams) =>
    [
      "search",
      params.q,
      params.kind ?? "",
      params.tier ?? "",
      params.team ?? "",
      params.mode ?? "explicit",
      params.limit ?? 50,
    ] as const,
  team: (ns: string) => ["team", ns] as const,
  teams: ["teams"] as const,
  tokens: (ns: string) => ["tokens", ns] as const,
};

export function useMe() {
  return useQuery({
    queryFn: () => getJson<Me>("/v2/me"),
    queryKey: keys.me,
    refetchOnWindowFocus: "always",
  });
}

export function useCatalog() {
  return useQuery({ queryFn: () => getJson<Catalog>("/v2/catalog"), queryKey: keys.catalog });
}

export function useRecommendations(enabled = true) {
  return useQuery({
    enabled,
    queryFn: () => getJson<Recommendations>("/v2/recommendations"),
    queryKey: keys.recommendations,
  });
}

// All tabs and local filters operate on one complete ranked set.
export async function loadSearchPages(
  fetchPage: (offset: number) => Promise<SearchResponse>,
  signal: AbortSignal,
): Promise<SearchResponse> {
  const first = await fetchPage(0);
  if (first.nextOffset == null) return first;
  const results = [...first.results];
  let offset: number | null | undefined = first.nextOffset;
  while (offset != null) {
    signal.throwIfAborted();
    if (offset !== results.length || offset >= first.total)
      throw new Error("Invalid search offset");
    const page = await fetchPage(offset);
    if (!page.results.length || page.total !== first.total)
      throw new Error("Search results changed");
    results.push(...page.results);
    offset = page.nextOffset;
  }
  if (new Set(results.map((hit) => hit.package.id)).size !== first.total) {
    throw new Error("Search results changed");
  }
  return { ...first, results, nextOffset: null };
}

export function useSearch(params: SearchQueryParams, enabled = true) {
  const trimmed = params.q.trim();
  const normalized: SearchQueryParams = { ...params, q: trimmed };
  return useQuery({
    enabled: enabled && trimmed.length > 0,
    queryFn: ({ signal }) => {
      const qs = new URLSearchParams();
      qs.set("q", trimmed);
      if (normalized.kind) qs.set("kind", normalized.kind);
      if (normalized.tier) qs.set("tier", normalized.tier);
      if (normalized.team) qs.set("team", normalized.team);
      qs.set("mode", normalized.mode ?? "explicit");
      if (normalized.limit !== undefined) qs.set("limit", String(normalized.limit));
      return loadSearchPages((offset) => {
        qs.set("offset", String(offset));
        return getJson<SearchResponse>(`/v2/search?${qs.toString()}`);
      }, signal);
    },
    queryKey: keys.search(normalized),
    retry: false,
  });
}

export function useBundle(ns: string, bundleId: string) {
  return useQuery({
    queryFn: () => getJson<BundleDetail>(`/v2/bundles/${enc(ns)}/${enc(bundleId)}`),
    queryKey: keys.bundle(ns, bundleId),
  });
}

export function useAdminOverview(enabled = true) {
  return useQuery({
    enabled,
    queryFn: () => getJson<AdminOverview>("/v2/admin/overview"),
    queryKey: keys.adminOverview,
  });
}

export function useAdminPackages(q = "", enabled = true) {
  const trimmed = q.trim();
  return useQuery({
    enabled,
    queryFn: () =>
      getJson<readonly AdminPackageRow[]>(
        trimmed ? `/v2/admin/packages?q=${enc(trimmed)}` : "/v2/admin/packages",
      ),
    queryKey: keys.adminPackages(trimmed),
  });
}

export function useAdminAudit(limit = 100, enabled = true) {
  return useQuery({
    enabled,
    queryFn: () => getJson<readonly AuditEventRow[]>(`/v2/admin/audit?limit=${String(limit)}`),
    queryKey: keys.adminAudit(limit),
  });
}

export function useAdminReviews(enabled = true) {
  return useQuery({
    enabled,
    queryFn: () => getJson<readonly PublicReview[]>("/v2/admin/reviews"),
    queryKey: keys.adminReviews,
  });
}

export function usePackage(ns: string, pkg: string) {
  return useQuery({
    queryFn: () => getJson<PackageDetail>(`/v2/packages/${enc(ns)}/${enc(pkg)}`),
    queryKey: keys.pkg(ns, pkg),
  });
}

export function usePackageFiles(ns: string, pkg: string, version: string | null | undefined) {
  return useQuery({
    enabled: Boolean(version),
    queryFn: () =>
      getJson<readonly ArchiveFileEntry[]>(
        `/v2/packages/${enc(ns)}/${enc(pkg)}/versions/${enc(version ?? "")}/files`,
      ),
    queryKey: keys.files(ns, pkg, version ?? ""),
  });
}

export function usePackageFile(
  ns: string,
  pkg: string,
  version: string | null | undefined,
  filePath: string | null,
) {
  return useQuery({
    enabled: Boolean(version) && Boolean(filePath),
    queryFn: () =>
      getText(
        `/v2/packages/${enc(ns)}/${enc(pkg)}/versions/${enc(version ?? "")}/file?path=${enc(filePath ?? "")}`,
      ),
    queryKey: keys.file(ns, pkg, version ?? "", filePath ?? ""),
  });
}

export function getAccess(ns: string, pkg?: string) {
  const url = pkg ? `/v2/access/${enc(ns)}/${enc(pkg)}` : `/v2/access/${enc(ns)}`;
  return getJson<AccessRuleView>(url);
}

export function useAccess(ns: string, pkg?: string, enabled = true) {
  return useQuery({
    enabled,
    queryFn: () => getAccess(ns, pkg),
    queryKey: keys.access(ns, pkg),
  });
}

export function useTeams() {
  return useQuery({
    queryFn: () => getJson<readonly TeamSummary[]>("/v2/teams"),
    queryKey: keys.teams,
  });
}

export function useTeam(ns: string) {
  return useQuery({
    queryFn: () => getJson<TeamDetail>(`/v2/teams/${enc(ns)}`),
    queryKey: keys.team(ns),
  });
}

export function useDirectory() {
  return useQuery({ queryFn: () => getJson<Directory>("/v2/directory"), queryKey: keys.directory });
}

export function useTokens(ns: string, enabled = true) {
  return useQuery({
    enabled,
    queryFn: () => getJson<readonly ApiTokenInfo[]>(`/v2/tokens?namespace=${enc(ns)}`),
    queryKey: keys.tokens(ns),
  });
}

export function useDownloadsManifest() {
  return useQuery({
    queryFn: () => getJson<DownloadsManifest>("/v2/downloads/manifest"),
    queryKey: keys.downloads,
  });
}

export function useSaveAccess(ns: string, pkg?: string) {
  const qc = useQueryClient();
  const url = pkg ? `/v2/access/${enc(ns)}/${enc(pkg)}` : `/v2/access/${enc(ns)}`;
  return useMutation({
    mutationFn: (body: {
      visibility?: Visibility;
      users?: readonly string[];
      teams?: readonly string[];
      groups?: readonly string[];
    }) => sendJson<AccessRuleView>(url, "PUT", body),
    onSuccess: async () => {
      await Promise.all([
        qc.invalidateQueries({ queryKey: keys.access(ns, pkg) }),
        qc.invalidateQueries({ queryKey: keys.catalog }),
        pkg ? qc.invalidateQueries({ queryKey: keys.pkg(ns, pkg) }) : Promise.resolve(),
        qc.invalidateQueries({ queryKey: keys.team(ns) }),
      ]);
    },
  });
}

export async function publishPackageFiles(input: {
  readonly ns: string;
  readonly packageId: string;
  readonly name?: string | undefined;
  readonly description?: string | undefined;
  readonly visibility?: Visibility | undefined;
  readonly tags?: string | undefined;
  readonly version?: string | undefined;
  readonly changelog?: string | undefined;
  readonly archive?: File | undefined;
  readonly files?:
    | readonly { readonly path: string; readonly content: Blob | string }[]
    | undefined;
}): Promise<{ readonly version?: string }> {
  const form = new FormData();
  if (input.archive) {
    form.append("archive", input.archive, input.archive.name);
  } else if (input.files) {
    for (const entry of input.files) {
      const blob =
        typeof entry.content === "string"
          ? new Blob([entry.content], { type: "text/plain;charset=utf-8" })
          : entry.content;
      form.append("files", blob, entry.path.split("/").pop() ?? "file");
      form.append("paths", entry.path);
    }
  }
  if (input.name) form.append("name", input.name);
  if (input.description) form.append("description", input.description);
  if (input.visibility) form.append("visibility", input.visibility);
  if (input.tags) form.append("tags", input.tags);
  if (input.version) form.append("version", input.version);
  if (input.changelog) form.append("changelog", input.changelog);
  const res = await apiFetch<ApiResponse<{ readonly version?: string }>>(
    `/v2/packages/${enc(input.ns)}/${enc(input.packageId)}/versions`,
    { body: form, method: "POST" },
  );
  return res.data;
}

export function useYankVersion(ns: string, pkg: string) {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: ({ version, yank }: { version: string; yank: boolean }) =>
      sendJson(
        `/v2/packages/${enc(ns)}/${enc(pkg)}/versions/${enc(version)}/yank`,
        yank ? "PUT" : "DELETE",
      ),
    onSuccess: async () => {
      await Promise.all([
        qc.invalidateQueries({ queryKey: keys.pkg(ns, pkg) }),
        qc.invalidateQueries({ queryKey: keys.catalog }),
      ]);
    },
  });
}

export function useRevokePackage(ns: string, pkg: string) {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (revoke: boolean) =>
      sendJson(`/v2/packages/${enc(ns)}/${enc(pkg)}/revoke`, revoke ? "PUT" : "DELETE"),
    onSuccess: async () => {
      await Promise.all([
        qc.invalidateQueries({ queryKey: keys.pkg(ns, pkg) }),
        qc.invalidateQueries({ queryKey: keys.catalog }),
      ]);
    },
  });
}

export function useDeletePackage(ns: string, pkg: string) {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: () => sendJson(`/v2/packages/${enc(ns)}/${enc(pkg)}`, "DELETE"),
    onSuccess: async () => {
      await qc.invalidateQueries({ queryKey: keys.catalog });
    },
  });
}

export function useCreateTeam() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (body: { namespace: string; displayName: string; visibility: Visibility }) =>
      sendJson<TeamDetail>("/v2/teams", "POST", body),
    onSuccess: async () => {
      await Promise.all([
        qc.invalidateQueries({ queryKey: keys.teams }),
        qc.invalidateQueries({ queryKey: keys.me }),
      ]);
    },
  });
}

export function useTeamMemberMutations(ns: string) {
  const qc = useQueryClient();
  const refresh = () => qc.invalidateQueries({ queryKey: keys.team(ns) });
  return {
    addOrUpdate: useMutation({
      mutationFn: (body: { account: string; role: string }) =>
        sendJson(`/v2/teams/${enc(ns)}/members`, "PUT", body),
      onSuccess: refresh,
    }),
    remove: useMutation({
      mutationFn: (account: string) =>
        sendJson(`/v2/teams/${enc(ns)}/members?account=${enc(account)}`, "DELETE"),
      onSuccess: refresh,
    }),
  };
}

export function useTeamGroupMutations(ns: string) {
  const qc = useQueryClient();
  const refresh = () => qc.invalidateQueries({ queryKey: keys.team(ns) });
  return {
    addOrUpdate: useMutation({
      mutationFn: (body: { group: string; role: string }) =>
        sendJson(`/v2/teams/${enc(ns)}/groups`, "PUT", body),
      onSuccess: refresh,
    }),
    remove: useMutation({
      mutationFn: (group: string) =>
        sendJson(`/v2/teams/${enc(ns)}/groups/${enc(group)}`, "DELETE"),
      onSuccess: refresh,
    }),
  };
}

export function useTokenMutations(ns: string) {
  const qc = useQueryClient();
  const refresh = () => qc.invalidateQueries({ queryKey: keys.tokens(ns) });
  return {
    create: useMutation({
      mutationFn: (body: { name: string; scope: "publish" | "read" }) =>
        sendJson<CreatedApiToken>("/v2/tokens", "POST", { ...body, namespace: ns }),
      onSuccess: refresh,
    }),
    revoke: useMutation({
      mutationFn: (id: number) => sendJson(`/v2/tokens/${String(id)}`, "DELETE"),
      onSuccess: refresh,
    }),
  };
}

export function usePromoteOfficial() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: ({ ns, pkg, official }: { ns: string; pkg: string; official: boolean }) =>
      sendJson(`/v2/admin/packages/${enc(ns)}/${enc(pkg)}/official`, official ? "PUT" : "DELETE"),
    onSuccess: async (_data, vars) => {
      await Promise.all([
        qc.invalidateQueries({ queryKey: keys.admin }),
        qc.invalidateQueries({ queryKey: keys.catalog }),
        qc.invalidateQueries({ queryKey: keys.recommendations }),
        qc.invalidateQueries({ queryKey: keys.pkg(vars.ns, vars.pkg) }),
      ]);
    },
  });
}

export function useAdminRevokePackage() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: ({ ns, pkg, revoke }: { ns: string; pkg: string; revoke: boolean }) =>
      sendJson(`/v2/packages/${enc(ns)}/${enc(pkg)}/revoke`, revoke ? "PUT" : "DELETE"),
    onSuccess: async (_data, vars) => {
      await Promise.all([
        qc.invalidateQueries({ queryKey: keys.admin }),
        qc.invalidateQueries({ queryKey: keys.catalog }),
        qc.invalidateQueries({ queryKey: keys.recommendations }),
        qc.invalidateQueries({ queryKey: keys.pkg(vars.ns, vars.pkg) }),
      ]);
    },
  });
}

export function useDecideReview() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: ({ ns, pkg, request }: { ns: string; pkg: string; request: ReviewRequest }) =>
      sendJson(`/v2/admin/reviews/${enc(ns)}/${enc(pkg)}`, "POST", request),
    onSuccess: async (_data, vars) => {
      await Promise.all([
        qc.invalidateQueries({ queryKey: keys.admin }),
        qc.invalidateQueries({ queryKey: keys.catalog }),
        qc.invalidateQueries({ queryKey: keys.recommendations }),
        qc.invalidateQueries({ queryKey: keys.pkg(vars.ns, vars.pkg) }),
      ]);
    },
  });
}
