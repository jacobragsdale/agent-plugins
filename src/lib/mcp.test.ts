import { describe, expect, it } from "vitest";
import type { McpTestReport } from "../ipc/schemas";
import { missingRequired, serverRef, strictestTier, testableConnectors, testSummary, trustCopy, whatRuns } from "./mcp";
import { fixtureState, makeConnector } from "./testing";

const failed: McpTestReport = { ok: false, transport: "streamable-http", httpStatus: null, errorKind: null, missingEnv: [], missingRuntime: null, serverName: null, toolCount: null, message: "" };

describe("trust tiers", () => {
  it("tells a person what each tier means for them", () => {
    expect(trustCopy("internal-remote").color).toBe("green");
    expect(trustCopy("internal-remote").explanation).toContain("Nothing runs on this computer");
    expect(trustCopy("external-remote").color).toBe("amber");
    expect(trustCopy("external-remote").explanation).toContain("outside the company");
    expect(trustCopy("local")).toMatchObject({ label: "Runs on this PC", color: "red" });
    expect(trustCopy("local").explanation).toContain("Starts a program on this computer");
  });

  it("rates several servers by the most careful tier", () => {
    expect(strictestTier(["internal-remote", "local", "external-remote"])).toBe("local");
    expect(strictestTier(["internal-remote", "external-remote"])).toBe("external-remote");
    expect(strictestTier([])).toBeNull();
  });
});

describe("what runs", () => {
  it("names the address a remote server connects to, and whether it signs in", () => {
    expect(whatRuns(makeConnector({}))).toBe("Connects to https://warehouse.contoso.internal/mcp and signs in as you.");
    expect(whatRuns(makeConnector({ auth: null }))).toBe("Connects to https://warehouse.contoso.internal/mcp.");
  });

  it("names the program a local server starts", () => {
    expect(whatRuns(makeConnector({ url: null, command: "uvx", transport: "stdio", trustTier: "local" }))).toBe("Starts uvx on this computer.");
    expect(whatRuns(makeConnector({ url: null, command: null }))).toBe("Sends your requests to warehouse.contoso.internal.");
  });

  it("lists required settings that aren't set, by name only", () => {
    expect(missingRequired(makeConnector({}))).toEqual(["WAREHOUSE_REGION"]);
  });
});

describe("Test connection", () => {
  const warehouse = fixtureState.items.find((item) => item.id === "data-team/warehouse");

  it("names one server of a package", () => {
    expect(warehouse === undefined ? null : serverRef(warehouse, makeConnector({}))).toBe("data-team/warehouse/query");
  });

  it("tests only servers that are in an app", () => {
    expect(warehouse === undefined ? null : testableConnectors(warehouse)).toEqual([]);
    expect(warehouse === undefined ? null : testableConnectors({ ...warehouse, connectors: [makeConnector({ installedApps: ["Cursor"] })] })).toHaveLength(1);
  });

  it("says a working server answered, with its tools", () => {
    expect(testSummary("Warehouse", { ...failed, ok: true, toolCount: 3 })).toEqual({ text: "Warehouse is working: it answered and offers 3 tools.", ok: true });
    expect(testSummary("Warehouse", { ...failed, ok: true }).text).toBe("Warehouse is working: it answered.");
  });

  it("says what to do about a failure", () => {
    expect(testSummary("Warehouse", { ...failed, httpStatus: 401, errorKind: "auth_401", message: "Unauthorized." })).toEqual({
      text: "Warehouse didn't connect (HTTP 401). Unauthorized. It didn't accept your sign-in. Check the token or key in its settings.",
      ok: false
    });
    expect(testSummary("Local", { ...failed, missingEnv: ["TOKEN"], missingRuntime: "uv" }).text).toBe(
      "Local didn't connect. Set TOKEN in its settings first. It needs uv, which isn't on this computer. Install it, or ask IT to."
    );
  });
});
