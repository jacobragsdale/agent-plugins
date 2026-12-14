/* Lean, hand-written API client for the marketplace server (/api/v2/*). */

import { apiFetch } from "@basis/ui";
import type { ApiResponse } from "@basis/ui";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";

export type Visibility = "inherit" | "public" | "private";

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

export interface Me {
  readonly account: string;
  readonly namespace: string;
  readonly displayName: string;
  readonly namespaces: readonly string[];
  readonly admin: boolean;
  readonly groups: readonly string[];
  readonly teams: readonly TeamMembership[];
  readonly app: ConnectedApp | null;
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
  readonly remote: boolean;
  readonly auth?: string | null;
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
}

export interface Catalog {
  readonly generatedAt?: string | null;
  readonly packages: readonly CatalogPackage[];
  readonly revoked: readonly string[];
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
  catalog: ["catalog"] as const,
  directory: ["directory"] as const,
  downloads: ["downloads"] as const,
  file: (ns: string, pkg: string, ver: string, path: string) =>
    ["file", ns, pkg, ver, path] as const,
  files: (ns: string, pkg: string, ver: string) => ["files", ns, pkg, ver] as const,
  me: ["me"] as const,
  pkg: (ns: string, pkg: string) => ["package", ns, pkg] as const,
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
