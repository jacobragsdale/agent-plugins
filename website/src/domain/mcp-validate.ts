/* Validation helpers for MCP server editor forms. */

import type { FormProblem, HeaderForm, ServerForm, VariableForm } from "./mcp-types.ts";

const serverNamePattern = /^[A-Za-z0-9][A-Za-z0-9_-]{0,63}$/u;
const variablePattern = /^[A-Z0-9_]+$/u;
const sensitiveHeaders = new Set(["authorization", "proxy-authorization", "x-api-key", "api-key"]);
const sensitiveValue = /^(?:[A-Za-z]+ )?\$\{[A-Z0-9_]+\}$/u;
const secretWords = new Set([
  "token",
  "secret",
  "password",
  "passwd",
  "pwd",
  "key",
  "apikey",
  "credential",
  "credentials",
  "auth",
  "authorization",
  "cookie",
]);
const pluginRootPlaceholder = `\${PLUGIN_ROOT}`;
const pluginDataPlaceholder = `\${PLUGIN_DATA}`;

function looksSecret(name: string): boolean {
  return name
    .toLowerCase()
    .split(/[_-]/u)
    .some((word) => secretWords.has(word));
}

function urlProblem(text: string): string | null {
  try {
    const url = new URL(text);
    if (url.username !== "" || url.password !== "") {
      return "Leave the user name and password out of the address; use a header instead.";
    }
    const local = ["localhost", "127.0.0.1", "[::1]"].includes(url.hostname);
    return url.protocol === "https:" || (url.protocol === "http:" && local)
      ? null
      : "The address must start with https://.";
  } catch {
    return "Enter the full address, starting with https://.";
  }
}

function headerProblem(header: HeaderForm, seen: ReadonlySet<string>): string | null {
  const name = header.name.trim();
  if (name === "" || !/^[A-Za-z0-9-]+$/u.test(name)) {
    return "A header name uses letters, digits, and hyphens.";
  }
  if (seen.has(name.toLowerCase())) {
    return `${name} is set twice.`;
  }
  if (sensitiveHeaders.has(name.toLowerCase()) && !sensitiveValue.test(header.value.trim())) {
    return `${name} can't hold a secret itself. Use a variable like Bearer \${TOKEN}.`;
  }
  return null;
}

function headerProblems(server: ServerForm, prefix: string): FormProblem[] {
  const problems: FormProblem[] = [];
  const seen = new Set<string>();
  for (const [index, header] of server.headers.entries()) {
    const issue = headerProblem(header, seen);
    if (issue !== null) {
      problems.push({ message: issue, path: `${prefix}.headers[${String(index)}]` });
    }
    seen.add(header.name.trim().toLowerCase());
  }
  return problems;
}

function remoteProblems(server: ServerForm, prefix: string): FormProblem[] {
  const trimmedUrl = server.url.trim();
  const urlIssue = trimmedUrl === "" ? "Enter the server's address." : urlProblem(trimmedUrl);
  const urlProblems = urlIssue === null ? [] : [{ message: urlIssue, path: `${prefix}.url` }];
  return [...urlProblems, ...headerProblems(server, prefix)];
}

function localProblems(server: ServerForm, prefix: string): FormProblem[] {
  const problems: FormProblem[] = [];
  const cmd = server.command.trim();
  if (cmd === "") {
    problems.push({
      message: "Enter the command that starts the server, like uvx or npx.",
      path: `${prefix}.command`,
    });
  } else if (/[/\\\n]/u.test(cmd) || cmd.startsWith(".")) {
    problems.push({
      message: "Use a command on the PATH, like uvx or npx, not a path to a file in the package.",
      path: `${prefix}.command`,
    });
  }
  const cwd = server.cwd.trim();
  if (
    cwd.startsWith("./") ||
    cwd.includes(pluginRootPlaceholder) ||
    cwd.includes(pluginDataPlaceholder)
  ) {
    problems.push({
      message: "The working folder can't be inside the package.",
      path: `${prefix}.cwd`,
    });
  }
  return problems;
}

function singleVariableProblem(
  server: ServerForm,
  entry: VariableForm,
  seen: ReadonlySet<string>,
): string | null {
  const name = entry.name.trim();
  if (!variablePattern.test(name)) {
    return "A variable name uses capital letters, digits, and underscores.";
  }
  if (name === "PLUGIN_ROOT" || name === "PLUGIN_DATA") {
    return `${name} is reserved.`;
  }
  if (seen.has(name)) {
    return `${name} is listed twice.`;
  }
  const isLiteralSecret =
    server.kind === "local" &&
    (entry.secret || looksSecret(name)) &&
    entry.value.trim() !== "" &&
    !entry.value.includes("${");
  return isLiteralSecret
    ? `${name} looks like a secret; use \${${name}} instead of a literal.`
    : null;
}

function variableHelpIssue(entry: VariableForm): string | null {
  const helpUrl = entry.helpUrl.trim();
  return helpUrl !== "" && urlProblem(helpUrl) !== null
    ? "The help link must start with https://."
    : null;
}

function variableProblems(server: ServerForm, prefix: string): FormProblem[] {
  const problems: FormProblem[] = [];
  const seen = new Set<string>();
  for (const [index, entry] of server.variables.entries()) {
    const path = `${prefix}.variables[${String(index)}]`;
    const issue = singleVariableProblem(server, entry, seen) ?? variableHelpIssue(entry);
    if (issue !== null) {
      problems.push({ message: issue, path });
    }
    seen.add(entry.name.trim());
  }
  return problems;
}

function serverNameProblem(name: string, names: readonly string[], index: number): string | null {
  if (!serverNamePattern.test(name)) {
    return "Name the server with up to 64 letters, digits, hyphens, and underscores.";
  }
  return names.indexOf(name) === index ? null : `Another server is already called ${name}.`;
}

function mcpFormProblems(servers: readonly ServerForm[]): FormProblem[] {
  if (servers.length === 0) {
    return [{ message: "Add a server.", path: "servers" }];
  }
  const names = servers.map((server) => server.name.trim());
  return servers.flatMap((server, index) => {
    const prefix = `servers[${String(index)}]`;
    const nameProblem = serverNameProblem(server.name.trim(), names, index);
    return [
      ...(nameProblem === null ? [] : [{ message: nameProblem, path: `${prefix}.name` }]),
      ...(server.kind === "remote"
        ? remoteProblems(server, prefix)
        : localProblems(server, prefix)),
      ...variableProblems(server, prefix),
    ];
  });
}

export { looksSecret, mcpFormProblems };
