/* Unit tests for pure portal domain logic. */

import { describe, expect, test } from "vite-plus/test";

import {
  compositionText,
  kindLabel,
  laneOf,
  repoFolderUrl,
  searchPackages,
} from "#domain/catalog.ts";
import { feedbackMarkdown } from "#domain/feedback.ts";
import {
  formatBytes,
  installState,
  nextVersion,
  packageIdFor,
  parseSkillMd,
  skillMd,
  suggestNamespace,
} from "#domain/format.ts";
import { addHeader, emptyServer, mcpFormProblems, mcpJsonText, parseMcpJson } from "#domain/mcp.ts";
import { pipelineSnippet } from "#domain/pipelines.ts";
import { compatibility, compatibilityNote } from "#domain/targets.ts";
import { strictestTier, trustCopy } from "#domain/trust.ts";

describe("domain/format", () => {
  test("computes semver bumps, package IDs, bytes, and SKILL.md round-trips", () => {
    expect(nextVersion(["1.0.0", "1.2.4"], "patch")).toBe("1.2.5");
    expect(nextVersion(["1.2.4"], "minor")).toBe("1.3.0");
    expect(nextVersion([], "patch")).toBe("1.0.0");
    expect(suggestNamespace("Data Platform")).toBe("data-platform");
    expect(packageIdFor("data-team SQL Review", "data-team")).toBe("sql-review");
    expect(formatBytes(512)).toBe("512 B");
    expect(formatBytes(2048)).toBe("2.0 KB");
    expect(installState({ installed: ["official/a"], version: "2.0.1" }, ["official/a"])).toBe(
      "installed",
    );
    expect(installState(null, ["official/a"])).toBe("get");

    const rendered = skillMd({
      body: "# Hello\n\nBody text.",
      description: "Checks SQL: safely",
      extra: ["disable-model-invocation: true"],
      name: "sql-review",
    });
    const parsed = parseSkillMd(rendered);
    expect(parsed).toStrictEqual({
      body: "# Hello\n\nBody text.",
      description: "Checks SQL: safely",
      extra: ["disable-model-invocation: true"],
      name: "sql-review",
    });
  });
});

describe("domain/catalog, trust, targets, feedback, pipelines, mcp", () => {
  test("filters catalog, computes trust copy, compatibility, pipelines, and mcp.json round-trips", () => {
    expect(laneOf({ namespace: "official" })).toBe("official");
    expect(laneOf({ namespace: "data-team", teamName: "Data" })).toBe("team");
    expect(compositionText({ mcpServers: 1, skills: 2 })).toBe("2 skills · 1 MCP server");
    expect(kindLabel({ kind: "mixed" })).toBe("Skill + MCP server");
    expect(
      repoFolderUrl({
        sourceBranch: "main",
        sourcePath: "skills/sql",
        sourceRepoUrl: "https://git.contoso.internal/org/repo.git",
      }),
    ).toBe("https://git.contoso.internal/org/repo/tree/main/skills/sql");

    expect(
      searchPackages({
        packages: [],
        query: {
          deprecated: false,
          installed: false,
          q: "",
          sort: "popular",
          tag: null,
          team: null,
          transport: null,
        },
        section: "skill",
      }),
    ).toStrictEqual([]);

    expect(strictestTier(["internal-remote", "local"])).toBe("local");
    expect(
      trustCopy("internal_remote", [
        {
          args: [],
          command: null,
          transport: "streamable-http",
          url: "https://mcp.contoso.internal/w",
        },
      ])?.variant,
    ).toBe("success");

    expect(compatibility(true, ["sse"]).some((row) => row.works !== "yes")).toBe(true);
    expect(compatibilityNote(false, ["sse"])).toContain("Grok Build");

    const md = feedbackMarkdown(
      {
        context: { app: "cursor", version: "1.2.0" },
        createdAt: "2026-12-06T12:00:00Z",
        id: 7,
        kind: "bug",
        packageId: "official/sql-review",
        resolvedAt: null,
        resolvedBy: null,
        status: "open",
        submittedBy: String.raw`CONTOSO\alex`,
        submittedByName: "Alex",
        text: "Broken check",
      },
      "official/sql-review",
    );
    expect(md).toContain("## Bug: Broken check");
    expect(md).toContain("| App | Cursor |");

    expect(
      pipelineSnippet("azure-devops", {
        marketplace: "https://marketplace.contoso.internal",
        namespace: "data-team",
      }),
    ).toContain("publish-repo . --namespace data-team");

    const server = addHeader(
      { ...emptyServer("warehouse"), url: "https://mcp.contoso.internal/warehouse" },
      "bearer",
    );
    expect(mcpFormProblems([server])).toStrictEqual([]);
    const reparsed = parseMcpJson(mcpJsonText([server]));
    expect(reparsed?.[0]?.name).toBe("warehouse");
    expect(reparsed?.[0]?.headers[0]?.name).toBe("Authorization");
  });
});
