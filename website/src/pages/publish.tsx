import { connectedAgents, agentList } from "#agent-choices.ts";
import {
  Button,
  CheckIcon,
  CopyButton,
  fieldErrors,
  isApiError,
  Card,
  CardContent,
  Input,
  Label,
  NativeSelect,
  NativeSelectOption,
  Page,
  Skeleton,
  Tabs,
  TextLink,
  TabsContent,
  TabsList,
  TabsTrigger,
  UploadIcon,
  toast,
} from "@basis/ui";
import { useQueryClient } from "@tanstack/react-query";
import { Link, useNavigate } from "@tanstack/react-router";
import { useRef, useState } from "react";
import type { ChangeEvent, FormEvent, ReactElement } from "react";
import {
  canManageNamespace,
  keys,
  publishPackageFiles,
  useMe,
  useCatalog,
  useTaxonomy,
} from "#api/client.ts";
import type { Visibility, Me } from "#api/client.ts";
import { primaryDevice } from "#components/setup-banner.tsx";
import { RefreshButton } from "#components/feedback.tsx";
import { SlashCommandPill } from "#components/plugin-usage.tsx";
import { SearchDetailsFields } from "#components/search-details.tsx";
import { listingFile, missingDetails, savedDetails, slug } from "#search-details.ts";
import type { SearchDetails } from "#search-details.ts";

function publishError(error: unknown): string {
  if (isApiError(error)) {
    const issues = [...fieldErrors(error.problem).values()].flat();
    if (issues.length) return issues.join("\n");
  }
  return error instanceof Error
    ? error.message
    : "Couldn’t publish. Check the files and try again.";
}

function AgentDraft({ me }: { readonly me: Me }): ReactElement {
  const apps = connectedAgents(primaryDevice(me));
  const app = agentList(apps, "disjunction");
  const prompt =
    "Help me turn the workflow we just finished into a reusable skill with agent-plugins. Check for existing plugins first. Draft and validate it locally, remove sensitive details, and show me the files and who would have access. Ask before uploading a preview and get my approval before publishing. If the team manages it in Git, prepare a pull request instead.";

  return (
    <div className="space-y-5">
      <Card>
        <CardContent>
          <div className="space-y-4">
            <div className="space-y-1">
              <h2 className="text-lg font-semibold">Turn a conversation into a skill</h2>
              <p className="text-sm text-muted-foreground">
                {app
                  ? `In the ${app} chat where you worked through the task, run:`
                  : "Connect an AI agent to get the built-in /publish command."}
              </p>
            </div>

            {app ? (
              <div className="flex flex-wrap items-center gap-2 text-sm">
                <SlashCommandPill command="/publish" />
                <span className="text-xs text-muted-foreground">Bundled with Agent Plugins</span>
              </div>
            ) : (
              <div>
                <TextLink render={<Link to="/installed" />}>Connect an agent in My setup</TextLink>
              </div>
            )}

            <ul className="space-y-1.5 border-t border-border/60 pt-3 text-sm text-muted-foreground">
              <li className="flex items-start gap-2">
                <CheckIcon aria-hidden="true" className="mt-0.5 size-4 shrink-0 text-primary" />
                <span>
                  Drafts and validates the skill locally while scrubbing sensitive details
                </span>
              </li>
              <li className="flex items-start gap-2">
                <CheckIcon aria-hidden="true" className="mt-0.5 size-4 shrink-0 text-primary" />
                <span>Previews the files and who will have access before uploading</span>
              </li>
              <li className="flex items-start gap-2">
                <CheckIcon aria-hidden="true" className="mt-0.5 size-4 shrink-0 text-primary" />
                <span>
                  Asks for your approval to publish, or prepares a PR for Git-managed teams
                </span>
              </li>
            </ul>

            <details className="border-t border-border/60 pt-3 text-sm">
              <summary className="cursor-pointer text-xs font-medium text-muted-foreground hover:text-foreground">
                Prefer a standalone prompt instead of /publish?
              </summary>
              <div className="mt-2.5 flex items-start justify-between gap-3 text-xs leading-relaxed text-muted-foreground">
                <p className="min-w-0 flex-1">{prompt}</p>
                <CopyButton value={prompt} label="Copy standalone prompt" size="sm" />
              </div>
            </details>
          </div>
        </CardContent>
      </Card>
      <p className="px-1 text-sm text-muted-foreground">
        Publishing from Git? Open a pull request in your team’s repo, or connect a repository under{" "}
        <TextLink render={<Link to="/teams" />}>Teams → Git &amp; CI</TextLink>.
      </p>
    </div>
  );
}

type Upload = { archive?: File; files?: { path: string; content: File }[]; suggestion: string };
export function parseSelection(files: File[]): Upload {
  const first = files[0];
  if (!first) throw new Error("Choose a file or folder.");
  const folder = first.webkitRelativePath?.split("/")[0];
  if (!folder && files.length === 1 && /\.zip$/iu.test(first.name))
    return { archive: first, suggestion: slug(first.name.slice(0, -4)) };
  const entries = files.map((content) => ({
    path: content.webkitRelativePath?.split("/").slice(1).join("/") || content.name,
    content,
  }));
  if (!folder && files.length === 1 && /\.json$/iu.test(first.name))
    return { files: entries, suggestion: slug(first.name.slice(0, -5)) };
  if (!entries.some((entry) => ["SKILL.md", "agent-plugins.json"].includes(entry.path)))
    throw new Error(
      "Choose a folder containing SKILL.md or agent-plugins.json, an MCP JSON file, or a ZIP archive.",
    );
  if (
    entries.some((entry) => /(^|\/)(\.git|\.env(?:\.[^/]*)?|node_modules)(\/|$)/iu.test(entry.path))
  )
    throw new Error(
      "This folder contains local settings, source history or dependencies. Choose a clean plugin folder.",
    );
  return { files: entries, suggestion: slug(folder || "") };
}

/** The server names in an MCP document. The server explains one it can't read. */
async function mcpServers(document: Blob | string): Promise<string[]> {
  try {
    const text = typeof document === "string" ? document : await document.text();
    return Object.keys(JSON.parse(text).mcpServers ?? {});
  } catch {
    return [];
  }
}

function DirectPublish({
  me,
  remote,
}: {
  readonly me: Me;
  readonly remote: boolean;
}): ReactElement {
  const prefix = remote ? "remote" : "pub";
  const qc = useQueryClient();
  const navigate = useNavigate();
  const catalog = useCatalog();
  const taxonomy = useTaxonomy();
  const namespaces = me.namespaces;
  const [ns, setNs] = useState(
    namespaces.includes(me.namespace) ? me.namespace : (namespaces[0] ?? ""),
  );
  const [upload, setUpload] = useState<Upload | null>(null);
  const [pluginId, setPluginId] = useState("");
  const [error, setError] = useState("");
  const [submitting, setSubmitting] = useState(false);
  const [visibility, setVisibility] = useState<Visibility | "">("");
  const [groupList, setGroupList] = useState("");
  const [edits, setEdits] = useState<SearchDetails | null>(null);
  const [detailsOpen, setDetailsOpen] = useState(false);
  const [auth, setAuth] = useState("none");
  const file = useRef<HTMLInputElement>(null);
  const folder = useRef<HTMLInputElement>(null);
  const id = pluginId.trim().toLowerCase();
  const canManageNs = canManageNamespace(me, ns);
  const existing = catalog.data?.packages.find((pkg) => pkg.id === `${ns}/${id}`);
  const groups =
    canManageNs && visibility === "private"
      ? groupList
          .split(",")
          .map((s) => s.trim())
          .filter(Boolean)
      : [];
  // A ZIP, a folder with a manifest and one with a listing of its own describe themselves.
  const describesItself =
    !!upload?.archive ||
    !!upload?.files?.some((f) =>
      /(^|\/)(agent-plugins\.json|(.+\.)?discovery\.yaml)$/iu.test(f.path),
    );
  const asksDetails = remote || (!!upload && !describesItself);
  const details = edits ?? savedDetails(existing);
  const hasDetails = Object.values(details).some((value) => value.length > 0);
  const needsDetails = ns === me.namespace && groups.length > 0;
  function select(e: ChangeEvent<HTMLInputElement>) {
    const files = Array.from(e.target.files ?? []);
    if (!files.length) return;
    e.target.value = "";
    setError("");
    const before = upload?.suggestion;
    try {
      const next = parseSelection(files);
      // Details typed for one plugin don't belong to another.
      if (next.suggestion !== before) setEdits(null);
      setUpload(next);
      setPluginId(next.suggestion);
    } catch (err) {
      setUpload(null);
      setError(err instanceof Error ? err.message : "Couldn’t read the selection.");
    }
  }
  async function submit(e: FormEvent<HTMLFormElement>) {
    e.preventDefault();
    if (submitting) return;
    const data = new FormData(e.currentTarget);
    const value = (key: string) => {
      const field = data.get(key);
      return typeof field === "string" ? field.trim() : "";
    };
    setError("");
    if (asksDetails && (hasDetails || needsDetails)) {
      const missing = missingDetails(details);
      if (missing.length) {
        setDetailsOpen(true);
        setError(`Search details still need ${new Intl.ListFormat("en").format(missing)}.`);
        return;
      }
    }
    let source: Pick<Parameters<typeof publishPackageFiles>[0], "archive" | "files">;
    if (remote) {
      const endpoint = URL.parse(value("url"));
      if (!endpoint || endpoint.protocol !== "https:" || endpoint.password || endpoint.username) {
        setError("Use an HTTPS endpoint without credentials.");
        return;
      }
      const server: Record<string, unknown> = { type: "streamable-http", url: endpoint.href };
      if (auth === "key") {
        const variable = value("variable");
        server["headers"] = { Authorization: "Bearer ${" + variable + "}" };
        server["envMetadata"] = {
          [variable]: {
            secret: true,
            required: true,
            description: value("hint") || "API key",
            helpUrl: value("help") || undefined,
          },
        };
      }
      source = {
        files: [
          {
            path: "mcp.json",
            content: JSON.stringify(
              {
                $schema: "https://agent-plugins.org/schemas/1.0.0/mcp.schema.json",
                mcpServers: { [id]: server },
              },
              null,
              2,
            ),
          },
        ],
      };
    } else if (upload) {
      source = upload;
    } else {
      setError("Choose your plugin files first.");
      return;
    }
    setSubmitting(true);
    if (asksDetails && hasDetails && source.files) {
      const document = source.files.some((f) => f.path === "SKILL.md")
        ? undefined
        : source.files[0];
      source = {
        files: [
          ...source.files,
          listingFile(
            details,
            taxonomy.data,
            document && { path: document.path, servers: await mcpServers(document.content) },
          ),
        ],
      };
    }
    const payload = {
      ...source,
      ns,
      packageId: id,
      name: value("name") || (remote ? id : undefined),
      description: value("description") || undefined,
      tags: value("tags") || undefined,
      version: value("version") || undefined,
      changelog: value("changelog") || undefined,
      visibility: visibility || undefined,
      groups: groups.length ? groups : undefined,
    };
    let result;
    try {
      result = await publishPackageFiles(payload);
    } catch (err) {
      setError(publishError(err));
      setSubmitting(false);
      return;
    }
    await Promise.all(
      [
        keys.catalog,
        keys.pkg(ns, id),
        keys.access(ns, id),
        keys.recommendations,
        keys.admin,
        ["search"],
      ].map((queryKey) => qc.invalidateQueries({ queryKey })),
    );
    const pending = result.approval === "pending";
    // The server's advice about a missing listing is for people who keep files. This form writes the file.
    const skipped = asksDetails && !hasDetails;
    const warnings = (result.warnings ?? []).filter(
      (warning) => !skipped || !warning.includes("discovery.yaml"),
    );
    const notes = skipped
      ? [...warnings, "To help people find it, publish it again with search details."]
      : warnings;
    // One message. Only three fit on the screen, so a warning each would push out the result.
    toast.add({
      title: `${pending ? "Submitted for review" : "Published"} ${ns}/${id} ${result.version ?? ""}`,
      description: notes.join(" "),
      timeout: notes.length ? 10000 : 5000,
      type: pending || warnings.length ? "warning" : "success",
    });
    void navigate({
      params: { ns, pkg: id },
      to: "/p/$ns/$pkg",
    });
    setSubmitting(false);
  }
  if (!ns)
    return (
      <p role="alert">
        You need publishing access. Ask a <Link to="/teams">team owner</Link> for the publisher
        role.
      </p>
    );
  return (
    <form onSubmit={submit}>
      <fieldset disabled={submitting} className="min-w-0 space-y-4">
        <Card>
          <CardContent>
            <div className="space-y-4">
              {remote ? (
                <div className="grid gap-4 sm:grid-cols-2">
                  <label htmlFor={`${prefix}-url`} className="space-y-1.5 text-sm font-medium">
                    MCP endpoint
                    <Input
                      id={`${prefix}-url`}
                      name="url"
                      type="url"
                      required
                      placeholder="https://mcp.contoso.test/tools"
                    />
                  </label>
                  <div className="space-y-1.5">
                    <Label htmlFor="auth">Authentication</Label>
                    <NativeSelect id="auth" value={auth} onChange={(e) => setAuth(e.target.value)}>
                      <NativeSelectOption value="none">OAuth sign-in or none</NativeSelectOption>
                      <NativeSelectOption value="key">Bearer token</NativeSelectOption>
                    </NativeSelect>
                  </div>
                  {auth === "key" && (
                    <>
                      <p className="text-sm text-muted-foreground sm:col-span-2">
                        Enter the variable name only. Each user supplies their own token during
                        installation.
                      </p>
                      <label htmlFor={`${prefix}-variable`} className="text-sm">
                        Variable name
                        <Input
                          id={`${prefix}-variable`}
                          name="variable"
                          required
                          pattern="[A-Z_][A-Z0-9_]*"
                          placeholder="SERVICE_TOKEN"
                        />
                      </label>
                      <label htmlFor={`${prefix}-hint`} className="text-sm">
                        Prompt for users
                        <Input id={`${prefix}-hint`} name="hint" placeholder="API key" />
                      </label>
                      <label htmlFor={`${prefix}-help`} className="text-sm sm:col-span-2">
                        Link to get a key (optional)
                        <Input
                          id={`${prefix}-help`}
                          type="url"
                          name="help"
                          pattern="https://.+"
                          placeholder="https://…"
                        />
                      </label>
                    </>
                  )}
                </div>
              ) : (
                <>
                  <div className="space-y-2">
                    <h2 className="font-semibold">Choose an existing plugin</h2>
                    <p className="text-sm text-muted-foreground">
                      Choose a skill folder to keep scripts and references together, or select
                      SKILL.md, an MCP JSON file or a ZIP.
                    </p>
                  </div>
                  <div className="flex flex-wrap gap-2">
                    <input
                      hidden
                      type="file"
                      ref={folder}
                      {...{ webkitdirectory: "" }}
                      onChange={select}
                      aria-label="Plugin folder"
                    />
                    <input
                      hidden
                      type="file"
                      ref={file}
                      accept=".md,.json,.zip"
                      onChange={select}
                      aria-label="Plugin file"
                    />
                    <Button variant="outline" type="button" onClick={() => folder.current?.click()}>
                      <UploadIcon data-icon="inline-start" />
                      Choose folder
                    </Button>
                    <Button variant="outline" type="button" onClick={() => file.current?.click()}>
                      Choose file
                    </Button>
                  </div>
                  {upload && (
                    <div
                      aria-live="polite"
                      className="space-y-1 rounded-md bg-muted/50 p-3 text-sm"
                    >
                      <div className="flex items-center justify-between gap-2">
                        <span className="wrap-anywhere">
                          {upload.archive?.name ??
                            `${upload.files?.length} file${upload.files?.length === 1 ? "" : "s"} selected`}
                        </span>
                        <Button
                          type="button"
                          size="sm"
                          variant="ghost"
                          onClick={() => {
                            setUpload(null);
                            setEdits(null);
                            setPluginId("");
                            setError("");
                          }}
                        >
                          Clear
                        </Button>
                      </div>
                      <ul className="max-h-36 overflow-y-auto text-xs text-muted-foreground">
                        {upload.files?.map((f) => (
                          <li key={f.path} className="wrap-anywhere">
                            {f.path}
                          </li>
                        ))}
                      </ul>
                    </div>
                  )}
                </>
              )}
              <div className="grid gap-4 border-t pt-4 sm:grid-cols-2">
                <div className="space-y-1.5">
                  <Label htmlFor={`${prefix}-ns`}>Publish as</Label>
                  <NativeSelect
                    id={`${prefix}-ns`}
                    value={ns}
                    onChange={(e) => setNs(e.target.value)}
                  >
                    {namespaces.map((n) => (
                      <NativeSelectOption key={n} value={n}>
                        {n === me.namespace ? `${n} (personal)` : n}
                      </NativeSelectOption>
                    ))}
                  </NativeSelect>
                </div>
                <div className="space-y-1.5">
                  <Label htmlFor={`${prefix}-id`}>Plugin ID</Label>
                  <Input
                    id={`${prefix}-id`}
                    required
                    maxLength={64}
                    pattern="[a-z0-9]+(-[a-z0-9]+)*"
                    title="Use lowercase letters, numbers and single hyphens."
                    value={pluginId}
                    placeholder="release-checklist"
                    onChange={(e) => setPluginId(e.target.value.toLowerCase())}
                  />
                </div>
                <div className="space-y-1.5">
                  <Label htmlFor={`${prefix}-vis`}>Who can use it?</Label>
                  <NativeSelect
                    id={`${prefix}-vis`}
                    disabled={catalog.isLoading}
                    value={visibility}
                    onChange={(e) =>
                      setVisibility(
                        e.target.value === "private" ||
                          e.target.value === "public" ||
                          e.target.value === "inherit"
                          ? e.target.value
                          : "",
                      )
                    }
                  >
                    <NativeSelectOption value="">
                      {catalog.isLoading
                        ? "Loading access…"
                        : existing
                          ? "Keep current access"
                          : "Use publisher default"}
                    </NativeSelectOption>
                    <NativeSelectOption value="private">
                      {ns === me.namespace ? "Private" : "Team and invited groups"}
                    </NativeSelectOption>
                    <NativeSelectOption value="public">Everyone at the company</NativeSelectOption>
                    {existing && (
                      <NativeSelectOption value="inherit">Use publisher default</NativeSelectOption>
                    )}
                  </NativeSelect>
                </div>
                <label htmlFor={`${prefix}-changelog`} className="space-y-1.5 text-sm font-medium">
                  Release notes (optional)
                  <Input id={`${prefix}-changelog`} name="changelog" placeholder="What changed?" />
                </label>
                {canManageNs && visibility === "private" && (
                  <label htmlFor={`${prefix}-groups`} className="text-sm sm:col-span-2">
                    Additional security groups (comma-separated)
                    {ns === me.namespace && (
                      <span className="block text-muted-foreground">
                        {asksDetails
                          ? "Sharing a personal plugin needs its search details, below."
                          : "Sharing a personal plugin needs a discovery.yaml file in your upload."}
                      </span>
                    )}
                    <Input
                      id={`${prefix}-groups`}
                      value={groupList}
                      onChange={(e) => {
                        setGroupList(e.target.value);
                        if (ns === me.namespace) setDetailsOpen(true);
                      }}
                      placeholder="Existing grants stay in place"
                    />
                  </label>
                )}
              </div>
              {asksDetails && (
                <SearchDetailsFields
                  prefix={prefix}
                  details={details}
                  needed={needsDetails}
                  open={detailsOpen}
                  onOpenChange={setDetailsOpen}
                  onChange={(next) => {
                    setEdits(next);
                    setError("");
                  }}
                />
              )}
              <details>
                <summary className="cursor-pointer text-sm font-medium">
                  Name, tags and version (optional)
                </summary>
                <div className="mt-4 grid gap-3 text-sm sm:grid-cols-2">
                  <label htmlFor={`${prefix}-name`}>
                    Display name
                    <Input id={`${prefix}-name`} name="name" />
                  </label>
                  <label htmlFor={`${prefix}-tags`}>
                    Tags (comma-separated)
                    <Input id={`${prefix}-tags`} name="tags" />
                  </label>
                  <label htmlFor={`${prefix}-description`}>
                    Short description
                    <Input id={`${prefix}-description`} name="description" />
                  </label>
                  <label htmlFor={`${prefix}-version`}>
                    Version
                    <Input id={`${prefix}-version`} name="version" placeholder="Automatic" />
                  </label>
                </div>
              </details>
            </div>
          </CardContent>
        </Card>
        {error && (
          <p role="alert" className="text-sm whitespace-pre-line text-destructive wrap-anywhere">
            {error}
          </p>
        )}
        <div className="flex flex-col gap-3 sm:flex-row sm:items-center">
          <div className="min-w-0 flex-1 text-sm text-muted-foreground wrap-anywhere">
            {existing ? (
              <Link to="/p/$ns/$pkg" params={{ ns, pkg: id }}>
                {existing.name} · v{existing.version}
              </Link>
            ) : id ? (
              `${ns}/${id}`
            ) : (
              ""
            )}
          </div>
          <Button
            type="submit"
            className="min-w-44"
            disabled={catalog.isLoading || submitting || (!remote && !upload)}
          >
            {submitting
              ? "Publishing…"
              : existing
                ? "Publish new version"
                : remote
                  ? "Publish MCP server"
                  : "Publish plugin"}
          </Button>
        </div>
      </fieldset>
    </form>
  );
}

export function PublishPage(): ReactElement {
  const me = useMe();
  const [tab, setTab] = useState("agent");
  const agents = connectedAgents(primaryDevice(me.data));
  return (
    <div className="mx-auto max-w-3xl">
      <Page
        title="Publish a plugin"
        description="Start with a conversation or share something you’ve already built."
      >
        {me.isLoading ? (
          <Skeleton className="h-52" />
        ) : !me.data ? (
          <div role="alert">
            Couldn’t check your publishing access.
            <RefreshButton checks={{ account: me.refetch }} />
          </div>
        ) : (
          <Tabs
            value={tab}
            onValueChange={(v) => {
              if (v) setTab(v);
            }}
          >
            <TabsList className="h-auto max-w-full flex-wrap justify-start">
              <TabsTrigger value="agent">
                {agents.length === 1 ? "Ask " + agentList(agents) : "Ask your agent"}
              </TabsTrigger>
              <TabsTrigger value="upload">Upload files</TabsTrigger>
              <TabsTrigger value="remote">Connect MCP server</TabsTrigger>
            </TabsList>
            <div className="mt-4">
              <TabsContent value="agent">
                <AgentDraft me={me.data} />
              </TabsContent>
              <TabsContent value="upload" keepMounted>
                <DirectPublish me={me.data} remote={false} />
              </TabsContent>
              <TabsContent value="remote" keepMounted>
                <DirectPublish me={me.data} remote />
              </TabsContent>
            </div>
          </Tabs>
        )}
      </Page>
    </div>
  );
}
