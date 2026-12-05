import type { McpFacts } from "./api";
import { strictestTier, trustCopy, trustTierOf } from "./trust";

type Server = Pick<McpFacts, "transport" | "url" | "command" | "args">;

const internal: Server = { transport: "streamable-http", url: "https://mcp.contoso.internal/warehouse", command: null, args: [] };
const second: Server = { transport: "streamable-http", url: "https://mcp.contoso.internal/tickets", command: null, args: [] };
const legacy: Server = { transport: "sse", url: "https://tickets.example.com/sse", command: null, args: [] };
const local: Server = { transport: "stdio", url: null, command: "uvx", args: ["warehouse-mcp", "--read-only"] };

describe("trustCopy", () => {
  it("says an internal remote server connects rather than runs", () => {
    const copy = trustCopy("internal-remote", [internal]);
    expect(copy?.summary).toBe("Connects your AI apps to https://mcp.contoso.internal/warehouse.");
    expect(copy?.detail).toContain("runs nothing on your PC");
    expect(copy?.summary).not.toContain("runs a program");
  });

  it("names every address, briefly", () => {
    expect(trustCopy("internal-remote", [internal, second])?.summary).toBe("Connects your AI apps to https://mcp.contoso.internal/warehouse and https://mcp.contoso.internal/tickets.");
    expect(trustCopy("internal-remote", [internal, second, legacy])?.summary).toContain("https://mcp.contoso.internal/warehouse and 2 more");
  });

  it("flags external servers for review", () => {
    const copy = trustCopy("external-remote", [legacy]);
    expect(copy?.label).toBe("Outside service");
    expect(copy?.detail).toContain("An admin checks it");
  });

  it("shows a local server's exact command", () => {
    const copy = trustCopy("local", [local]);
    expect(copy?.summary).toBe("Runs a program on your PC: uvx warehouse-mcp --read-only.");
    expect(copy?.badge).toBe("badge rejected");
  });

  it("has nothing to say without servers", () => {
    expect(trustCopy(null, [])).toBeNull();
  });
});

describe("trustTierOf", () => {
  it("trusts the server's tier, and otherwise assumes the most cautious one", () => {
    expect(trustTierOf("internal-remote", [local])).toBe("internal-remote");
    expect(trustTierOf(null, [internal, local])).toBe("local");
    expect(trustTierOf(undefined, [internal])).toBe("external-remote");
    expect(trustTierOf(null, [])).toBeNull();
  });
});

describe("strictestTier", () => {
  it("takes local over external over internal", () => {
    expect(strictestTier(["internal-remote", "local", "external-remote"])).toBe("local");
    expect(strictestTier(["internal-remote", "external-remote"])).toBe("external-remote");
    expect(strictestTier([])).toBeNull();
  });
});
