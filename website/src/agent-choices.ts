import type { ConnectedDevice } from "#api/client.ts";

const supported = [
  "cursor",
  "grok-build",
  "github-copilot",
  "claude-code",
  "opencode",
  "codex",
  "claude-desktop",
  "chatgpt",
];

// Older helpers reported both the desktop and terminal adapters. Keep the
// configured ID so connector approvals still address the correct file.
export function detectedAgents(device: ConnectedDevice) {
  const known = new Set(device.setup?.detected ?? []);
  const selected = device.agents ?? [];
  if (known.has("cursor") && known.has("grok-build")) {
    known.delete(
      selected.includes("grok-build") && !selected.includes("cursor") ? "cursor" : "grok-build",
    );
  }
  return supported.filter((id) => known.has(id));
}

export function connectedAgents(device?: ConnectedDevice | null) {
  const selected = new Set(device?.agents ?? []);
  if (!device?.setup) {
    if (selected.has("cursor")) selected.delete("grok-build");
    return [...selected];
  }
  return detectedAgents(device).filter((id) => selected.has(id));
}

// Mirrors SkillProjection::SharedAgents in the helper. A connector binding
// alone never grants another agent access.
export function sharedSkills(id: string) {
  return ["cursor", "grok-build", "github-copilot", "opencode", "codex", "chatgpt"].includes(id);
}

export function installedFor(ids: readonly string[], hasSkills: boolean, agent: string) {
  return ids.includes(agent) || (hasSkills && sharedSkills(agent) && ids.some(sharedSkills));
}

const APP_LABELS: Readonly<Record<string, string>> = {
  "claude-code": "Claude Code",
  "claude-desktop": "Claude Desktop",
  codex: "Codex",
  cursor: "Cursor",
  "github-copilot": "GitHub Copilot",
  "grok-build": "Grok Build",
  opencode: "OpenCode",
  pi: "Pi",
  chatgpt: "ChatGPT (Codex)",
};

export function formatAgentName(id: string): string {
  return APP_LABELS[id] ?? id;
}

export function agentList(
  ids: readonly string[],
  type: "conjunction" | "disjunction" = "conjunction",
) {
  return new Intl.ListFormat("en", { type }).format(ids.map(formatAgentName));
}

export function pluginAgents(
  device: ConnectedDevice | null,
  id: string,
  connector: boolean,
  hasSkill = !connector,
) {
  const connected = connectedAgents(device);
  const info = device?.setup?.packages[id];
  if (!info) return device?.setup ? [] : connected;
  return connected.filter(
    (agent) =>
      (connector && info.connectors.includes(agent)) ||
      (hasSkill && installedFor(info.apps, true, agent)),
  );
}

export function connectionTitle(ids: readonly string[]) {
  return ids.length === 1
    ? agentList(ids) + " is connected"
    : ids.length > 1
      ? ids.length + " agents are connected"
      : "Your setup is ready";
}
