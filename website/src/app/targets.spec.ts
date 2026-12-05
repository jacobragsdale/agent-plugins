import { compatibility, compatibilityNote } from "./targets";

describe("compatibility", () => {
  it("lists Tier 1 apps first, in priority order", () => {
    const rows = compatibility(true, []);
    expect(rows.filter((row) => row.tier === 1).map((row) => row.app)).toEqual(["Claude Desktop / Cowork", "Cursor", "Grok Build", "GitHub Copilot"]);
    expect(rows.findIndex((row) => row.tier === 2)).toBe(4);
    expect(rows.slice(4).every((row) => row.tier === 2)).toBe(true);
  });

  it("sends skills to Cowork through the export", () => {
    const cowork = compatibility(true, []).find((row) => row.app === "Claude Desktop / Cowork");
    expect(cowork?.works).toBe("yes");
    expect(cowork?.note).toContain("Export for Claude Cowork");
  });

  it("bridges remote MCP servers into Claude Desktop but not legacy SSE", () => {
    const http = compatibility(false, ["streamable-http"]).find((row) => row.app === "Claude Desktop / Cowork");
    expect(http?.works).toBe("yes");
    expect(http?.note).toContain("bridge");
    expect(compatibility(false, ["sse"]).find((row) => row.app === "Claude Desktop / Cowork")?.works).toBe("no");
  });

  it("counts a partly usable package as some", () => {
    expect(compatibility(true, ["sse"]).find((row) => row.app === "Grok Build")?.works).toBe("some");
    expect(compatibility(true, ["stdio"]).find((row) => row.app === "pi")?.works).toBe("some");
    expect(compatibility(false, ["stdio"]).find((row) => row.app === "pi")?.works).toBe("no");
  });
});

describe("compatibilityNote", () => {
  it("names the Tier 1 apps that get nothing", () => {
    expect(compatibilityNote(false, ["sse"])).toBe("Not in Claude Desktop / Cowork or Grok Build");
    expect(compatibilityNote(false, ["stdio"])).toBeNull();
    expect(compatibilityNote(true, [])).toBeNull();
  });
});
