/* MCP server editor form helpers and mcp.json serialization. */

import type { McpServerFacts } from "#api/client.ts";
import type { Transport } from "./catalog.ts";
import { referencedVariables } from "./mcp-parse.ts";
import type { HeaderTemplate, Runtime, ServerForm, VariableForm } from "./mcp-types.ts";
import { looksSecret } from "./mcp-validate.ts";

const mcpSchemaUrl = "https://agent-plugins.org/schemas/1.0.0/mcp.schema.json";
const bearerTemplateValue = `Bearer \${TOKEN}`;
const apiKeyTemplateValue = `\${KEY}`;

function variable(name: string, secret: boolean): VariableForm {
  return { description: "", helpUrl: "", name, required: true, secret, value: `\${${name}}` };
}

function headerTemplateEntry(template: HeaderTemplate): {
  readonly header: { readonly name: string; readonly value: string };
  readonly variableName: string | null;
} {
  if (template === "bearer") {
    return { header: { name: "Authorization", value: bearerTemplateValue }, variableName: "TOKEN" };
  }
  if (template === "api-key") {
    return { header: { name: "X-API-Key", value: apiKeyTemplateValue }, variableName: "KEY" };
  }
  return { header: { name: "", value: "" }, variableName: null };
}

function addHeader(server: ServerForm, template: HeaderTemplate): ServerForm {
  const added = headerTemplateEntry(template);
  const hasVar =
    added.variableName === null ||
    server.variables.some((entry) => entry.name === added.variableName);
  return {
    ...server,
    headers: [...server.headers, added.header],
    variables: hasVar
      ? server.variables
      : [...server.variables, variable(added.variableName, true)],
  };
}

function runtimeOf(command: string): Runtime | null {
  const base = command
    .trim()
    .toLowerCase()
    .replace(/\.exe$/u, "");
  if (base === "uv" || base === "uvx") {
    return "uv";
  }
  if (base === "node" || base === "npx") {
    return "node";
  }
  return base === "docker" ? "docker" : null;
}

function transportLabel(transport: string): string {
  if (transport === "stdio") {
    return "runs on the PC";
  }
  return transport === "sse" ? "online, SSE" : "online, Streamable HTTP";
}

function authLabel(auth: string | null): string | null {
  if (auth === "negotiate") {
    return "Windows sign-in (Negotiate)";
  }
  if (auth === "entra") {
    return "Microsoft Entra ID";
  }
  return auth === "oauth" ? "OAuth" : null;
}

function runtimeLabel(runtime: string): string {
  if (runtime === "uv") {
    return "uv (Python)";
  }
  if (runtime === "node") {
    return "Node.js";
  }
  return runtime === "docker" ? "Docker" : runtime;
}

function transportOf(server: ServerForm): Transport {
  return server.kind === "local" ? "stdio" : server.transport;
}

function factsOf(server: ServerForm): McpServerFacts {
  const local = server.kind === "local";
  const described = new Map(server.variables.map((entry) => [entry.name.trim(), entry]));
  const names = local
    ? server.variables.map((entry) => entry.name.trim()).filter((name) => name !== "")
    : referencedVariables(server);
  return {
    args: local ? server.args.map((arg) => arg.trim()).filter((arg) => arg !== "") : [],
    auth: local ? null : server.auth,
    command: local ? server.command.trim() : null,
    env: names.map((name) => {
      const entry = described.get(name);
      return {
        description:
          entry !== undefined && entry.description.trim() !== "" ? entry.description.trim() : null,
        helpUrl: entry !== undefined && entry.helpUrl.trim() !== "" ? entry.helpUrl.trim() : null,
        name,
        required: entry?.required ?? true,
        secret: entry?.secret ?? looksSecret(name),
      };
    }),
    headerNames: local
      ? []
      : server.headers.map((header) => header.name.trim()).filter((name) => name !== ""),
    name: server.name.trim(),
    remote: !local,
    runtime: local ? runtimeOf(server.command) : null,
    transport: transportOf(server),
    url: local ? null : server.url.trim(),
  };
}

function buildMetadata(entry: VariableForm): Record<string, unknown> | undefined {
  const meta: Record<string, unknown> = {};
  if (entry.description.trim() !== "") {
    meta["description"] = entry.description.trim();
  }
  if (!entry.required) {
    meta["required"] = false;
  }
  if (entry.secret) {
    meta["secret"] = true;
  }
  if (entry.helpUrl.trim() !== "") {
    meta["helpUrl"] = entry.helpUrl.trim();
  }
  return Object.keys(meta).length > 0 ? meta : undefined;
}

function serverToJson(server: ServerForm): Record<string, unknown> {
  const named = server.variables.filter((entry) => entry.name.trim() !== "");
  const envMetadata = Object.fromEntries(
    named.flatMap((entry) => {
      const meta = buildMetadata(entry);
      return meta === undefined ? [] : [[entry.name.trim(), meta]];
    }),
  );
  const metaPart = Object.keys(envMetadata).length > 0 ? { envMetadata } : {};
  if (server.kind === "remote") {
    const headers = Object.fromEntries(
      server.headers
        .filter((header) => header.name.trim() !== "")
        .map((header) => [header.name.trim(), header.value.trim()]),
    );
    return {
      type: server.transport,
      url: server.url.trim(),
      ...(Object.keys(headers).length > 0 ? { headers } : {}),
      ...(server.auth === "none" ? {} : { auth: server.auth }),
      ...metaPart,
    };
  }
  const env = Object.fromEntries(
    named.map((entry) => [
      entry.name.trim(),
      entry.value.trim() === "" ? `\${${entry.name.trim()}}` : entry.value.trim(),
    ]),
  );
  const args = server.args.map((arg) => arg.trim()).filter((arg) => arg !== "");
  return {
    command: server.command.trim(),
    type: "stdio",
    ...(args.length > 0 ? { args } : {}),
    ...(Object.keys(env).length > 0 ? { env } : {}),
    ...(server.cwd.trim() === "" ? {} : { cwd: server.cwd.trim() }),
    ...metaPart,
  };
}

function mcpJsonText(servers: readonly ServerForm[]): string {
  const doc = {
    $schema: mcpSchemaUrl,
    mcpServers: Object.fromEntries(
      servers.map((server) => [server.name.trim(), serverToJson(server)]),
    ),
  };
  return `${JSON.stringify(doc, null, 2)}\n`;
}

export { emptyServer, parseMcpJson, referencedVariables } from "./mcp-parse.ts";
export { mcpFormProblems } from "./mcp-validate.ts";
export {
  addHeader,
  authLabel,
  factsOf,
  mcpJsonText,
  mcpSchemaUrl,
  runtimeLabel,
  runtimeOf,
  transportLabel,
  transportOf,
  variable,
};
export type {
  FormProblem,
  HeaderForm,
  HeaderTemplate,
  McpAuth,
  Runtime,
  ServerForm,
  VariableForm,
} from "./mcp-types.ts";
