import type { ConnectedDevice } from "#api/client.ts";

// The retired desktop app and helpers from before 3.0 cannot answer the
// portal's requests. They are offered the current helper instead.
export function isCurrentHelper(version?: string | null): boolean {
  return Number((version ?? "").split(".")[0]) >= 3;
}

// Whether a computer runs an older helper than the one people can download.
export function isBehind(version?: string | null, latest?: string | null): boolean {
  const [have, want] = [version, latest].map((v) => v?.split(".").map(Number));
  if (have?.length !== 3 || want?.length !== 3) return false;
  const at = want.findIndex((part, i) => part !== have[i]);
  return at >= 0 && (want[at] ?? 0) > (have[at] ?? 0);
}

const supported = [
  "cursor",
  "grok-build",
  "github-copilot",
  "claude-code",
  "opencode",
  "codex",
  "chatgpt",
  "pi",
];

export function detectedAgents(device: ConnectedDevice) {
  return supported.filter((id) => device.setup?.detected.includes(id));
}

export function connectedAgents(device?: ConnectedDevice | null) {
  const selected = device?.agents ?? [];
  // A computer that never ran setup reports its agents without the details.
  return device?.setup
    ? detectedAgents(device).filter((id) => selected.includes(id))
    : selected.filter((id) => Object.hasOwn(APP_LABELS, id));
}

// Mirrors SkillProjection::SharedAgents in the helper. A connector binding
// alone never grants another agent access.
export function sharedSkills(id: string) {
  return ["cursor", "grok-build", "github-copilot", "opencode", "codex", "chatgpt", "pi"].includes(
    id,
  );
}

export function installedFor(ids: readonly string[], hasSkills: boolean, agent: string) {
  return ids.includes(agent) || (hasSkills && sharedSkills(agent) && ids.some(sharedSkills));
}

const APP_LABELS: Readonly<Record<string, string>> = {
  "claude-code": "Claude Code",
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
