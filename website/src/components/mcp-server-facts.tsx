/* Structured facts view for MCP servers in a package (transport, URL/command, auth, headers, env vars). */

import {
  Alert,
  AlertDescription,
  AlertTitle,
  Badge,
  Card,
  CardContent,
  CardHeader,
  CardTitle,
  DescriptionList,
  TypographyEyebrow,
  TypographyInlineCode,
} from "@basis/ui";
import type { ReactElement } from "react";

import type { McpServerFacts } from "#api/client.ts";
import { authLabel, runtimeLabel, transportLabel } from "#domain/mcp.ts";
import { trustCopy } from "#domain/trust.ts";

import { TrustBadge } from "./badges.tsx";

function buildServerFacts(
  server: McpServerFacts,
): readonly { readonly term: string; readonly description: ReactElement | string }[] {
  const auth = authLabel(server.auth);
  return [
    { description: transportLabel(server.transport), term: "Transport" },
    ...(server.url === null
      ? []
      : [
          {
            description: <TypographyInlineCode>{server.url}</TypographyInlineCode>,
            term: "Endpoint",
          },
        ]),
    ...(server.command === null
      ? []
      : [
          {
            description: (
              <TypographyInlineCode>
                {[server.command, ...server.args].join(" ")}
              </TypographyInlineCode>
            ),
            term: "Command",
          },
        ]),
    ...(server.runtime === null
      ? []
      : [{ description: runtimeLabel(server.runtime), term: "Runtime" }]),
    ...(auth === null ? [] : [{ description: auth, term: "Sign-in" }]),
    ...(server.headerNames.length === 0
      ? []
      : [{ description: server.headerNames.join(", "), term: "Headers" }]),
  ];
}

function ServerEnvList({ env }: { readonly env: McpServerFacts["env"] }): ReactElement | null {
  if (env.length === 0) {
    return null;
  }
  return (
    <div className="space-y-2">
      <p className="text-xs font-medium text-muted-foreground">Configuration variables</p>
      <ul className="space-y-1 text-sm">
        {env.map((entry) => (
          <li key={entry.name} className="flex flex-wrap items-center gap-2">
            <TypographyInlineCode>{entry.name}</TypographyInlineCode>
            {entry.required === true && <Badge variant="secondary">Required</Badge>}
            {entry.secret === true && <Badge variant="outline">Secret</Badge>}
            {entry.description !== null && (
              <span className="text-muted-foreground">{entry.description}</span>
            )}
          </li>
        ))}
      </ul>
    </div>
  );
}

function ServerSection({
  framed,
  server,
}: {
  readonly framed: boolean;
  readonly server: McpServerFacts;
}): ReactElement {
  const facts = buildServerFacts(server);
  if (!framed) {
    return (
      <div className="space-y-2">
        <TypographyEyebrow>
          {server.name} · {transportLabel(server.transport)}
        </TypographyEyebrow>
        <DescriptionList items={facts} layout="grid" />
        <ServerEnvList env={server.env} />
      </div>
    );
  }
  return (
    <Card>
      <CardHeader>
        <CardTitle>{server.name}</CardTitle>
      </CardHeader>
      <CardContent>
        <div className="space-y-3">
          <DescriptionList items={facts} layout="grid" />
          <ServerEnvList env={server.env} />
        </div>
      </CardContent>
    </Card>
  );
}

function McpServerFactsView({
  servers,
  trustTier,
  framed = true,
}: {
  readonly servers: readonly McpServerFacts[];
  readonly trustTier?: string | null | undefined;
  readonly framed?: boolean;
}): ReactElement | null {
  if (servers.length === 0) {
    return null;
  }
  const copy = trustCopy(trustTier, servers);

  return (
    <div className="space-y-4">
      {copy !== null && (
        <Alert appearance="quiet" variant={copy.variant}>
          <AlertTitle>
            <span className="flex flex-wrap items-center gap-2">
              <span>{copy.summary}</span>
              <TrustBadge copy={copy} />
            </span>
          </AlertTitle>
          <AlertDescription>{copy.detail}</AlertDescription>
        </Alert>
      )}
      {servers.map((server) => (
        <ServerSection key={server.name} framed={framed} server={server} />
      ))}
    </div>
  );
}

export { McpServerFactsView };
