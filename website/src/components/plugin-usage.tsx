import { CheckIcon, CopyIcon, TextLink, cn, toast } from "@basis/ui";
import { Link } from "@tanstack/react-router";
import { useEffect, useState } from "react";
import type { ReactElement } from "react";

import { agentList } from "#agent-choices.ts";
import type { CatalogPackage } from "#api/client.ts";

/** Returns the slash commands registered by a package's skill components.
 * Mirrors `effective_name = "{source_id}-{component_id}"` in `agent-plugins-package`. */
export function skillCommands(
  pkg: Pick<CatalogPackage, "namespace" | "packageId" | "kind" | "components" | "mcpServers">,
): string[] {
  const skills = pkg.components.filter((c) => c.kind === "skill");
  if (skills.length > 0) {
    return [...new Set(skills.map((s) => `/${pkg.namespace}-${s.name}`))];
  }
  if (pkg.kind === "skill" || pkg.kind === "mixed") {
    return [`/${pkg.namespace}-${pkg.packageId}`];
  }
  return [];
}

export function SlashCommandPill({ command }: { readonly command: string }): ReactElement {
  const [copied, setCopied] = useState(false);

  useEffect(() => {
    if (!copied) return undefined;
    const timer = window.setTimeout(() => setCopied(false), 1800);
    return () => window.clearTimeout(timer);
  }, [copied]);

  async function copy() {
    try {
      await navigator.clipboard.writeText(command);
      setCopied(true);
    } catch {
      toast.add({
        title: `Couldn’t copy ${command}. Select and copy it manually.`,
        type: "warning",
      });
    }
  }

  const slash = command.startsWith("/") ? "/" : "";
  const body = slash ? command.slice(1) : command;

  return (
    <button
      type="button"
      onClick={() => void copy()}
      aria-label={copied ? `Copied ${command}` : `Copy ${command}`}
      title={copied ? "Copied" : "Click to copy"}
      className={cn(
        "group inline-flex max-w-full cursor-pointer items-center gap-1.5 rounded-lg border px-2.5 py-1 font-mono text-[13px] font-medium transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-primary",
        copied
          ? "border-success/50 bg-success/10 text-foreground"
          : "border-edge bg-muted/45 text-foreground hover:border-primary/50 hover:bg-primary/6",
      )}
    >
      <span className="min-w-0 truncate">
        {slash && <span className="font-semibold text-primary">{slash}</span>}
        {body}
      </span>
      {copied ? (
        <CheckIcon aria-hidden="true" className="size-3.5 shrink-0 text-success" />
      ) : (
        <CopyIcon
          aria-hidden="true"
          className="size-3.5 shrink-0 text-muted-foreground transition-colors group-hover:text-primary"
        />
      )}
      <span className="sr-only" aria-live="polite">
        {copied ? `Copied ${command}` : ""}
      </span>
    </button>
  );
}

export function PluginUsage({
  pkg,
  installed,
  targets,
  connected,
  connector,
  connectorActive,
  surface,
}: {
  readonly pkg: Pick<
    CatalogPackage,
    "namespace" | "packageId" | "kind" | "components" | "mcpServers"
  >;
  readonly installed: boolean;
  readonly targets: readonly string[];
  readonly connected: readonly string[];
  readonly connector: boolean;
  readonly connectorActive: boolean;
  readonly surface: "installed" | "detail";
}): ReactElement {
  const commands = skillCommands(pkg);
  const targetNames = agentList(targets, "disjunction");
  const connectedNames = agentList(connected, "disjunction");

  if (commands.length > 0) {
    if (installed && targets.length > 0) {
      return (
        <div className="space-y-1.5 text-sm">
          <div className="flex flex-wrap items-center gap-x-2 gap-y-1.5">
            <span className="text-muted-foreground">Run</span>
            {commands.map((cmd) => (
              <SlashCommandPill key={cmd} command={cmd} />
            ))}
            <span className="text-muted-foreground">in {targetNames}</span>
          </div>
          {connector && !connectorActive && (
            <p className="text-xs text-muted-foreground">
              {surface === "installed" ? (
                "Allow connector access above to enable its MCP tools too."
              ) : (
                <>
                  <TextLink render={<Link to="/installed" />}>
                    Allow connector access in My setup
                  </TextLink>{" "}
                  to enable its MCP tools too.
                </>
              )}
            </p>
          )}
        </div>
      );
    }

    if (installed) {
      return (
        <div className="flex flex-wrap items-center gap-x-2 gap-y-1.5 text-sm">
          <span className="text-muted-foreground">
            {commands.length === 1 ? "Command" : "Commands"}
          </span>
          {commands.map((cmd) => (
            <SlashCommandPill key={cmd} command={cmd} />
          ))}
          <span className="text-muted-foreground">
            {surface === "installed" ? (
              "· No connected agent currently has this plugin."
            ) : (
              <>
                · Check agent access in <TextLink render={<Link to="/installed" />}>My setup</TextLink>
              </>
            )}
          </span>
        </div>
      );
    }

    return (
      <div className="flex flex-wrap items-center gap-x-2 gap-y-1.5 text-sm">
        <span className="text-muted-foreground">
          {commands.length === 1 ? "Run with" : "Commands"}
        </span>
        {commands.map((cmd) => (
          <SlashCommandPill key={cmd} command={cmd} />
        ))}
        <span className="text-muted-foreground">
          {connectedNames
            ? `in ${connectedNames} once installed`
            : "after connecting an agent and installing"}
        </span>
      </div>
    );
  }

  // Pure MCP server: tools are wired into the agent automatically, no slash command needed.
  if (installed && targets.length > 0) {
    return (
      <p className="flex flex-wrap items-center gap-2 text-sm text-muted-foreground">
        <span aria-hidden="true" className="size-2 shrink-0 rounded-full bg-success" />
        <span>
          Tools active in <strong className="font-medium text-foreground">{targetNames}</strong> —
          available automatically in chat.
        </span>
      </p>
    );
  }

  if (installed && connector && connected.length > 0) {
    return (
      <p className="text-sm text-muted-foreground">
        {surface === "installed" ? (
          "Allow connector access above to enable tools in chat."
        ) : (
          <>
            <TextLink render={<Link to="/installed" />}>Allow connector access in My setup</TextLink>{" "}
            to enable tools in chat.
          </>
        )}
      </p>
    );
  }

  if (installed) {
    return (
      <p className="text-sm text-muted-foreground">
        {surface === "installed" ? (
          "No connected agent currently has this plugin."
        ) : (
          <>
            Check agent access in <TextLink render={<Link to="/installed" />}>My setup</TextLink>.
          </>
        )}
      </p>
    );
  }

  return (
    <p className="text-sm text-muted-foreground">
      {connectedNames
        ? `Tools connect automatically in ${connectedNames} once installed.`
        : "Connect an agent and install to make these tools available in chat."}
    </p>
  );
}
