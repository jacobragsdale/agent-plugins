import { useEffect, useState } from "react";
import type { JSX } from "react";
import { Badge, Button, Code, Dialog, Link, Text, TextField } from "@radix-ui/themes";
import type { CatalogItem, Connector, EnvVar } from "../ipc/schemas";
import { listPhrase } from "../lib/marketplace";
import { strictestTier, trustCopy, whatRuns } from "../lib/mcp";
import { returnFocus } from "../lib/returnFocus";

/**
 * A package (or one part of it) whose MCP servers the person is asked about.
 * `addingApps` names the apps a server is being added to, when that is the
 * whole change (ticking an app in **Which apps use it?**).
 */
export type ApprovalEntry = Readonly<{ item: CatalogItem; componentId: string | null; addingApps?: readonly string[] }>;

/**
 * `install` asks before MCP servers are installed; `settings` only fills in
 * what installed ones need, such as an API key.
 */
export type ApprovalRequest = Readonly<{ entries: readonly ApprovalEntry[]; mode: "install" | "settings" }>;

/** Values typed for environment variables, by name. Empty ones are left out. */
export type ConnectorSettings = Readonly<Record<string, string>>;

function connectorsOf({ item, componentId }: ApprovalEntry): readonly Connector[] {
  return item.connectors.filter((connector) => componentId === null || connector.componentId === componentId);
}

/** Every variable the request's servers read, each once: required and unset ones first. */
export function requestVariables(request: ApprovalRequest): readonly EnvVar[] {
  const byName = new Map<string, EnvVar>();
  for (const variable of request.entries.flatMap(connectorsOf).flatMap((connector) => connector.environment)) {
    const known = byName.get(variable.name);
    // The same name in two servers: required if either needs it, set only if both say so.
    byName.set(
      variable.name,
      known === undefined
        ? variable
        : {
            ...known,
            required: known.required || variable.required,
            isSet: known.isSet && variable.isSet,
            secret: known.secret || variable.secret,
            description: known.description ?? variable.description
          }
    );
  }
  const urgency = (variable: EnvVar): number => (variable.isSet ? 2 : variable.required ? 0 : 1);
  return [...byName.values()].sort((left, right) => (urgency(left) === urgency(right) ? left.name.localeCompare(right.name) : urgency(left) - urgency(right)));
}

export function ApprovalDialog({
  request,
  onResolve,
  onOpenUrl
}: Readonly<{ request: ApprovalRequest | null; onResolve: (settings: ConnectorSettings | null) => void; onOpenUrl: (url: string) => void }>): JSX.Element {
  const [values, setValues] = useState<Record<string, string>>({});
  useEffect(() => {
    setValues({});
  }, [request]);
  const install = request?.mode !== "settings";
  const vars = request === null ? [] : requestVariables(request);
  const typed = Object.fromEntries(Object.entries(values).filter(([, value]) => value.trim().length > 0));
  const stillMissing = vars.filter((variable) => variable.required && !variable.isSet && typed[variable.name] === undefined).map((variable) => variable.name);
  return (
    <Dialog.Root
      open={request !== null}
      onOpenChange={(open) => {
        if (!open) {
          onResolve(null);
        }
      }}
    >
      <Dialog.Content maxWidth="640px" {...returnFocus}>
        <Dialog.Title>{install ? "Allow MCP server?" : "MCP server settings"}</Dialog.Title>
        <Dialog.Description size="2">
          {install
            ? "An MCP server gives your AI apps new tools: a service they connect to, or a program on this computer. Check what it does before you allow it."
            : "Values are saved for your account, where Agent Plugins reads them when your AI apps start the server. Restart the apps afterwards."}
        </Dialog.Description>
        {(request?.entries ?? []).map((entry) => (
          <EntryFacts key={`${entry.item.id}:${entry.componentId ?? ""}`} entry={entry} />
        ))}
        {vars.length === 0 ? null : (
          <div className="manage-section">
            <Text as="p" size="2" weight="medium">
              Settings it needs
            </Text>
            {vars.map((variable) => (
              <VariableField
                key={variable.name}
                variable={variable}
                value={values[variable.name] ?? ""}
                onChange={(value) => {
                  setValues((current) => ({ ...current, [variable.name]: value }));
                }}
                onOpenUrl={onOpenUrl}
              />
            ))}
          </div>
        )}
        {install && stillMissing.length > 0 ? (
          <Text as="p" color="amber" size="1">
            It won't work until {listPhrase(stillMissing)} {stillMissing.length === 1 ? "is" : "are"} set. You can add {stillMissing.length === 1 ? "it" : "them"} later from the package's menu.
          </Text>
        ) : null}
        <div className="dialog-actions">
          <Dialog.Close>
            <Button variant="soft" color="gray">
              Cancel
            </Button>
          </Dialog.Close>
          <Button
            // Settings mode saves only what was typed; with nothing typed there is nothing to save.
            disabled={!install && Object.keys(typed).length === 0}
            onClick={() => {
              onResolve(typed);
            }}
          >
            {install ? "Allow and install" : "Save"}
          </Button>
        </div>
      </Dialog.Content>
    </Dialog.Root>
  );
}

/**
 * One variable. The window never has a saved value to show: it knows only
 * whether one is set. A secret is typed into a password field.
 */
function VariableField({ variable, value, onChange, onOpenUrl }: Readonly<{ variable: EnvVar; value: string; onChange: (value: string) => void; onOpenUrl: (url: string) => void }>): JSX.Element {
  const state = variable.isSet ? "is set. Type a new value only to change it." : variable.required ? "is required and isn't set yet." : "is optional and isn't set.";
  const { helpUrl } = variable;
  return (
    <label className="approval-variable">
      <Text size="2">
        <Code>{variable.name}</Code> {state}
        {variable.secret ? " It's kept as a secret." : ""}
      </Text>
      {variable.description === null ? null : (
        <Text as="p" color="gray" size="1">
          {variable.description}
        </Text>
      )}
      {helpUrl === null ? null : (
        <Link
          size="1"
          href={helpUrl}
          onClick={(event) => {
            event.preventDefault();
            onOpenUrl(helpUrl);
          }}
        >
          Where to get it
        </Link>
      )}
      <TextField.Root
        type={variable.secret ? "password" : "text"}
        autoComplete="off"
        spellCheck={false}
        aria-label={variable.name}
        placeholder={variable.isSet ? "Leave empty to keep the current value" : ""}
        value={value}
        onChange={(event) => {
          onChange(event.currentTarget.value);
        }}
      />
    </label>
  );
}

function EntryFacts({ entry }: Readonly<{ entry: ApprovalEntry }>): JSX.Element {
  const meta = entry.item.marketplace;
  const connectors = connectorsOf(entry);
  const tier = strictestTier(connectors.map((connector) => connector.trustTier)) ?? entry.item.trustTier;
  const copy = tier === null ? null : trustCopy(tier);
  return (
    <section className="manage-section approval-entry">
      <div className="skill-title-row">
        <Text size="3" weight="bold">
          {entry.item.name}
        </Text>
        {copy === null ? null : <Badge color={copy.color}>{copy.label}</Badge>}
      </div>
      {meta === null ? null : (
        <Text as="p" color="gray" size="1">
          From {meta.publisher}
          {meta.teamName === null ? "" : ` (${meta.teamName})`}
        </Text>
      )}
      {copy === null ? null : (
        <Text as="p" size="2">
          {copy.explanation}
        </Text>
      )}
      {connectors.map((connector) => (
        <div key={connector.componentId} className="approval-connector">
          <Text as="p" size="2">
            <strong>{connector.name}</strong>
            {connector.changed && entry.addingApps === undefined ? " (changed in this update)" : ""}: {whatRuns(connector)}
          </Text>
          <Text as="p" color="gray" size="1">
            {entry.addingApps !== undefined
              ? `Adds it to ${listPhrase(entry.addingApps)}.`
              : connector.apps.length === 0
                ? "None of the AI apps on this computer can use it."
                : `Goes to ${listPhrase(connector.apps)}.`}
          </Text>
          {connector.missingProgram === null ? null : (
            <Text as="p" color="amber" size="1">
              It needs {connector.missingProgram}, which isn't on this computer. Install it, or ask IT to, before the server will work.
            </Text>
          )}
          <Code size="1" variant="ghost" className="approval-detail">
            {connector.detail}
          </Code>
        </div>
      ))}
    </section>
  );
}
