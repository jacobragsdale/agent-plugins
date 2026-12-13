/* Shared single-line CLI command block using @basis/ui/markdown CodeView with its header copy bar. */

import { CodeView } from "@basis/ui/markdown";
import type { ReactElement } from "react";

function CliCommand({
  command,
  label = "CLI install command",
}: {
  readonly command: string;
  readonly label?: string;
}): ReactElement {
  return <CodeView code={command} language="bash" lineNumbers={false} label={label} />;
}

export { CliCommand };
