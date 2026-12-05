// The MCP server editor's form and the mcp.json it writes. Pure functions, covered by mcp.spec.ts.

import { z } from "zod";
import type { McpAuth, McpFacts, Runtime, Transport } from "./api";
import { mcpAuthSchema } from "./api";

export const mcpSchemaUrl = "https://agent-plugins.org/schemas/1.0.0/mcp.schema.json";

/** An environment variable the server reads: its value (local servers only) and what people need to know to set it. */
export interface VariableForm {
  readonly name: string;
  /** For a local server's `env`: usually `${NAME}`, so each person supplies their own. Ignored for a remote server. */
  readonly value: string;
  readonly description: string;
  readonly required: boolean;
  readonly secret: boolean;
  /** Where to get a value, such as an internal token page. */
  readonly helpUrl: string;
}

export interface HeaderForm {
  readonly name: string;
  readonly value: string;
}

export interface ServerForm {
  /** The key under `mcpServers`. */
  readonly name: string;
  readonly kind: "remote" | "local";
  readonly transport: "streamable-http" | "sse";
  readonly url: string;
  readonly auth: McpAuth;
  readonly headers: readonly HeaderForm[];
  readonly command: string;
  /** One argument per entry, as typed. */
  readonly args: readonly string[];
  readonly cwd: string;
  readonly variables: readonly VariableForm[];
}

export function emptyServer(name = ""): ServerForm {
  return { name, kind: "remote", transport: "streamable-http", url: "", auth: "none", headers: [], command: "", args: [], cwd: "", variables: [] };
}

export function variable(name: string, secret: boolean): VariableForm {
  return { name, value: `\${${name}}`, description: "", required: true, secret, helpUrl: "" };
}

/** The header templates the editor offers: a bearer token, an API key, or a header of the publisher's own. */
export type HeaderTemplate = "bearer" | "api-key" | "custom";

/** Adds a header from a template, and the variable it reads when there isn't one by that name yet. */
export function addHeader(server: ServerForm, template: HeaderTemplate): ServerForm {
  const added: { readonly header: HeaderForm; readonly variable: string | null } =
    template === "bearer"
      ? { header: { name: "Authorization", value: "Bearer ${TOKEN}" }, variable: "TOKEN" }
      : template === "api-key"
        ? { header: { name: "X-API-Key", value: "${KEY}" }, variable: "KEY" }
        : { header: { name: "", value: "" }, variable: null };
  const needed = added.variable;
  return {
    ...server,
    headers: [...server.headers, added.header],
    variables: needed === null || server.variables.some((entry) => entry.name === needed) ? server.variables : [...server.variables, variable(needed, true)]
  };
}

const reference = /\$\{([A-Za-z_][A-Za-z0-9_]*)\}/gu;

/** Every `${NAME}` the server reads, in the order they first appear. */
export function referencedVariables(server: ServerForm): string[] {
  const texts =
    server.kind === "remote" ? [server.url, ...server.headers.map((header) => header.value)] : [server.command, ...server.args, server.cwd, ...server.variables.map((entry) => entry.value)];
  return [...new Set(texts.flatMap((text) => [...text.matchAll(reference)].map((match) => match[1] ?? "")))];
}

/** A local server's runtime, which people need before it can start: `uvx` needs uv, `npx` needs Node.js. */
export function runtimeOf(command: string): Runtime | null {
  switch (
    command
      .trim()
      .toLowerCase()
      .replace(/\.exe$/u, "")
  ) {
    case "uv":
    case "uvx":
      return "uv";
    case "node":
    case "npx":
      return "node";
    case "docker":
      return "docker";
    default:
      return null;
  }
}

export function transportLabel(transport: Transport): string {
  switch (transport) {
    case "stdio":
      return "runs on the PC";
    case "streamable-http":
      return "online, Streamable HTTP";
    case "sse":
      return "online, SSE";
  }
}

/** How a remote server signs people in, or null when it doesn't. */
export function authLabel(auth: McpAuth): string | null {
  switch (auth) {
    case "none":
      return null;
    case "negotiate":
      return "Windows sign-in (Negotiate)";
    case "entra":
      return "Microsoft Entra ID";
  }
}

export function runtimeLabel(runtime: Runtime): string {
  switch (runtime) {
    case "uv":
      return "uv (Python)";
    case "node":
      return "Node.js";
    case "docker":
      return "Docker";
  }
}

export function transportOf(server: ServerForm): Transport {
  return server.kind === "local" ? "stdio" : server.transport;
}

/** What the package's page will say about the server, from the form, for the editor's preview. */
export function factsOf(server: ServerForm): McpFacts {
  const local = server.kind === "local";
  const described = new Map(server.variables.map((entry) => [entry.name.trim(), entry]));
  const names = local ? server.variables.map((entry) => entry.name.trim()).filter((name) => name !== "") : referencedVariables(server);
  return {
    name: server.name.trim(),
    transport: transportOf(server),
    url: local ? null : server.url.trim(),
    command: local ? server.command.trim() : null,
    args: local ? server.args.map((arg) => arg.trim()).filter((arg) => arg !== "") : [],
    auth: local ? null : server.auth,
    runtime: local ? runtimeOf(server.command) : null,
    headerNames: local ? [] : server.headers.map((header) => header.name.trim()).filter((name) => name !== ""),
    env: names.map((name) => {
      const entry = described.get(name);
      return {
        name,
        required: entry?.required ?? true,
        secret: entry?.secret ?? looksSecret(name),
        description: (entry?.description.trim() ?? "") === "" ? null : (entry?.description.trim() ?? null),
        helpUrl: (entry?.helpUrl.trim() ?? "") === "" ? null : (entry?.helpUrl.trim() ?? null)
      };
    })
  };
}

type Json = string | boolean | readonly string[] | { readonly [key: string]: Json };

function nonEmpty(entries: readonly (readonly [string, Json | null])[]): Record<string, Json> {
  return Object.fromEntries(entries.filter((entry): entry is readonly [string, Json] => entry[1] !== null));
}

/** What a variable's metadata says beyond the defaults (required, not secret); null when nothing. */
function metadata(entry: VariableForm): Record<string, Json> | null {
  const fields = nonEmpty([
    ["description", entry.description.trim() === "" ? null : entry.description.trim()],
    ["required", entry.required ? null : false],
    ["secret", entry.secret ? true : null],
    ["helpUrl", entry.helpUrl.trim() === "" ? null : entry.helpUrl.trim()]
  ]);
  return Object.keys(fields).length === 0 ? null : fields;
}

function serverJson(server: ServerForm): Record<string, Json> {
  const named = server.variables.filter((entry) => entry.name.trim() !== "");
  const envMetadata = Object.fromEntries(
    named.flatMap((entry) => {
      const meta = metadata(entry);
      return meta === null ? [] : [[entry.name.trim(), meta] as const];
    })
  );
  const extras = nonEmpty([["envMetadata", Object.keys(envMetadata).length === 0 ? null : envMetadata]]);
  if (server.kind === "remote") {
    const headers = Object.fromEntries(server.headers.filter((header) => header.name.trim() !== "").map((header) => [header.name.trim(), header.value.trim()]));
    return nonEmpty([
      ["type", server.transport],
      ["url", server.url.trim()],
      ["headers", Object.keys(headers).length === 0 ? null : headers],
      ["auth", server.auth === "none" ? null : server.auth],
      ...Object.entries(extras)
    ]);
  }

  const env = Object.fromEntries(named.map((entry) => [entry.name.trim(), entry.value.trim() === "" ? `\${${entry.name.trim()}}` : entry.value.trim()]));
  const args = server.args.map((arg) => arg.trim()).filter((arg) => arg !== "");
  return nonEmpty([
    ["type", "stdio"],
    ["command", server.command.trim()],
    ["args", args.length === 0 ? null : args],
    ["env", Object.keys(env).length === 0 ? null : env],
    ["cwd", server.cwd.trim() === "" ? null : server.cwd.trim()],
    ...Object.entries(extras)
  ]);
}

/** The mcp.json the editor publishes: the 1.0.0 document plus V2's optional `auth` and `envMetadata`. */
export function buildMcpJson(servers: readonly ServerForm[]): { readonly $schema: string; readonly mcpServers: Record<string, Record<string, Json>> } {
  return { $schema: mcpSchemaUrl, mcpServers: Object.fromEntries(servers.map((server) => [server.name.trim(), serverJson(server)])) };
}

export function mcpJsonText(servers: readonly ServerForm[]): string {
  return `${JSON.stringify(buildMcpJson(servers), null, 2)}\n`;
}

export interface FormProblem {
  /** Where in the form, such as `servers[0].url`. */
  readonly path: string;
  readonly message: string;
}

const serverNamePattern = /^[A-Za-z0-9][A-Za-z0-9_-]{0,63}$/u;
const variablePattern = /^[A-Z0-9_]+$/u;
const sensitiveHeaders = new Set(["authorization", "proxy-authorization", "x-api-key", "api-key"]);
/** A sensitive header must be `${NAME}` or a scheme and `${NAME}`, never a literal secret. */
const sensitiveValue = /^(?:[A-Za-z]+ )?\$\{[A-Z0-9_]+\}$/u;
/** Words in a variable's name that mean its value is a secret, as the server's scan reads them. */
const secretWords = new Set(["token", "secret", "password", "passwd", "pwd", "key", "apikey", "credential", "credentials", "auth", "authorization", "cookie"]);

function looksSecret(name: string): boolean {
  return name
    .toLowerCase()
    .split(/[_-]/u)
    .some((word) => secretWords.has(word));
}

function urlProblem(text: string): string | null {
  let url: URL;
  try {
    url = new URL(text);
  } catch {
    return "Enter the full address, starting with https://.";
  }

  if (url.username !== "" || url.password !== "") {
    return "Leave the user name and password out of the address; use a header instead.";
  }

  const local = ["localhost", "127.0.0.1", "[::1]"].includes(url.hostname);
  return url.protocol === "https:" || (url.protocol === "http:" && local) ? null : "The address must start with https://.";
}

function remoteProblems(server: ServerForm, at: string): FormProblem[] {
  const problems: FormProblem[] = [];
  const url = server.url.trim();
  const urlIssue = url === "" ? "Enter the server's address." : urlProblem(url);
  if (urlIssue !== null) {
    problems.push({ path: `${at}.url`, message: urlIssue });
  }

  const seen = new Set<string>();
  server.headers.forEach((header, index) => {
    const name = header.name.trim();
    const path = `${at}.headers[${String(index)}]`;
    if (name === "" || !/^[A-Za-z0-9-]+$/u.test(name)) {
      problems.push({ path, message: "A header name uses letters, digits, and hyphens." });
    } else if (seen.has(name.toLowerCase())) {
      problems.push({ path, message: `${name} is set twice.` });
    } else if (sensitiveHeaders.has(name.toLowerCase()) && !sensitiveValue.test(header.value.trim())) {
      problems.push({ path, message: `${name} can't hold a secret itself. Use a variable, like Bearer \${TOKEN}.` });
    }

    seen.add(name.toLowerCase());
  });
  return problems;
}

function localProblems(server: ServerForm, at: string): FormProblem[] {
  const problems: FormProblem[] = [];
  const command = server.command.trim();
  if (command === "") {
    problems.push({ path: `${at}.command`, message: "Enter the command that starts the server, like uvx or npx." });
  } else if (/[/\\\n]/u.test(command) || command.startsWith(".")) {
    problems.push({ path: `${at}.command`, message: "Use a command on the PATH, like uvx or npx, not a path to a file in the package." });
  }

  const cwd = server.cwd.trim();
  if (cwd.startsWith("./") || cwd.includes("${PLUGIN_ROOT}") || cwd.includes("${PLUGIN_DATA}")) {
    problems.push({ path: `${at}.cwd`, message: "The working folder can't be inside the package." });
  }

  return problems;
}

function variableProblems(server: ServerForm, at: string): FormProblem[] {
  const problems: FormProblem[] = [];
  const seen = new Set<string>();
  server.variables.forEach((entry, index) => {
    const name = entry.name.trim();
    const path = `${at}.variables[${String(index)}]`;
    if (!variablePattern.test(name)) {
      problems.push({ path, message: "A variable name uses capital letters, digits, and underscores, like API_TOKEN." });
    } else if (name === "PLUGIN_ROOT" || name === "PLUGIN_DATA") {
      problems.push({ path, message: `${name} is reserved.` });
    } else if (seen.has(name)) {
      problems.push({ path, message: `${name} is listed twice.` });
    } else if (server.kind === "local" && (entry.secret || looksSecret(name)) && entry.value.trim() !== "" && !entry.value.includes("${")) {
      problems.push({ path, message: `${name} looks like a secret, so don't publish its value. Use \${${name}} and let each person set it.` });
    }

    if (entry.helpUrl.trim() !== "" && urlProblem(entry.helpUrl.trim()) !== null) {
      problems.push({ path, message: `The help link for ${name === "" ? "this variable" : name} must be a full https:// address.` });
    }

    seen.add(name);
  });
  return problems;
}

/** Everything that would stop the server's checks, said where the publisher can fix it. */
export function mcpFormProblems(servers: readonly ServerForm[]): FormProblem[] {
  if (servers.length === 0) {
    return [{ path: "servers", message: "Add a server." }];
  }

  const names = servers.map((server) => server.name.trim());
  return servers.flatMap((server, index) => {
    const at = `servers[${String(index)}]`;
    const name = server.name.trim();
    const nameProblem = !serverNamePattern.test(name)
      ? "Name the server with up to 64 letters, digits, hyphens, and underscores."
      : names.indexOf(name) !== index
        ? `Another server is already called ${name}.`
        : null;
    return [
      ...(nameProblem === null ? [] : [{ path: `${at}.name`, message: nameProblem }]),
      ...(server.kind === "remote" ? remoteProblems(server, at) : localProblems(server, at)),
      ...variableProblems(server, at)
    ];
  });
}

const stringMap = z.record(z.string(), z.string());
const metadataSchema = z.object({ description: z.string().optional(), required: z.boolean().optional(), secret: z.boolean().optional(), helpUrl: z.string().optional() });
const documentSchema = z.object({
  mcpServers: z.record(
    z.string(),
    z.discriminatedUnion("type", [
      z.object({
        type: z.literal("stdio"),
        command: z.string(),
        args: z.array(z.string()).optional(),
        env: stringMap.optional(),
        cwd: z.string().optional(),
        envMetadata: z.record(z.string(), metadataSchema).optional()
      }),
      z.object({
        type: z.enum(["streamable-http", "sse"]),
        url: z.string(),
        headers: stringMap.optional(),
        auth: mcpAuthSchema.optional(),
        envMetadata: z.record(z.string(), metadataSchema).optional()
      })
    ])
  )
});

function variablesFrom(env: Readonly<Record<string, string>>, described: Readonly<Record<string, z.infer<typeof metadataSchema>>>, referenced: readonly string[]): VariableForm[] {
  const names = [...new Set([...Object.keys(env), ...referenced, ...Object.keys(described)])];
  return names.map((name) => {
    const meta = described[name] ?? {};
    return { name, value: env[name] ?? `\${${name}}`, description: meta.description ?? "", required: meta.required ?? true, secret: meta.secret ?? looksSecret(name), helpUrl: meta.helpUrl ?? "" };
  });
}

/** The editor's form from a published mcp.json, to start a new version from; null when it isn't one. */
export function parseMcpJson(text: string): ServerForm[] | null {
  let json: unknown;
  try {
    json = JSON.parse(text);
  } catch {
    return null;
  }

  const parsed = documentSchema.safeParse(json);
  if (!parsed.success) {
    return null;
  }

  return Object.entries(parsed.data.mcpServers).map(([name, server]) => {
    if (server.type === "stdio") {
      const form: ServerForm = { ...emptyServer(name), kind: "local", command: server.command, args: server.args ?? [], cwd: server.cwd ?? "" };
      return { ...form, variables: variablesFrom(server.env ?? {}, server.envMetadata ?? {}, referencedVariables(form)) };
    }

    const headers = Object.entries(server.headers ?? {}).map(([header, value]) => ({ name: header, value }));
    const form: ServerForm = { ...emptyServer(name), transport: server.type, url: server.url, auth: server.auth ?? "none", headers };
    return { ...form, variables: variablesFrom({}, server.envMetadata ?? {}, referencedVariables(form)) };
  });
}
