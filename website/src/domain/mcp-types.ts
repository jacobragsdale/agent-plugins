/* Shared types for MCP server forms. */

type McpAuth = "none" | "negotiate" | "entra" | "oauth";
type Runtime = "uv" | "node" | "docker";
type HeaderTemplate = "bearer" | "api-key" | "custom";

interface VariableForm {
  readonly name: string;
  readonly value: string;
  readonly description: string;
  readonly required: boolean;
  readonly secret: boolean;
  readonly helpUrl: string;
}

interface HeaderForm {
  readonly name: string;
  readonly value: string;
}

interface ServerForm {
  readonly name: string;
  readonly kind: "remote" | "local";
  readonly transport: "streamable-http" | "sse";
  readonly url: string;
  readonly auth: McpAuth;
  readonly headers: readonly HeaderForm[];
  readonly command: string;
  readonly args: readonly string[];
  readonly cwd: string;
  readonly variables: readonly VariableForm[];
}

interface FormProblem {
  readonly path: string;
  readonly message: string;
}

export type { FormProblem, HeaderForm, HeaderTemplate, McpAuth, Runtime, ServerForm, VariableForm };
