import { act, cleanup, render, screen } from "@basis/ui/testing";
import { afterEach, describe, expect, it, vi } from "vite-plus/test";

import { PluginUsage, SlashCommandPill, skillCommands } from "#components/plugin-usage.tsx";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("skillCommands", () => {
  it("derives installed slash commands from namespace and skill components", () => {
    expect(
      skillCommands({
        namespace: "official",
        packageId: "sql-migration-review",
        kind: "skill",
        components: [{ kind: "skill", name: "sql-migration-review" }],
        mcpServers: [],
      }),
    ).toEqual(["/official-sql-migration-review"]);

    expect(
      skillCommands({
        namespace: "data-team",
        packageId: "sql-pack",
        kind: "skill",
        components: [
          { kind: "skill", name: "lint" },
          { kind: "skill", name: "explain" },
        ],
        mcpServers: [],
      }),
    ).toEqual(["/data-team-lint", "/data-team-explain"]);

    expect(
      skillCommands({
        namespace: "official",
        packageId: "jira-remote",
        kind: "mcp",
        components: [{ kind: "mcpServer", name: "jira" }],
        mcpServers: [
          {
            name: "jira",
            transport: "streamable-http",
            remote: true,
            headerNames: [],
            env: [],
          },
        ],
      }),
    ).toEqual([]);

    expect(
      skillCommands({
        namespace: "alpha",
        packageId: "hybrid-ops",
        kind: "mixed",
        components: [
          { kind: "skill", name: "hybrid-ops" },
          { kind: "mcpServer", name: "ops" },
        ],
        mcpServers: [
          {
            name: "ops",
            transport: "streamable-http",
            remote: true,
            headerNames: [],
            env: [],
          },
        ],
      }),
    ).toEqual(["/alpha-hybrid-ops"]);
  });
});

describe("SlashCommandPill", () => {
  it("copies the slash command on click and shows copied feedback", async () => {
    vi.useFakeTimers();
    const writeText = vi.fn(async () => undefined);
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { writeText },
    });

    try {
      render(<SlashCommandPill command="/official-sql-migration-review" />);
      const button = screen.getByRole("button", { name: "Copy /official-sql-migration-review" });
      await act(async () => {
        button.click();
        await Promise.resolve();
      });
      expect(writeText).toHaveBeenCalledWith("/official-sql-migration-review");
      expect(
        screen.getByRole("button", { name: "Copied /official-sql-migration-review" }),
      ).toBeTruthy();

      act(() => {
        vi.advanceTimersByTime(1900);
      });
      expect(
        screen.getByRole("button", { name: "Copy /official-sql-migration-review" }),
      ).toBeTruthy();
    } finally {
      vi.useRealTimers();
    }
  });
});

describe("PluginUsage", () => {
  const skillPkg = {
    namespace: "official",
    packageId: "sql-migration-review",
    kind: "skill",
    components: [{ kind: "skill", name: "sql-migration-review" }],
    mcpServers: [],
  };
  const mcpPkg = {
    namespace: "official",
    packageId: "jira-remote",
    kind: "mcp",
    components: [{ kind: "mcpServer", name: "jira" }],
    mcpServers: [
      {
        name: "jira",
        transport: "streamable-http",
        remote: true,
        headerNames: [],
        env: [],
      },
    ],
  };

  it("renders a single click-to-copy slash command for installed skills", () => {
    const { container } = render(
      <PluginUsage
        pkg={skillPkg}
        installed
        targets={["cursor"]}
        connected={["cursor"]}
        connector={false}
        connectorActive={false}
        surface="installed"
      />,
    );
    expect(screen.getByRole("button", { name: "Copy /official-sql-migration-review" })).toBeTruthy();
    expect(container.textContent).toContain("Run");
    expect(container.textContent).toContain("in Cursor");
    expect(container.textContent).not.toMatch(/Try this in a new chat|Copy prompt/i);
  });

  it("shows automatic tool status for pure MCP servers instead of a slash command", () => {
    const { container } = render(
      <PluginUsage
        pkg={mcpPkg}
        installed
        targets={["cursor"]}
        connected={["cursor"]}
        connector
        connectorActive
        surface="installed"
      />,
    );
    expect(screen.queryByRole("button")).toBeNull();
    expect(container.textContent).toContain("Tools active in Cursor");
    expect(container.textContent).toContain("available automatically in chat");
  });

  it("keeps skill slash command visible on hybrid packages when connector access is revoked", () => {
    const hybridPkg = {
      ...mcpPkg,
      packageId: "hybrid-ops",
      kind: "mixed",
      components: [
        { kind: "skill", name: "hybrid-ops" },
        { kind: "mcpServer", name: "jira" },
      ],
    };
    const { container } = render(
      <PluginUsage
        pkg={hybridPkg}
        installed
        targets={["cursor"]}
        connected={["cursor"]}
        connector
        connectorActive={false}
        surface="installed"
      />,
    );
    expect(screen.getByRole("button", { name: "Copy /official-hybrid-ops" })).toBeTruthy();
    expect(container.textContent).toContain("Allow connector access above to enable its MCP tools");
  });
});
