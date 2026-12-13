/* Parsing an existing mcp.json back into ServerForm entries for editing. */

import { z } from "zod";

import type { ServerForm, VariableForm } from "./mcp-types.ts";
import { looksSecret } from "./mcp-validate.ts";

const metadataSchema = z.object({
  description: z.string().optional(),
  helpUrl: z.string().optional(),
  required: z.boolean().optional(),
  secret: z.boolean().optional(),
});
const metadataMapSchema = z.record(z.string(), metadataSchema).optional();
const stringMapSchema = z.record(z.string(), z.string()).optional();
const stdioServerSchema = z.object({
  args: z.array(z.string()).optional(),
  command: z.string(),
  cwd: z.string().optional(),
  env: stringMapSchema,
  envMetadata: metadataMapSchema,
  type: z.literal("stdio"),
});
const remoteServerSchema = z.object({
  auth: z.enum(["none", "negotiate", "entra", "oauth"]).optional(),
  envMetadata: metadataMapSchema,
  headers: stringMapSchema,
  type: z.enum(["streamable-http", "sse"]),
  url: z.string(),
});
const serverEntrySchema = z.discriminatedUnion("type", [stdioServerSchema, remoteServerSchema]);
const documentSchema = z.object({ mcpServers: z.record(z.string(), serverEntrySchema) });

const referencePattern = /\$\{(?<varName>[A-Za-z_][A-Za-z0-9_]*)\}/gu;

function emptyServer(name = ""): ServerForm {
  return {
    args: [],
    auth: "none",
    command: "",
    cwd: "",
    headers: [],
    kind: "remote",
    name,
    transport: "streamable-http",
    url: "",
    variables: [],
  };
}

function referencedVariables(server: ServerForm): string[] {
  const texts =
    server.kind === "remote"
      ? [server.url, ...server.headers.map((header) => header.value)]
      : [
          server.command,
          ...server.args,
          server.cwd,
          ...server.variables.map((entry) => entry.value),
        ];
  return [
    ...new Set(
      texts.flatMap((text) =>
        [...text.matchAll(referencePattern)].map((hit) => hit.groups?.["varName"] ?? ""),
      ),
    ),
  ];
}

function buildVariables(
  env: Readonly<Record<string, string>>,
  described: Readonly<Record<string, z.infer<typeof metadataSchema>>>,
  referenced: readonly string[],
): VariableForm[] {
  const names = [...new Set([...Object.keys(env), ...referenced, ...Object.keys(described)])];
  return names.map((name) => {
    const meta = described[name] ?? {};
    return {
      description: meta.description ?? "",
      helpUrl: meta.helpUrl ?? "",
      name,
      required: meta.required ?? true,
      secret: meta.secret ?? looksSecret(name),
      value: env[name] ?? `\${${name}}`,
    };
  });
}

function entryToForm(name: string, server: z.infer<typeof serverEntrySchema>): ServerForm {
  if (server.type === "stdio") {
    const base: ServerForm = {
      ...emptyServer(name),
      args: server.args ?? [],
      command: server.command,
      cwd: server.cwd ?? "",
      kind: "local",
    };
    return {
      ...base,
      variables: buildVariables(
        server.env ?? {},
        server.envMetadata ?? {},
        referencedVariables(base),
      ),
    };
  }
  const headers = Object.entries(server.headers ?? {}).map(([header, value]) => ({
    name: header,
    value,
  }));
  const base: ServerForm = {
    ...emptyServer(name),
    auth: server.auth ?? "none",
    headers,
    transport: server.type,
    url: server.url,
  };
  return {
    ...base,
    variables: buildVariables({}, server.envMetadata ?? {}, referencedVariables(base)),
  };
}

function parseMcpJson(text: string): ServerForm[] | null {
  try {
    const parsed = documentSchema.safeParse(JSON.parse(text));
    if (!parsed.success) {
      return null;
    }
    return Object.entries(parsed.data.mcpServers).map(([name, server]) =>
      entryToForm(name, server),
    );
  } catch {
    return null;
  }
}

export { emptyServer, parseMcpJson, referencedVariables };
