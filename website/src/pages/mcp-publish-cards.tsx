/* Form cards for /publish/mcp and /p/$ns/$pkg/edit-mcp. */

import {
  Button,
  Card,
  CardContent,
  CardHeader,
  CardTitle,
  Input,
  Label,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@basis/ui";
import type { ReactElement } from "react";

import { addHeader } from "#domain/mcp.ts";
import type { ServerForm } from "#domain/mcp.ts";

const remoteTransportItems = [
  { label: "Streamable HTTP", value: "streamable-http" },
  { label: "Legacy SSE", value: "sse" },
] as const;

const authItems = [
  { label: "None / header token", value: "none" },
  { label: "Windows sign-in (Negotiate)", value: "negotiate" },
  { label: "Microsoft Entra ID", value: "entra" },
  { label: "OAuth", value: "oauth" },
] as const;

const hostingItems = [
  { label: "Remote HTTP server (recommended)", value: "remote" },
  { label: "Local program on PC (stdio)", value: "local" },
] as const;

function RemoteFields({
  server,
  onChange,
}: {
  readonly server: ServerForm;
  readonly onChange: (next: ServerForm) => void;
}): ReactElement {
  return (
    <>
      <div className="space-y-2 md:col-span-2">
        <Label htmlFor="mcp-url">Server HTTPS URL</Label>
        <Input
          id="mcp-url"
          value={server.url}
          onChange={(event) => {
            onChange({ ...server, url: event.target.value });
          }}
          placeholder="https://mcp.contoso.internal/warehouse"
        />
      </div>
      <div className="space-y-2">
        <Label htmlFor="mcp-transport">Transport</Label>
        <Select
          items={remoteTransportItems}
          value={server.transport}
          onValueChange={(next) => {
            if (next === "streamable-http" || next === "sse") {
              onChange({ ...server, transport: next });
            }
          }}
        >
          <SelectTrigger id="mcp-transport" className="w-full">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {remoteTransportItems.map((item) => (
              <SelectItem key={item.value} value={item.value}>
                {item.label}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </div>
      <div className="space-y-2">
        <Label htmlFor="mcp-auth">Sign-in</Label>
        <Select
          items={authItems}
          value={server.auth}
          onValueChange={(next) => {
            if (next === "none" || next === "negotiate" || next === "entra" || next === "oauth") {
              onChange({ ...server, auth: next });
            }
          }}
        >
          <SelectTrigger id="mcp-auth" className="w-full">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {authItems.map((item) => (
              <SelectItem key={item.value} value={item.value}>
                {item.label}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </div>
      <div className="flex flex-wrap items-center gap-2 md:col-span-2">
        <Button
          type="button"
          variant="outline"
          size="xs"
          onClick={() => {
            onChange(addHeader(server, "bearer"));
          }}
        >
          + Bearer token header
        </Button>
        <Button
          type="button"
          variant="outline"
          size="xs"
          onClick={() => {
            onChange(addHeader(server, "api-key"));
          }}
        >
          + API key header
        </Button>
      </div>
    </>
  );
}

function LocalFields({
  server,
  onChange,
}: {
  readonly server: ServerForm;
  readonly onChange: (next: ServerForm) => void;
}): ReactElement {
  return (
    <>
      <div className="space-y-2">
        <Label htmlFor="mcp-cmd">Command on PATH</Label>
        <Input
          id="mcp-cmd"
          value={server.command}
          onChange={(event) => {
            onChange({ ...server, command: event.target.value });
          }}
          placeholder="uvx"
        />
      </div>
      <div className="space-y-2">
        <Label htmlFor="mcp-args">Arguments (space-separated)</Label>
        <Input
          id="mcp-args"
          value={server.args.join(" ")}
          onChange={(event) => {
            onChange({ ...server, args: event.target.value.split(/\s+/u).filter(Boolean) });
          }}
          placeholder="contoso-mcp-tool --readonly"
        />
      </div>
    </>
  );
}

function ServerEditorCard({
  server,
  onChange,
}: {
  readonly server: ServerForm;
  readonly onChange: (next: ServerForm) => void;
}): ReactElement {
  return (
    <Card>
      <CardHeader>
        <CardTitle>MCP server configuration</CardTitle>
      </CardHeader>
      <CardContent>
        <div className="grid grid-cols-1 gap-4 md:grid-cols-2">
          <div className="space-y-2">
            <Label htmlFor="mcp-server-name">Server key</Label>
            <Input
              id="mcp-server-name"
              value={server.name}
              onChange={(event) => {
                onChange({ ...server, name: event.target.value });
              }}
              placeholder="warehouse"
            />
          </div>
          <div className="space-y-2">
            <Label htmlFor="mcp-kind">Hosting</Label>
            <Select
              items={hostingItems}
              value={server.kind}
              onValueChange={(next) => {
                if (next === "remote" || next === "local") {
                  onChange({ ...server, kind: next });
                }
              }}
            >
              <SelectTrigger id="mcp-kind" className="w-full">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {hostingItems.map((item) => (
                  <SelectItem key={item.value} value={item.value}>
                    {item.label}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>
          {server.kind === "remote" ? (
            <RemoteFields server={server} onChange={onChange} />
          ) : (
            <LocalFields server={server} onChange={onChange} />
          )}
        </div>
      </CardContent>
    </Card>
  );
}

export { ServerEditorCard };
