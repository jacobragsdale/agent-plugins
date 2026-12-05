import type { ServerForm } from "./mcp";
import { addHeader, buildMcpJson, emptyServer, mcpFormProblems, mcpJsonText, mcpSchemaUrl, parseMcpJson, referencedVariables, runtimeOf, variable } from "./mcp";

const remote: ServerForm = addHeader({ ...emptyServer("warehouse"), url: "https://mcp.contoso.internal/warehouse", auth: "negotiate" }, "bearer");

const local: ServerForm = {
  ...emptyServer("tickets"),
  kind: "local",
  command: "uvx",
  args: ["tickets-mcp", " --read-only ", ""],
  cwd: "",
  variables: [
    { ...variable("TICKETS_TOKEN", true), description: "Your personal ticket token.", helpUrl: "https://tickets.contoso.internal/tokens" },
    { ...variable("MODE", false), value: "safe", required: false }
  ]
};

describe("buildMcpJson", () => {
  it("writes a remote server with its headers, auth, and variable metadata", () => {
    expect(buildMcpJson([remote])).toEqual({
      $schema: mcpSchemaUrl,
      mcpServers: {
        warehouse: {
          type: "streamable-http",
          url: "https://mcp.contoso.internal/warehouse",
          headers: { Authorization: "Bearer ${TOKEN}" },
          auth: "negotiate",
          envMetadata: { TOKEN: { secret: true } }
        }
      }
    });
  });

  it("writes a local server with trimmed args, env, and only non-default metadata", () => {
    expect(buildMcpJson([local]).mcpServers["tickets"]).toEqual({
      type: "stdio",
      command: "uvx",
      args: ["tickets-mcp", "--read-only"],
      env: { TICKETS_TOKEN: "${TICKETS_TOKEN}", MODE: "safe" },
      envMetadata: { TICKETS_TOKEN: { description: "Your personal ticket token.", secret: true, helpUrl: "https://tickets.contoso.internal/tokens" }, MODE: { required: false } }
    });
  });

  it("leaves out what's empty or default, so a plain server stays a 1.0.0 document", () => {
    const plain = { ...emptyServer("plain"), url: "https://mcp.contoso.internal/plain" };
    expect(buildMcpJson([plain]).mcpServers["plain"]).toEqual({ type: "streamable-http", url: "https://mcp.contoso.internal/plain" });
    expect(buildMcpJson([{ ...plain, kind: "local", command: "npx", cwd: " /opt/tools " }]).mcpServers["plain"]).toEqual({ type: "stdio", command: "npx", cwd: "/opt/tools" });
  });

  it("keeps several servers under their names and ends the text with a newline", () => {
    const text = mcpJsonText([remote, local]);
    expect(Object.keys(buildMcpJson([remote, local]).mcpServers)).toEqual(["warehouse", "tickets"]);
    expect(text.endsWith("}\n")).toBe(true);
  });
});

describe("parseMcpJson", () => {
  it("reads back what the editor writes", () => {
    expect(parseMcpJson(mcpJsonText([remote, local]))).toEqual([remote, { ...local, args: ["tickets-mcp", "--read-only"] }]);
  });

  it("describes variables a document only references", () => {
    const [server] =
      parseMcpJson(JSON.stringify({ $schema: mcpSchemaUrl, mcpServers: { api: { type: "sse", url: "https://x.contoso.internal/${TENANT}/sse", headers: { "X-API-Key": "${API_KEY}" } } } })) ?? [];
    expect(server?.variables.map((entry) => [entry.name, entry.secret])).toEqual([
      ["TENANT", false],
      ["API_KEY", true]
    ]);
  });

  it("refuses anything that isn't an MCP document", () => {
    expect(parseMcpJson("not json")).toBeNull();
    expect(parseMcpJson(JSON.stringify({ mcpServers: { x: { type: "websocket" } } }))).toBeNull();
  });
});

describe("mcpFormProblems", () => {
  it("accepts a valid form", () => {
    expect(mcpFormProblems([remote, local])).toEqual([]);
  });

  it("needs a server, names, and an https address", () => {
    expect(mcpFormProblems([])).toEqual([{ path: "servers", message: "Add a server." }]);
    const paths = mcpFormProblems([
      { ...emptyServer(""), url: "http://mcp.contoso.internal" },
      { ...emptyServer("a"), url: "https://user:pw@mcp.contoso.internal" }
    ]).map((problem) => problem.path);
    expect(paths).toEqual(["servers[0].name", "servers[0].url", "servers[1].url"]);
    expect(mcpFormProblems([{ ...emptyServer("a"), url: "http://localhost:3000/mcp" }])).toEqual([]);
  });

  it("refuses duplicate server names", () => {
    expect(mcpFormProblems([remote, remote]).map((problem) => problem.message)).toContain("Another server is already called warehouse.");
  });

  it("refuses literal secrets in sensitive headers and env values", () => {
    const leaky = { ...remote, headers: [{ name: "Authorization", value: "Bearer abc123" }] };
    expect(mcpFormProblems([leaky])[0]?.message).toContain("can't hold a secret");
    const leakyEnv = { ...local, variables: [{ ...variable("API_KEY", false), value: "sk-123" }] };
    expect(mcpFormProblems([leakyEnv])[0]?.message).toContain("looks like a secret");
  });

  it("refuses paths as commands and bad variable names", () => {
    expect(mcpFormProblems([{ ...local, command: "./bin/server" }])[0]?.path).toBe("servers[0].command");
    expect(mcpFormProblems([{ ...local, variables: [variable("lower", false)] }])[0]?.path).toBe("servers[0].variables[0]");
    expect(mcpFormProblems([{ ...local, variables: [variable("PLUGIN_ROOT", false)] }])[0]?.message).toBe("PLUGIN_ROOT is reserved.");
    expect(mcpFormProblems([{ ...local, variables: [{ ...variable("X", false), helpUrl: "tickets page" }] }])[0]?.message).toContain("help link");
  });
});

describe("editor helpers", () => {
  it("adds header templates with their variable once", () => {
    const twice = addHeader(addHeader(emptyServer("a"), "bearer"), "api-key");
    expect(twice.headers).toEqual([
      { name: "Authorization", value: "Bearer ${TOKEN}" },
      { name: "X-API-Key", value: "${KEY}" }
    ]);
    expect(twice.variables.map((entry) => entry.name)).toEqual(["TOKEN", "KEY"]);
    expect(addHeader(twice, "bearer").variables).toHaveLength(2);
    expect(addHeader(emptyServer("a"), "custom").variables).toEqual([]);
  });

  it("finds referenced variables", () => {
    expect(referencedVariables({ ...remote, url: "https://${HOST}/mcp" })).toEqual(["HOST", "TOKEN"]);
    expect(referencedVariables({ ...local, args: ["--tenant", "${TENANT}"] })).toEqual(["TENANT", "TICKETS_TOKEN"]);
  });

  it("knows which runtime a command needs", () => {
    expect(runtimeOf("uvx")).toBe("uv");
    expect(runtimeOf("NPX.exe")).toBe("node");
    expect(runtimeOf("docker")).toBe("docker");
    expect(runtimeOf("my-server")).toBeNull();
  });
});
