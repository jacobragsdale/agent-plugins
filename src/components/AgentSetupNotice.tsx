import type { JSX } from "react";
import { Button, Callout } from "@radix-ui/themes";

export function AgentSetupNotice({ visible, onChoose }: Readonly<{ visible: boolean; onChoose: () => void }>): JSX.Element | null {
  if (!visible) {
    return null;
  }
  return (
    <Callout.Root className="app-callout" color="blue" role="status">
      <div className="callout-content">
        <Callout.Text>
          No supported AI app was found. Skills and MCP servers can't be installed until Claude Desktop, Cursor, Grok Build, or GitHub Copilot is on this computer, or another supported app such as
          Claude Code, OpenCode, pi, Codex, or ChatGPT.
        </Callout.Text>
        <Button className="callout-action" size="1" onClick={onChoose}>
          View AI apps
        </Button>
      </div>
    </Callout.Root>
  );
}
