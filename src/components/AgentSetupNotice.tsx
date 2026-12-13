import type { JSX } from "react";
import { Button, Callout, CalloutText } from "./ui";

export function AgentSetupNotice({ visible, onChoose }: Readonly<{ visible: boolean; onChoose: () => void }>): JSX.Element | null {
  if (!visible) {
    return null;
  }
  return (
    <Callout className="app-callout" color="blue" role="status">
      <div className="callout-content">
        <CalloutText>
          No supported AI app was found. Skills and MCP servers can't be installed until Claude Desktop, Cursor, Grok Build, or GitHub Copilot is on this computer, or another supported app such as
          Claude Code, OpenCode, pi, Codex, or ChatGPT.
        </CalloutText>
        <Button className="callout-action" size="1" onClick={onChoose}>
          View AI apps
        </Button>
      </div>
    </Callout>
  );
}
