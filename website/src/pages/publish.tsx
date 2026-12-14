import {
  Badge,
  Button,
  Card,
  CardContent,
  CardHeader,
  CardTitle,
  Input,
  Label,
  NativeSelect,
  NativeSelectOption,
  Page,
  PlusIcon,
  Tabs,
  TabsContent,
  TabsList,
  TabsTrigger,
  Textarea,
  toast,
  UploadIcon,
  XIcon,
} from "@basis/ui";

import { useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { useState } from "react";
import type { ChangeEvent, FormEvent, ReactElement } from "react";

import { keys, publishPackageFiles, getAccess, useMe, useSaveAccess } from "#api/client.ts";
import type { Visibility } from "#api/client.ts";

const STARTER_SKILL_MD = `---
name: my-skill
description: Describe when an AI assistant should use this skill and what outcome it produces.
---

# My Skill

## When to use

- Explain the situations where this skill applies.

## Steps

1. Inspect the inputs and confirm prerequisites.
2. Follow the team checklist below.

> [!TIP]
> You can also attach \`references/\` and \`scripts/\` by uploading a folder or \`.zip\`.
`;

interface EnvVarRow {
  name: string;
  description: string;
  helpUrl: string;
}

async function submitPublishPayload(args: {
  readonly tab: "skill" | "mcp";
  readonly skillSource: "editor" | "upload";
  readonly ns: string;
  readonly packageId: string;
  readonly displayName: string;
  readonly description: string;
  readonly tags: string;
  readonly version: string;
  readonly changelog: string;
  readonly visibility: Visibility | "";
  readonly skillMd: string;
  readonly zipFile: File | null;
  readonly folderFiles: readonly { readonly path: string; readonly content: File }[];
  readonly mcpUrl: string;
  readonly mcpAuth: "negotiate" | "entra" | "none";
  readonly envRows: readonly EnvVarRow[];
}): Promise<string | null> {
  const base = {
    changelog: args.changelog.trim() || undefined,
    description: args.description.trim() || undefined,
    name: args.displayName.trim() || undefined,
    ns: args.ns,
    packageId: args.packageId,
    tags: args.tags.trim() || undefined,
    version: args.version.trim() || undefined,
    visibility: args.visibility || undefined,
  };

  if (args.tab === "skill") {
    if (args.skillSource === "editor") {
      await publishPackageFiles({ ...base, files: [{ content: args.skillMd, path: "SKILL.md" }] });
      return null;
    }
    if (args.zipFile) {
      await publishPackageFiles({ ...base, archive: args.zipFile });
      return null;
    }
    if (args.folderFiles.length > 0) {
      await publishPackageFiles({ ...base, files: args.folderFiles });
      return null;
    }
    return "Choose a .zip archive or skill folder to upload.";
  }

  const cleanUrl = args.mcpUrl.trim();
  const endpoint = URL.parse(cleanUrl);
  if (
    !endpoint ||
    (endpoint.protocol !== "https:" &&
      !(endpoint.protocol === "http:" && endpoint.hostname === "127.0.0.1"))
  ) {
    return "Remote MCP servers must use an https:// URL.";
  }
  const envConfig: Record<
    string,
    { required: boolean; secret: boolean; description?: string; helpUrl?: string }
  > = {};
  const headers: Record<string, string> = {};
  for (const row of args.envRows) {
    const k = row.name.trim();
    if (!k) continue;
    const entry: { required: boolean; secret: boolean; description?: string; helpUrl?: string } = {
      required: true,
      secret: true,
    };
    if (row.description.trim()) entry.description = row.description.trim();
    if (row.helpUrl.trim()) entry.helpUrl = row.helpUrl.trim();
    envConfig[k] = entry;
    if (args.mcpAuth === "none" && Object.keys(headers).length === 0) {
      headers["Authorization"] = `Bearer \${${k}}`;
    }
  }
  const serverDef: Record<string, unknown> = {
    type: "streamable-http",
    url: cleanUrl,
  };
  if (args.mcpAuth !== "none") serverDef["auth"] = args.mcpAuth;
  if (Object.keys(headers).length > 0) serverDef["headers"] = headers;
  if (Object.keys(envConfig).length > 0) serverDef["envMetadata"] = envConfig;

  const mcpJson = JSON.stringify(
    {
      $schema: "https://agent-plugins.org/schemas/1.0.0/mcp.schema.json",
      mcpServers: { [args.packageId]: serverDef },
    },
    null,
    2,
  );
  await publishPackageFiles({
    ...base,
    files: [{ content: mcpJson, path: "mcp.json" }],
    name: args.displayName.trim() || args.packageId,
  });
  return null;
}

export function PublishPage(): ReactElement {
  const { data: me } = useMe();
  const qc = useQueryClient();
  const navigate = useNavigate();

  const namespaces = me?.namespaces ?? (me?.namespace ? [me.namespace] : ["official"]);
  const [ns, setNs] = useState("");
  const activeNs = ns || namespaces[0] || "official";

  const [tab, setTab] = useState<"skill" | "mcp">("skill");
  const [packageId, setPackageId] = useState("");
  const [displayName, setDisplayName] = useState("");
  const [description, setDescription] = useState("");
  const [tags, setTags] = useState("");
  const [version, setVersion] = useState("");
  const [changelog, setChangelog] = useState("");

  // RBAC
  const [visibility, setVisibility] = useState<Visibility | "">("");
  const [groups, setGroups] = useState<string[]>([]);
  const [groupDraft, setGroupDraft] = useState("");

  // Skill authoring vs upload
  const [skillSource, setSkillSource] = useState<"editor" | "upload">("editor");
  const [skillMd, setSkillMd] = useState(STARTER_SKILL_MD);
  const [zipFile, setZipFile] = useState<File | null>(null);
  const [folderFiles, setFolderFiles] = useState<{ path: string; content: File }[]>([]);

  // Remote MCP
  const [mcpUrl, setMcpUrl] = useState("https://");
  const [mcpAuth, setMcpAuth] = useState<"negotiate" | "entra" | "none">("negotiate");
  const [envRows, setEnvRows] = useState<EnvVarRow[]>([]);

  const [submitting, setSubmitting] = useState(false);
  const cleanId = packageId.trim().toLowerCase();
  const saveAccess = useSaveAccess(activeNs, cleanId);

  const addGroup = () => {
    const clean = groupDraft.trim();
    if (clean && !groups.includes(clean)) setGroups([...groups, clean]);
    setGroupDraft("");
  };

  const onFilePick = (e: ChangeEvent<HTMLInputElement>) => {
    const picked = Array.from(e.target.files ?? []);
    if (picked.length === 0) return;
    if (picked.length === 1 && picked[0]?.name.toLowerCase().endsWith(".zip")) {
      setZipFile(picked[0]);
      setFolderFiles([]);
    } else {
      setZipFile(null);
      setFolderFiles(
        picked.map((f) => {
          const rel = (f as File & { webkitRelativePath?: string }).webkitRelativePath || f.name;
          const parts = rel.split("/");
          const stripped = parts.length > 1 ? parts.slice(1).join("/") : rel;
          return { content: f, path: stripped };
        }),
      );
    }
  };

  const handleSubmit = async (e: FormEvent) => {
    e.preventDefault();
    if (!cleanId) {
      toast.add({
        title: "Package ID is required (lowercase letters, digits, hyphens).",
        type: "destructive",
      });
      return;
    }

    setSubmitting(true);
    const requestedGroups = [...groups, groupDraft.trim()].filter(Boolean);
    const shouldSaveGroups = visibility === "private" && requestedGroups.length > 0;
    let sharingFailed = false;
    let validationError: string | null = null;
    let failedMessage: string | null = null;
    try {
      validationError = await submitPublishPayload({
        changelog,
        description,
        displayName,
        envRows,
        folderFiles,
        mcpAuth,
        mcpUrl,
        ns: activeNs,
        packageId: cleanId,
        skillMd,
        skillSource,
        tab,
        tags,
        version,
        visibility,
        zipFile,
      });
      if (validationError === null) {
        if (shouldSaveGroups) {
          // The access endpoint replaces the whole list, including users and teams.
          try {
            const rule = await getAccess(activeNs, cleanId);
            await saveAccess.mutateAsync({
              visibility,
              groups: [...new Set([...rule.groups, ...requestedGroups])],
              teams: rule.teams.map((team) => team.namespace),
              users: rule.users.map((user) => user.account),
            });
          } catch {
            sharingFailed = true;
          }
        }
        await Promise.all([
          qc.invalidateQueries({ queryKey: keys.catalog }),
          qc.invalidateQueries({ queryKey: keys.pkg(activeNs, cleanId) }),
          qc.invalidateQueries({ queryKey: keys.access(activeNs, cleanId) }),
        ]);
      }
    } catch (error) {
      failedMessage = error instanceof Error ? error.message : "Publish failed.";
    }
    setSubmitting(false);

    if (validationError !== null) {
      toast.add({ title: validationError, type: "destructive" });
      return;
    }
    if (failedMessage !== null) {
      toast.add({ title: failedMessage, type: "destructive" });
      return;
    }
    if (sharingFailed) {
      toast.add({
        title:
          "Plugin published, but group access couldn’t be saved. Open About this plugin to review access.",
        type: "destructive",
      });
    } else {
      toast.add({ title: `Published ${activeNs}/${cleanId}`, type: "success" });
    }
    void navigate({ params: { ns: activeNs, pkg: cleanId }, to: "/p/$ns/$pkg" });
  };

  return (
    <Page title="Publish a plugin" description="Share a skill or connect a tool for your team.">
      <form onSubmit={handleSubmit} className="space-y-6">
        <Tabs value={tab} onValueChange={(v) => setTab(v as "skill" | "mcp")}>
          <TabsList>
            <TabsTrigger value="skill">Skill</TabsTrigger>
            <TabsTrigger value="mcp">MCP server</TabsTrigger>
          </TabsList>

          {/* Shared Identity & RBAC card */}
          <Card className="mt-4">
            <CardHeader>
              <CardTitle className="text-base">About your plugin</CardTitle>
            </CardHeader>
            <CardContent className="grid gap-4 md:grid-cols-2">
              <div className="space-y-1.5">
                <Label htmlFor="pub-ns">Publish as</Label>
                <NativeSelect id="pub-ns" value={activeNs} onChange={(e) => setNs(e.target.value)}>
                  {namespaces.map((n) => (
                    <NativeSelectOption key={n} value={n}>
                      {n}
                    </NativeSelectOption>
                  ))}
                </NativeSelect>
              </div>
              <div className="space-y-1.5">
                <Label htmlFor="pub-id">Plugin ID</Label>
                <Input
                  id="pub-id"
                  required
                  placeholder={tab === "skill" ? "e.g. sql-migration-review" : "e.g. jira-remote"}
                  value={packageId}
                  onChange={(e) => setPackageId(e.target.value)}
                />
              </div>
              <div className="space-y-1.5">
                <Label htmlFor="pub-name">Display name</Label>
                <Input
                  id="pub-name"
                  placeholder={
                    tab === "skill" ? "e.g. SQL Migration Review" : "e.g. Jira Cloud (SSO)"
                  }
                  value={displayName}
                  onChange={(e) => setDisplayName(e.target.value)}
                />
              </div>
              <div className="space-y-1.5">
                <Label htmlFor="pub-tags">Tags (comma-separated)</Label>
                <Input
                  id="pub-tags"
                  placeholder="e.g. sql, database, review"
                  value={tags}
                  onChange={(e) => setTags(e.target.value)}
                />
              </div>
              <div className="space-y-1.5 md:col-span-2">
                <Label htmlFor="pub-desc">Short description</Label>
                <Input
                  id="pub-desc"
                  placeholder="One sentence explaining what this helps employees do."
                  value={description}
                  onChange={(e) => setDescription(e.target.value)}
                />
              </div>
              <div className="space-y-1.5">
                <Label htmlFor="pub-vis">Who can use this?</Label>
                <NativeSelect
                  id="pub-vis"
                  value={visibility}
                  onChange={(e) => setVisibility(e.target.value as Visibility | "")}
                >
                  <NativeSelectOption value="">
                    Keep current access (team default for new plugins)
                  </NativeSelectOption>
                  <NativeSelectOption value="public">
                    Public (everyone at company)
                  </NativeSelectOption>
                  <NativeSelectOption value="private">Role-restricted (private)</NativeSelectOption>
                  <NativeSelectOption value="inherit">Inherit from team default</NativeSelectOption>
                </NativeSelect>
              </div>
              <div className="space-y-1.5">
                <Label htmlFor="pub-ver">Version (optional — auto-bumps if blank)</Label>
                <Input
                  id="pub-ver"
                  placeholder="e.g. 1.0.0"
                  value={version}
                  onChange={(e) => setVersion(e.target.value)}
                />
              </div>
              {visibility === "private" && (
                <div className="space-y-1.5 md:col-span-2">
                  <Label htmlFor="pub-group">Add security groups to existing access</Label>
                  <div className="flex gap-2">
                    <Input
                      id="pub-group"
                      placeholder="e.g. SG-Research-Analysts"
                      value={groupDraft}
                      onChange={(e) => setGroupDraft(e.target.value)}
                      onKeyDown={(e) => {
                        if (e.key === "Enter") {
                          e.preventDefault();
                          addGroup();
                        }
                      }}
                    />
                    <Button type="button" variant="outline" onClick={addGroup}>
                      Add Group
                    </Button>
                  </div>
                  {groups.length > 0 && (
                    <div className="flex flex-wrap gap-1.5 pt-1">
                      {groups.map((g) => (
                        <Badge key={g} variant="secondary" className="gap-1 font-mono">
                          {g}
                          <button
                            type="button"
                            aria-label={`Remove ${g}`}
                            onClick={() => setGroups(groups.filter((x) => x !== g))}
                          >
                            <XIcon className="size-3" />
                          </button>
                        </Badge>
                      ))}
                    </div>
                  )}
                </div>
              )}
            </CardContent>
          </Card>

          {/* Skill Tab Content */}
          <TabsContent value="skill" className="mt-4 space-y-4">
            <Card>
              <CardHeader className="flex flex-row flex-wrap items-center justify-between space-y-0">
                <CardTitle className="text-base">Skill content</CardTitle>
                <div className="flex items-center gap-1 rounded-md border border-border bg-muted/40 p-0.5">
                  <Button
                    type="button"
                    size="sm"
                    variant={skillSource === "editor" ? "secondary" : "ghost"}
                    onClick={() => setSkillSource("editor")}
                  >
                    Write
                  </Button>
                  <Button
                    type="button"
                    size="sm"
                    variant={skillSource === "upload" ? "secondary" : "ghost"}
                    onClick={() => setSkillSource("upload")}
                  >
                    Upload files
                  </Button>
                </div>
              </CardHeader>
              <CardContent>
                {skillSource === "editor" ? (
                  <div className="space-y-2">
                    <Label htmlFor="instructions">Skill instructions (Markdown)</Label>
                    <Textarea
                      id="instructions"
                      value={skillMd}
                      rows={14}
                      onChange={(event) => setSkillMd(event.target.value)}
                    />
                  </div>
                ) : (
                  <div className="space-y-3 rounded-md border border-dashed border-border p-6 text-center">
                    <UploadIcon className="mx-auto size-6 text-muted-foreground" />
                    <p className="text-sm text-muted-foreground">
                      Select a <code className="font-mono">.zip</code> package or multiple files
                      including <code className="font-mono">SKILL.md</code>.
                    </p>
                    <input
                      type="file"
                      multiple
                      accept=".zip,.md,.py,.sh,.ps1,.sql,.json,.yaml,.yml,.txt,.png,.jpg"
                      onChange={onFilePick}
                      aria-label="Choose skill files"
                      className="mx-auto block max-w-full text-xs"
                    />
                    {zipFile && (
                      <Badge variant="info">
                        Archive: {zipFile.name} ({(zipFile.size / 1024).toFixed(1)} KB)
                      </Badge>
                    )}
                    {folderFiles.length > 0 && (
                      <Badge variant="info">{folderFiles.length} file(s) selected</Badge>
                    )}
                  </div>
                )}
              </CardContent>
            </Card>
          </TabsContent>

          {/* Remote MCP Server Tab Content */}
          <TabsContent value="mcp" className="mt-4 space-y-4">
            <Card>
              <CardHeader>
                <CardTitle className="text-base">Remote HTTPS MCP Endpoint</CardTitle>
              </CardHeader>
              <CardContent className="space-y-4">
                <div className="grid gap-4 md:grid-cols-2">
                  <div className="space-y-1.5">
                    <Label htmlFor="mcp-url">Streamable HTTP Endpoint URL</Label>
                    <Input
                      id="mcp-url"
                      placeholder="https://mcp.contoso.internal/jira"
                      value={mcpUrl}
                      onChange={(e) => setMcpUrl(e.target.value)}
                    />
                  </div>
                  <div className="space-y-1.5">
                    <Label htmlFor="mcp-auth">Authentication Mode</Label>
                    <NativeSelect
                      id="mcp-auth"
                      value={mcpAuth}
                      onChange={(e) => setMcpAuth(e.target.value as "negotiate" | "entra" | "none")}
                    >
                      <NativeSelectOption value="negotiate">
                        Windows SSO (Negotiate)
                      </NativeSelectOption>
                      <NativeSelectOption value="entra">Entra ID (OAuth)</NativeSelectOption>
                      <NativeSelectOption value="none">
                        User API Key / Header Variable
                      </NativeSelectOption>
                    </NativeSelect>
                  </div>
                </div>

                <div className="space-y-2">
                  <div className="flex items-center justify-between">
                    <Label>User Environment Variables (optional)</Label>
                    <Button
                      type="button"
                      size="sm"
                      variant="outline"
                      onClick={() =>
                        setEnvRows([...envRows, { description: "", helpUrl: "", name: "" }])
                      }
                    >
                      <PlusIcon aria-hidden="true" data-icon="inline-start" />
                      Add Variable
                    </Button>
                  </div>
                  {envRows.map((row, idx) => (
                    <div key={idx} className="grid gap-2 md:grid-cols-[180px_1fr_1fr_auto]">
                      <Input
                        placeholder="WAREHOUSE_TOKEN"
                        value={row.name}
                        onChange={(e) => {
                          const next = [...envRows];
                          next[idx] = { ...row, name: e.target.value };
                          setEnvRows(next);
                        }}
                      />
                      <Input
                        placeholder="Short description for users"
                        value={row.description}
                        onChange={(e) => {
                          const next = [...envRows];
                          next[idx] = { ...row, description: e.target.value };
                          setEnvRows(next);
                        }}
                      />
                      <Input
                        placeholder="Help URL (https://...)"
                        value={row.helpUrl}
                        onChange={(e) => {
                          const next = [...envRows];
                          next[idx] = { ...row, helpUrl: e.target.value };
                          setEnvRows(next);
                        }}
                      />
                      <Button
                        type="button"
                        size="sm"
                        variant="ghost"
                        aria-label={`Remove variable ${idx + 1}`}
                        onClick={() => setEnvRows(envRows.filter((_, i) => i !== idx))}
                      >
                        <XIcon className="size-4" />
                      </Button>
                    </div>
                  ))}
                </div>
              </CardContent>
            </Card>
          </TabsContent>
        </Tabs>

        <div className="flex items-center justify-between gap-4">
          <Input
            className="max-w-md"
            aria-label="What changed"
            placeholder="Optional changelog note for this version..."
            value={changelog}
            onChange={(e) => setChangelog(e.target.value)}
          />
          <Button type="submit" disabled={submitting}>
            {submitting
              ? "Publishing..."
              : tab === "skill"
                ? "Publish Skill"
                : "Publish MCP Server"}
          </Button>
        </div>
      </form>
    </Page>
  );
}
